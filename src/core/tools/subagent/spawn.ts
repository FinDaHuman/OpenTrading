import { z } from "zod"
import { toolFilter, toolSummary } from "../../agents/resolve"
import type { AgentDefinition } from "../../agents/schema"
import { briefFields, renderBrief, type Brief } from "../../subagents/brief"
import { DEFAULT_SUBAGENT_STEPS, DEFAULT_SUBAGENT_TYPE, type SubagentManager, type TypeSpec } from "../../subagents/manager"
import { formatResult } from "../../subagents/result"
import { LOCAL_SOURCE, type ToolDef } from "../types"

export const SPAWN_SUBAGENT = "spawn_subagent"

/**
 * Hướng dẫn cho model, bao phủ những gì Agent tool của Claude Code bao phủ (khi nào giao việc, gọi song song
 * trong một bước, một bản giao việc tự đầy đủ, kết quả chỉ agent chính thấy được), mỗi thứ một dòng.
 */
const DESCRIPTION = [
  "Hands a task to a subagent: a separate agent with an empty context that calls tools over several steps and returns a report only you see (present it to the user, keeping sources and times; reconcile contradictions).",
  "Use when: an independent task needs many tool calls and you only need the conclusion; several tasks in parallel (make every spawn_subagent call in the SAME round). Do not use when: the task needs only 1–2 tool calls, needs to ask the user, or you need each step's result.",
  "The subagent cannot see the conversation: purpose and context must be enough for it to decide on its own; questions specific (\"NIM 3 quý gần nhất?\"), not vague (\"Phân tích VCB\"). The harness assembles the fields into a fixed brief.",
  "A subagent cannot call other subagents or ask the user; its write tools ask the user to confirm; images in its tool results never reach the user.",
  "run_in_background: returns the agent_id at once; the result arrives later in <thong_bao_subagent>; do not wait or duplicate its work. More work for an existing subagent: send_message. If a subagent reports quota exhausted (429), tell the user; do not start a new subagent.",
].join("\n")

export interface SpawnInput extends Brief {
  description: string
  subagent_type?: string
  maxSteps?: number
  run_in_background?: boolean
}

/** Các thiết lập mà một loại agent mang tới một lần chạy; undefined = không có loại đó. */
export function typeSpec(agents: AgentDefinition[], type: string): TypeSpec | undefined {
  const def = agents.find((a) => a.name === type)
  // Khi không có định nghĩa (test, bản cài đặt bị hỏng) loại mặc định vẫn chạy với mọi tool.
  if (!def) return agents.length === 0 && type === DEFAULT_SUBAGENT_TYPE ? {} : undefined
  return {
    maxSteps: def.maxSteps,
    agentPrompt: def.body,
    toolFilter: toolFilter(def),
    model: def.provider || def.model ? { provider: def.provider, model: def.model } : undefined,
    effort: def.effort,
  }
}

/**
 * Một dòng cho mỗi loại trong danh sách: câu đầu tiên của mô tả, bỏ "Use to/for" (#334: danh sách
 * được gửi kèm mọi request có nạp tool này). Mô tả đầy đủ và các tool được trả
 * về khi một lần spawn nêu tên một loại không tồn tại, và các tool khi khởi chạy nền.
 */
export function typeLine(description: string) {
  const first = description.replace(/\s+/g, " ").trim().split(/(?<=\.)\s/)[0] ?? ""
  return first.replace(/^Use (to|for) /, "").replace(/\.$/, "")
}

const typeDetail = (a: AgentDefinition) => `- ${a.name}: ${a.description.replace(/\s+/g, " ").trim()} (Tools: ${toolSummary(a, "en")})`

/**
 * Các loại agent: `- type: one line` cho các loại trong danh sách; phần còn lại (`listed: false`, được gọi bằng
 * tên từ skill và playbook) chỉ ghi tên.
 */
function typeList(agents: AgentDefinition[]) {
  if (agents.length === 0) return ""
  const listed = agents.filter((a) => a.listed !== false)
  const lines = listed.map((a) => `- ${a.name}: ${typeLine(a.description)}`)
  const others = agents.filter((a) => a.listed === false).map((a) => a.name)
  const more = others.length ? `\nOther types (call by name when a skill asks): ${others.join(", ")}.` : ""
  return `\n\nSubagent types (subagent_type, default ${DEFAULT_SUBAGENT_TYPE}):\n${lines.join("\n")}${more}`
}

/**
 * Khởi chạy một subagent thông qua manager và chờ báo cáo của nó. Nó không giữ lock nào (việc ghi
 * của một agent con sẽ chờ mãi sau read lock của lần gọi này) và không có timeout: manager
 * dừng một agent con bị treo, còn thời gian chờ slot hay chờ phê duyệt không tính là thời gian chạy.
 */
export function spawnSubagentTool(manager: SubagentManager, agents: AgentDefinition[] = []): ToolDef<SpawnInput> {
  return {
    name: SPAWN_SUBAGENT,
    description: DESCRIPTION + typeList(agents),
    input: z.object({
      description: z.string().min(1).max(60).describe("3–6 Vietnamese words, shown in the interface (e.g.: Định giá FPT)"),
      ...briefFields,
      subagent_type: z.string().optional().describe(`Default ${DEFAULT_SUBAGENT_TYPE}`),
      maxSteps: z.number().int().min(1).max(30).optional().describe(`Cap on model calls (default by type, usually ${DEFAULT_SUBAGENT_STEPS})`),
      run_in_background: z.boolean().optional(),
    }),
    readOnly: true,
    unlocked: true,
    timeoutMs: 0,
    summarize: (input) => `${input.subagent_type || DEFAULT_SUBAGENT_TYPE}(${input.description})`,
    async execute(input, ctx) {
      const type = input.subagent_type || DEFAULT_SUBAGENT_TYPE
      const spec = typeSpec(agents, type)
      if (!spec) {
        const listed = agents.filter((a) => a.listed !== false).map(typeDetail)
        const others = agents.filter((a) => a.listed === false).map((a) => a.name)
        throw new Error(`No subagent type "${type}". Available types:\n${listed.join("\n") || `- ${DEFAULT_SUBAGENT_TYPE}`}${others.length ? `\nOther types: ${others.join(", ")}.` : ""}`)
      }
      const def = agents.find((a) => a.name === type)
      const background = !!input.run_in_background
      const run = manager.start({
        ...spec,
        type,
        description: input.description,
        prompt: renderBrief(input),
        maxSteps: input.maxSteps ?? spec.maxSteps,
        parentCallId: ctx.callId,
        // Một lần chạy nền sống lâu hơn lượt này: Esc trên câu trả lời chính không dừng nó.
        parentSignal: background ? undefined : ctx.signal,
        background,
      })
      if (background) {
        return [
          `Subagent ${run.id} started in the background (${type} · ${input.description}${def ? ` · tools: ${toolSummary(def, "en")}` : ""}).`,
          "The result will arrive by itself in a <thong_bao_subagent> message when done: do not wait, do not poll its status, do not duplicate its work.",
          `More work: send_message with to="${run.id}". Stop: stop_agent.`,
        ].join("\n")
      }
      const result = await run.done
      // Claude Code: output dở dang vẫn đáng trả về; nếu không có gì cả thì báo lỗi.
      if (result.status === "stopped" && ctx.signal.aborted) throw new Error("Stopped.")
      if (result.status === "failed" && !result.text) throw new Error(`Subagent failed: ${result.error ?? "unknown cause"}`)
      return formatResult(run, result)
    },
  }
}

/**
 * send_message (SendMessage của Claude Code): thêm việc cho một subagent đang có. Một subagent đang
 * chạy nhận nó sau lượt hiện tại; một subagent đã xong sẽ tiếp tục chạy nền với
 * cuộc hội thoại của nó và báo cáo lại bằng <thong_bao_subagent>.
 */
export function sendMessageTool(manager: SubagentManager, agents: AgentDefinition[] = []): ToolDef<{ to: string; message: string }> {
  return {
    name: "send_message",
    description:
      "Sends more work or information to an existing subagent, by agent_id (from <subagent_meta> or a background start). The subagent keeps its context. Running: it gets the message after its current turn. Finished: it continues in the background and the result arrives in <thong_bao_subagent>. Write the message as clearly as a new task.",
    input: z.object({
      to: z.string().min(1).describe("agent_id, e.g. ag-k3f9x2"),
      message: z.string().min(1).describe("The additional task"),
    }),
    readOnly: true,
    // Chỉ hữu ích khi đã có subagent: spawn_subagent nạp nó (tools/loaded.ts).
    deferrable: true,
    deferByDefault: true,
    source: LOCAL_SOURCE,
    summarize: (input) => `send_message(${input.to})`,
    async execute(input) {
      const outcome = await manager.continue(input.to.trim(), input.message, (type) => typeSpec(agents, type))
      return outcome === "queued"
        ? `Message queued for subagent ${input.to}; it gets it after its current turn. The result comes with its completion notice.`
        : `Subagent ${input.to} is continuing in the background with this message. The result will arrive in <thong_bao_subagent>.`
    },
  }
}

/** stop_agent: dừng một subagent đang chạy hoặc đang xếp hàng (kết quả dở dang của nó được báo cáo). */
export function stopAgentTool(manager: SubagentManager): ToolDef<{ id: string }> {
  return {
    name: "stop_agent",
    description: "Stops a subagent that is running or waiting for a slot, by agent_id. Use when its work is no longer needed.",
    input: z.object({ id: z.string().min(1).describe("agent_id") }),
    readOnly: true,
    deferrable: true,
    deferByDefault: true,
    source: LOCAL_SOURCE,
    summarize: (input) => `stop_agent(${input.id})`,
    async execute(input) {
      const id = input.id.trim()
      if (manager.stop(id)) return `Stopped subagent ${id}.`
      const view = manager.get(id)
      if (view) return `Subagent ${id} is no longer running (status: ${view.status}).`
      throw new Error(`No subagent "${id}".`)
    },
  }
}
