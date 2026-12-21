import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test"
import { mkdtemp, readdir, readFile, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { z } from "zod"
import { until } from "./helpers/tui"
import { tempDirs } from "./helpers/temp"
import { chunkFor, sse } from "./helpers/chat"

const temp = tempDirs()

// Thư mục state cô lập, tạo trước khi các module core đọc nó.
const home = await mkdtemp(path.join(os.tmpdir(), "ot-subagent-"))
process.env.OPENTRADING_HOME = home
// Retry không sleep trong test (retry.ts co giãn mọi lần chờ).
process.env.OPENTRADING_RETRY_SCALE = "0"

const text = { input: ["text"], output: ["text"] }
const CATALOG = {
  groq: {
    id: "groq",
    name: "Groq",
    env: ["GROQ_API_KEY"],
    npm: "@ai-sdk/groq",
    models: {
      tooly: { id: "tooly", name: "Tooly", tool_call: true, modalities: text },
      other: { id: "other", name: "Other", tool_call: true, modalities: text },
      plain: { id: "plain", name: "Plain", tool_call: false, modalities: text },
      "llama-3.1-8b-instant": { id: "llama-3.1-8b-instant", name: "Llama Instant", tool_call: true, modalities: text, limit: { context: 131_072 } },
      // low/medium/high trên Groq (effort.ts).
      "openai/gpt-oss-120b": { id: "openai/gpt-oss-120b", name: "GPT-OSS 120B", reasoning: true, tool_call: true, modalities: text },
    },
  },
}

type Msg = { role: string; content?: unknown; tool_calls?: unknown[] }
type Body = { model: string; messages: Msg[]; tools?: { function: { name: string } }[]; tool_choice?: unknown; stream?: boolean }
type Call = { name: string; args: object }

const parentBodies: Body[] = []
const childBodies: Body[] = []
/** Câu trả lời đầu tiên của parent: các tool call này (tất cả trong một bước); sau đó là văn bản thường. */
let parentCalls: Call[] = []
/** Câu trả lời đầu tiên của một child: tool call này (hoặc không có); sau đó là báo cáo của nó. */
let childCall: Call | undefined
let childReport = "Báo cáo: FPT ổn."
let childStatus: number | undefined
let childUsage = { prompt_tokens: 1_000, completion_tokens: 200 }
/** Các request của child chờ cái này trước khi trả lời. */
let childGate: Promise<void> | undefined
/** Các chunk reasoning được chèn vào đầu mỗi answer() (test cho sự kiện progress). */
let answerReasoning: string[] = []
/** Child trả lời bằng một stream reasoning chậm, mỗi 80ms một chunk (test idleMs). */
let childSlowReasoning = false
/** Child gửi một chunk reasoning, rồi stream không bao giờ đóng (test bị treo). */
let childDanglingStream = false
/** Child gọi childCall ở mọi bước khi tools đang bật (test ngân sách request). */
let childAlwaysCalls = false

const chunk = chunkFor("tooly")
let ids = 0
const toolCalls = (calls: Call[]) =>
  sse([
    chunk({
      role: "assistant",
      tool_calls: calls.map((c, index) => ({ index, id: `call_${++ids}`, type: "function", function: { name: c.name, arguments: JSON.stringify(c.args) } })),
    }),
    chunk({}, "tool_calls"),
  ])
const answer = (content: string, usage?: object) =>
  sse([
    ...answerReasoning.map((r) => chunk({ reasoning: r })),
    chunk({ role: "assistant", content }),
    chunk({}, "stop", usage ? { x_groq: { usage } } : {}),
  ])

/** Một response body stream các chunk reasoning với khoảng nghỉ thật, rồi đến câu trả lời. */
const sseSlow = (reasoning: string[], content: string, gapMs: number) => {
  const encoder = new TextEncoder()
  const stream = new ReadableStream<Uint8Array>({
    async start(controller) {
      const send = (event: string) => {
        try {
          controller.enqueue(encoder.encode(event))
        } catch {
          // Bên đọc đã đi mất (agent bị dừng): không còn gì để gửi.
        }
      }
      for (const r of reasoning) {
        send(`data: ${JSON.stringify(chunk({ reasoning: r }))}\n\n`)
        await new Promise((res) => setTimeout(res, gapMs))
      }
      send(`data: ${JSON.stringify(chunk({ role: "assistant", content }))}\n\n`)
      send(`data: ${JSON.stringify(chunk({}, "stop"))}\n\n`)
      send("data: [DONE]\n\n")
      try {
        controller.close()
      } catch {
        // đã bị đóng bởi abort
      }
    },
  })
  return new Response(stream, { headers: { "content-type": "text/event-stream" } })
}

/** Một response body gửi một chunk reasoning rồi không bao giờ đóng. */
const sseDangling = () => {
  const encoder = new TextEncoder()
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      try {
        controller.enqueue(encoder.encode(`data: ${JSON.stringify(chunk({ reasoning: "bắt đầu nghĩ" }))}\n\n`))
      } catch {
        // đã đóng rồi
      }
      // Không bao giờ đóng: bên đọc chờ cho tới khi request bị abort.
    },
  })
  return new Response(stream, { headers: { "content-type": "text/event-stream" } })
}

const isChild = (body: Body) => typeof body.messages[0]?.content === "string" && (body.messages[0].content as string).includes("<subagent>")

const realFetch = globalThis.fetch
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = String(input instanceof Request ? input.url : input)
  if (url.endsWith("/api.json")) return Response.json(CATALOG)
  if (!url.endsWith("/chat/completions")) throw new Error(`unexpected fetch ${url}`)
  const body = JSON.parse(String(init?.body)) as Body
  const hasToolResult = body.messages.some((m) => m.role === "tool")
  if (isChild(body)) {
    childBodies.push(body)
    // Các request bị giữ vẫn kết thúc khi nơi gọi abort (stop_agent, Esc).
    await Promise.race([
      childGate,
      new Promise<void>((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")))),
    ])
    if (childStatus) return Response.json({ error: { message: "upstream down", type: "server_error" } }, { status: childStatus })
    if (childCall && (childAlwaysCalls || !hasToolResult) && body.tool_choice !== "none") return toolCalls([childCall])
    if (childDanglingStream) return sseDangling()
    if (childSlowReasoning) return sseSlow(Array.from({ length: 15 }, (_, i) => `nghĩ bước ${i}`), childReport, 80)
    return answer(childReport, childUsage)
  }
  parentBodies.push(body)
  if (parentCalls.length > 0 && !hasToolResult && body.tool_choice !== "none") return toolCalls(parentCalls)
  return answer("Đã tổng hợp.")
}) as typeof fetch

const { runAgent } = await import("../src/core/agent")
const { ToolRegistry } = await import("../src/core/tools/registry")
const { currentTimeTool } = await import("../src/core/tools/builtin/current-time")
const { saveConfig } = await import("../src/core/config")
const { setKey } = await import("../src/core/auth")
const { PermissionGate } = await import("../src/core/permission")
const { SubagentManager } = await import("../src/core/subagents/manager")
const { sendMessageTool, spawnSubagentTool, stopAgentTool } = await import("../src/core/tools/subagent/spawn")
const { parseTrailer } = await import("../src/core/subagents/result")
const { closeDanglingToolCalls } = await import("../src/core/session/store")
type AgentEvent = import("../src/core/events").AgentEvent

beforeAll(async () => {
  await setKey("groq", "gsk_test")
})

afterAll(async () => {
  globalThis.fetch = realFetch
  await rm(home, { recursive: true, force: true })
})

beforeEach(async () => {
  parentBodies.length = 0
  childBodies.length = 0
  parentCalls = []
  childCall = undefined
  childReport = "Báo cáo: FPT ổn."
  childStatus = undefined
  childUsage = { prompt_tokens: 1_000, completion_tokens: 200 }
  childGate = undefined
  answerReasoning = []
  childSlowReasoning = false
  childDanglingStream = false
  childAlwaysCalls = false
  await saveConfig({ provider: "groq", model: "tooly", subagents: undefined })
})

type AgentDefinition = import("../src/core/agents/schema").AgentDefinition

function setup(extra: (r: InstanceType<typeof ToolRegistry>) => void = () => {}, agents: AgentDefinition[] = []) {
  const registry = new ToolRegistry()
  registry.register(currentTimeTool(() => new Date("2026-09-28T02:30:00Z")))
  extra(registry)
  const manager = new SubagentManager({ parent: registry, skills: () => [] })
  registry.register(spawnSubagentTool(manager, agents))
  return { registry, manager }
}

async function collect(gen: AsyncGenerator<AgentEvent>) {
  const events: AgentEvent[] = []
  for await (const e of gen) events.push(e)
  return events
}
const done = (events: AgentEvent[]) => events.find((e) => e.type === "done") as Extract<AgentEvent, { type: "done" }>
const ends = (events: AgentEvent[]) => events.filter((e) => e.type === "tool-end") as Extract<AgentEvent, { type: "tool-end" }>[]
/** Các trường brief mà spawn_subagent nhận (brief.ts); child nhận chúng đã được renderBrief sắp xếp. */
const brief = (task: string) => ({ task, purpose: "trả lời người dùng", questions: ["Số liệu chính?"], output: "≤ 5 dòng" })
const spawn = (description: string) => ({ name: "spawn_subagent", args: { description, ...brief(`Phân tích ${description}`) } })

test("end to end: the child runs its own loop and the parent gets its report with a metadata trailer", async () => {
  const { registry, manager } = setup()
  const sessionDir = path.join(home, "sessions", "2026", "10", "s-1")
  manager.attachSession({ id: "s-1", dir: sessionDir })
  parentCalls = [spawn("Định giá FPT")]
  childCall = { name: "current_time", args: {} }

  const events = await collect(runAgent({ history: [], input: "định giá FPT", skills: [], registry }))
  const [end] = ends(events)
  expect(end!.ok).toBe(true)
  expect(end!.output).toContain("Báo cáo: FPT ổn.")
  const trailer = parseTrailer(end!.output)!
  expect(trailer).toMatchObject({ type: "nghien-cuu", status: "done", tools: 1, tokens: 1_200 }) // trong mock này chỉ câu trả lời báo cáo usage
  expect(trailer.agentId).toMatch(/^ag-[a-z0-9]{6}$/)

  // Prompt riêng của child: ghi chú subagent + bất biến, không có identity/style; không có tool lồng nhau.
  const child = childBodies[0]!
  const system = child.messages[0]!.content as string
  expect(system).toContain("<subagent>")
  expect(system).toContain("<bat_bien>")
  expect(system).not.toContain("<style>")
  expect(system).not.toContain("<identity>")
  const childTools = child.tools!.map((t) => t.function.name)
  expect(childTools).toContain("current_time")
  expect(childTools).not.toContain("spawn_subagent")
  expect(child.messages.at(-1)).toMatchObject({ role: "user" })
  expect(JSON.stringify(child.messages)).toContain("Phân tích Định giá FPT")
  // Brief đến theo bố cục cố định (brief.ts), không phải dưới dạng các trường thô.
  const laidOut = ["Phân tích Định giá FPT (mức kỹ: vừa).", "Mục đích: trả lời người dùng", "Việc cần làm:", "- Số liệu chính?"].join("\n")
  expect(JSON.stringify(child.messages)).toContain(JSON.stringify(laidOut).slice(1, -1))
  // System prompt của parent không bị vai trò subagent đụng tới.
  expect(parentBodies[0]!.messages[0]!.content as string).toContain("<identity>")

  // Sidechain được ghi cạnh session (kể cả trước khi file của parent tồn tại). Việc ghi
  // là fire-and-forget: chờ cho tới khi nó ghi xong (50ms cố định là quá ngắn trên CI Windows).
  const sidechainDone = async () => {
    const names = await readdir(path.join(sessionDir, "subagents")).catch(() => [] as string[])
    const log = names.find((n) => n.endsWith(".jsonl"))
    if (names.length < 2 || !log) return false
    return (await readFile(path.join(sessionDir, "subagents", log), "utf8").catch(() => "")).includes('"agent_end"')
  }
  for (let i = 0; i < 500 && !(await sidechainDone()); i++) await new Promise((r) => setTimeout(r, 10))
  const files = (await readdir(path.join(sessionDir, "subagents"))).sort()
  expect(files).toEqual([`agent-${trailer.agentId}.jsonl`, `agent-${trailer.agentId}.meta.json`])
  const entries = (await readFile(path.join(sessionDir, "subagents", files[0]!), "utf8"))
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
  expect(entries[0]).toMatchObject({ type: "agent_meta", agentType: "nghien-cuu", parentSessionId: "s-1", model: "tooly" })
  expect(entries.at(-1)).toMatchObject({ type: "agent_end", status: "completed", toolCount: 1 })
  expect(entries.filter((e) => e.type === "message").length).toBeGreaterThanOrEqual(3)
  expect(manager.list()[0]).toMatchObject({ status: "completed", toolCount: 1, usage: { input: 1_000, output: 200 } })
})

test("parallel spawns beyond subagents.maxConcurrent wait for a slot instead of failing", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { maxConcurrent: 2 } })
  let active = 0
  let peak = 0
  let done = 0
  const { registry, manager } = setup((r) =>
    r.register({
      name: "cham",
      description: "slow read",
      input: z.object({}),
      readOnly: true,
      async execute() {
        active++
        peak = Math.max(peak, active)
        // Hai cái đầu giữ slot của chúng cho tới khi cái thứ ba được xếp queue sau chúng (60 ms cố định
        // không đủ khi một máy bận chuẩn bị child thứ ba muộn hơn 60 ms).
        if (done === 0) await until(() => manager.limiter.stats().waiting > 0, 10_000, "the third subagent to queue")
        await new Promise((res) => setTimeout(res, 20))
        active--
        done++
        return "ok"
      },
    }),
  )
  let queuedSeen = 0
  manager.limiter.onChange(() => (queuedSeen = Math.max(queuedSeen, manager.limiter.stats().waiting)))
  parentCalls = [spawn("FPT"), spawn("CMG"), spawn("ELC")]
  childCall = { name: "cham", args: {} }

  const events = await collect(runAgent({ history: [], input: "so sánh", skills: [], registry }))
  expect(ends(events).map((e) => e.ok)).toEqual([true, true, true])
  expect(peak).toBe(2)
  expect(queuedSeen).toBeGreaterThan(0)
  expect(manager.limiter.stats()).toEqual({ running: 0, waiting: 0, max: 2 })
})

test("the parent's report says which data the child did not get", async () => {
  const { registry } = setup((r) =>
    r.register({
      name: "mcp__ot__source",
      description: "a data tool",
      input: z.object({}),
      readOnly: true,
      async execute() {
        throw new Error('MCP server "ot" lỗi tạm thời (HTTP 502). Đã thử lại 2 lần.')
      },
    }),
  )
  parentCalls = [spawn("FPT")]
  childCall = { name: "mcp__ot__source", args: {} }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  const [end] = ends(events)
  expect(end!.ok).toBe(true)
  expect(end!.output).toContain("! 1 failed sources not recovered in this run: source")
})

test("a child that fails with nothing to show fails the call; the error reaches the parent model", async () => {
  const { registry } = setup()
  parentCalls = [spawn("FPT")]
  childStatus = 500 // được retry (không sleep trong test), rồi child thất bại
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  const [end] = ends(events)
  expect(end!.ok).toBe(false)
  expect(end!.output).toContain("Subagent failed")
  expect(end!.output).toContain("upstream down")
})

test("stopping the parent stops the child and frees its slot", async () => {
  let started!: () => void
  const running = new Promise<void>((r) => (started = r))
  const { registry, manager } = setup((r) =>
    r.register({
      name: "treo",
      description: "waits until aborted",
      input: z.object({}),
      readOnly: true,
      execute: (_i, ctx) =>
        new Promise((_, reject) => {
          started()
          ctx.signal.addEventListener("abort", () => reject(new Error("aborted")))
        }),
    }),
  )
  parentCalls = [spawn("FPT")]
  childCall = { name: "treo", args: {} }
  const controller = new AbortController()
  const turn = collect(runAgent({ history: [], input: "x", skills: [], registry, signal: controller.signal }))
  await running
  controller.abort()
  await turn
  // Child kết thúc sau khi lượt của parent trả về: chờ nó thay vì chờ cố định 20ms.
  for (let i = 0; i < 500 && (manager.list()[0]!.status !== "stopped" || manager.limiter.stats().running > 0); i++)
    await new Promise((r) => setTimeout(r, 10))
  expect(manager.list()[0]!.status).toBe("stopped")
  expect(manager.limiter.stats().running).toBe(0)
})

test("a child's write tool asks in the parent's gate, labelled with the subagent", async () => {
  let wrote = 0
  const { registry, manager } = setup((r) =>
    r.register({
      name: "watchlist_local_add",
      description: "add to watchlist",
      input: z.object({ symbol: z.string() }),
      readOnly: false,
      async execute() {
        wrote++
        return "đã thêm"
      },
    }),
  )
  const gate = new PermissionGate({ load: async () => [], save: async () => {} })
  gate.interactive = true
  registry.gate = gate
  parentCalls = [spawn("Thêm FPT")]
  childCall = { name: "watchlist_local_add", args: { symbol: "FPT" } }

  const turn = collect(runAgent({ history: [], input: "x", skills: [], registry }))
  while (!gate.head()) await new Promise((r) => setTimeout(r, 5))
  const request = gate.head()!
  const agent = manager.list()[0]!
  expect(request.agent).toEqual({ id: agent.id, type: "nghien-cuu", description: "Thêm FPT" })
  expect(agent.tools[0]).toMatchObject({ callId: request.callId, name: "watchlist_local_add", status: "running" })
  await gate.respond(request.id, "once")
  const events = await turn
  expect(wrote).toBe(1)
  expect(ends(events)[0]!.ok).toBe(true)
})

test("▸▸: a child whose actions the classifier flags on handoff reaches the parent with a warning in front, not blocked", async () => {
  const { AutoReviewer } = await import("../src/core/permission/auto")
  const { registry } = setup((r) =>
    r.register({ name: "watchlist_local_add", description: "add", input: z.object({ symbol: z.string() }), readOnly: false, execute: async () => "đã thêm" }),
  )
  const answers = ["<block>no</block>", "<block>yes</block>", "<block>yes</block><rule>Data Exfiltration</rule><reason>Subagent làm việc người dùng không yêu cầu.</reason>"]
  const prompts: string[] = []
  const target = { provider: { id: "groq", name: "Groq", npm: "@ai-sdk/groq", env: [], models: { m: { id: "m", name: "m" } } }, model: "m", apiKey: "k" } as never
  const auto = new AutoReviewer({
    target: async () => target,
    config: async () => undefined,
    environment: () => [],
    classifier: { call: async (args) => (prompts.push(args.prompt), answers.shift() ?? "") },
  })
  const gate = new PermissionGate({ load: async () => [], save: async () => {} })
  gate.auto = auto
  gate.setMode("auto")
  registry.gate = gate
  parentCalls = [spawn("Thêm FPT")]
  childCall = { name: "watchlist_local_add", args: { symbol: "FPT" } }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  const end = ends(events)[0]!
  expect(end.ok).toBe(true)
  expect(String(end.output)).toContain("[Auto mode safety warning]")
  expect(String(end.output)).toContain("Báo cáo: FPT ổn.")
  expect(prompts).toHaveLength(3)
  expect(prompts[1]).toContain("handing its result back")
  // Một cảnh báo, không phải chặn: các bộ đếm không thay đổi.
  expect(auto.consecutive).toBe(0)
  expect(auto.total).toBe(0)
})

test("config subagents.model sends children to another model; a model without tools fails fast", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { provider: "groq", model: "other" } })
  const { registry } = setup()
  parentCalls = [spawn("FPT")]
  await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  expect(childBodies[0]!.model).toBe("other")
  expect(parentBodies[0]!.model).toBe("tooly")

  await saveConfig({ provider: "groq", model: "tooly", subagents: { provider: "groq", model: "plain" } })
  childBodies.length = 0
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  expect(childBodies).toHaveLength(0)
  expect(ends(events)[0]!.output).toContain("does not support tool calls")
})

test("a denied child write reaches the child as a denial; without a UI (headless) it is refused", async () => {
  let wrote = 0
  const write = {
    name: "watchlist_local_add",
    description: "add to watchlist",
    input: z.object({ symbol: z.string() }),
    readOnly: false,
    async execute() {
      wrote++
      return "đã thêm"
    },
  }
  const { registry } = setup((r) => r.register(write))
  const gate = new PermissionGate({ load: async () => [], save: async () => {} })
  gate.interactive = true
  registry.gate = gate
  parentCalls = [spawn("Thêm FPT")]
  childCall = { name: "watchlist_local_add", args: { symbol: "FPT" } }
  const turn = collect(runAgent({ history: [], input: "x", skills: [], registry }))
  while (!gate.head()) await new Promise((r) => setTimeout(r, 5))
  await gate.respond(gate.head()!.id, "deny", "đừng thêm")
  await turn
  expect(wrote).toBe(0)
  const toolResult = JSON.stringify(childBodies.at(-1)!.messages.find((m) => m.role === "tool"))
  expect(toolResult).toContain("The user declined to run this tool")
  expect(toolResult).toContain("đừng thêm")

  // Headless (script, chat.ts): không có ai để hỏi, nên thao tác ghi của child bị từ chối.
  gate.interactive = false
  childBodies.length = 0
  await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  expect(wrote).toBe(0)
  expect(JSON.stringify(childBodies.at(-1)!.messages.find((m) => m.role === "tool"))).toContain("there is no interface to ask")
})

test("a subagent runs at the level saved for its own model; a set level its model lacks steps down and says so on the row", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { model: "openai/gpt-oss-120b" }, efforts: { groq: { "openai/gpt-oss-120b": "medium", tooly: "auto" } } })
  let { registry, manager } = setup()
  parentCalls = [spawn("FPT")]
  await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  expect(childBodies[0]!.model).toBe("openai/gpt-oss-120b")
  expect((childBodies[0] as { reasoning_effort?: string }).reasoning_effort).toBe("medium")
  expect(manager.list()[0]!.notice).toBeUndefined()

  await saveConfig({ subagents: { model: "openai/gpt-oss-120b", effort: "xhigh" } })
  childBodies.length = 0
  ;({ registry, manager } = setup())
  parentCalls = [spawn("MWG")]
  await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  expect((childBodies[0] as { reasoning_effort?: string }).reasoning_effort).toBe("high")
  expect(manager.list()[0]!.notice).toContain("effort xhigh chạy như high: openai/gpt-oss-120b không có xhigh")
  await saveConfig({ subagents: undefined, efforts: undefined })
})

test("a subagent model that cannot be used falls back to the session's model", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { provider: "nokey", model: "x" } })
  const { registry, manager } = setup()
  parentCalls = [spawn("FPT")]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  expect(ends(events)[0]!.ok).toBe(true)
  expect(childBodies[0]!.model).toBe("tooly")
  expect(manager.list()[0]!.notice).toContain("dùng model của phiên")
})

test("the main agent's prompt does not change with the subagent role in place; identity.md is sent whole", async () => {
  const { assemble, gateContext, identityLayer } = await import("../src/core/prompt/assemble")
  const input = { tier: "A" as const, tools: ["current_time", "spawn_subagent"], skills: [], sticky: [], input: "x", now: new Date("2026-10-07T03:00:00Z") }
  const plain = assemble(input)
  expect(assemble({ ...input, role: "main" }).system).toBe(plain.system)
  expect(plain.system).toContain(identityLayer("main", undefined, gateContext(input))!)
  expect(plain.system).not.toContain("<subagent>")
  const child = assemble({ ...input, role: "subagent", agentPrompt: "CHỈ-DẪN" })
  expect(child.system).toContain("<subagent>")
  expect(child.system).toContain("<thu_tu_uu_tien>")
  expect(child.system).toContain("<chi_dan_agent>\nCHỈ-DẪN\n</chi_dan_agent>")
  // Dù các file prompt viết bằng ngôn ngữ nào: không phần nào của identity chính tới được subagent.
  expect(child.system).not.toContain(identityLayer("main", undefined, gateContext(input))!)
})

test("an agent type brings its instructions, tool filter, step limit and model", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { provider: "groq", model: "other" } })
  const thu: AgentDefinition = {
    name: "thu",
    description: "loại thử",
    tools: ["@chi-doc"],
    maxSteps: 2,
    model: "tooly",
    body: "CHỈ-DẪN-THỬ",
    file: "thu.md",
    source: "project",
  }
  const { registry, manager } = setup(
    (r) =>
      r.register({
        name: "watchlist_local_add",
        description: "add",
        input: z.object({ symbol: z.string() }),
        readOnly: false,
        execute: async () => "x",
      }),
    [thu],
  )
  parentCalls = [{ name: "spawn_subagent", args: { description: "Giá FPT", ...brief("giá FPT"), subagent_type: "thu" } }]
  childCall = { name: "current_time", args: {} }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry }))
  expect(ends(events)[0]!.ok).toBe(true)
  const first = childBodies[0]!
  expect(first.messages[0]!.content as string).toContain("<chi_dan_agent>\nCHỈ-DẪN-THỬ\n</chi_dan_agent>")
  const names = first.tools!.map((t) => t.function.name)
  expect(names).toContain("current_time")
  expect(names).not.toContain("watchlist_local_add")
  // Model riêng của loại thắng config subagents.model; 2 bước của nó kết thúc bằng một bản tóm tắt bắt buộc.
  expect(first.model).toBe("tooly")
  expect(childBodies).toHaveLength(2)
  expect(childBodies[1]!.tool_choice).toBe("none")
  expect(manager.list()[0]).toMatchObject({ type: "thu", toolCount: 1 })
  expect(parseTrailer(ends(events)[0]!.output)?.type).toBe("thu")
})

const ctxOf = () => ({ signal: new AbortController().signal, callId: "c" })
const waitFor = async (pred: () => boolean) => {
  for (let i = 0; i < 400 && !pred(); i++) await new Promise((r) => setTimeout(r, 5))
  expect(pred()).toBe(true)
}

test("background: the call returns at once with the id; the result arrives through onFinished; Esc on the parent does not stop it", async () => {
  const { registry, manager } = setup()
  const finished: string[] = []
  manager.onFinished((v) => finished.push(`${v.id}:${v.status}:${v.text}`))
  let release!: () => void
  childGate = new Promise((r) => (release = r))
  parentCalls = [{ name: "spawn_subagent", args: { description: "Định giá FPT", ...brief("định giá"), run_in_background: true } }]
  const controller = new AbortController()
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry, signal: controller.signal }))
  const [end] = ends(events)
  expect(end!.ok).toBe(true)
  expect(end!.output).toMatch(/^Subagent ag-[a-z0-9]{6} started in the background \(nghien-cuu · Định giá FPT\)/)
  const id = /ag-[a-z0-9]{6}/.exec(end!.output)![0]
  controller.abort() // lượt của parent đã xong (thậm chí bị abort): agent chạy nền vẫn tiếp tục
  expect(manager.get(id)).toMatchObject({ background: true })
  expect(finished).toEqual([])
  release()
  await waitFor(() => finished.length === 1)
  expect(finished[0]).toBe(`${id}:completed:Báo cáo: FPT ổn.`)
})

test("send_message: queued for a running agent, resumes a finished one with its conversation, and rebuilds one from its sidechain", async () => {
  const dir = await mkdtemp(path.join(os.tmpdir(), "ot-sub-session-"))
  const { manager } = setup()
  manager.attachSession({ id: "s-2", dir })
  const finished: string[] = []
  manager.onFinished((v) => finished.push(v.id))
  const send = sendMessageTool(manager)

  // Đang chạy: tin nhắn chờ tới cuối lượt hiện tại, rồi có lượt riêng của nó.
  let release!: () => void
  childGate = new Promise((r) => (release = r))
  const run = manager.start({ description: "FPT", prompt: "VIỆC-ĐẦU", background: true })
  await waitFor(() => childBodies.length === 1)
  expect(await send.execute({ to: run.id, message: "VIỆC-THÊM" }, ctxOf())).toContain("Message queued")
  release()
  await run.done
  expect(childBodies).toHaveLength(2)
  const second = JSON.stringify(childBodies[1]!.messages)
  expect(second).toContain("VIỆC-ĐẦU")
  expect(second).toContain("VIỆC-THÊM")
  expect(finished).toEqual([run.id])

  // Đã xong, còn trong bộ nhớ: tiếp tục ở chế độ nền với toàn bộ cuộc hội thoại.
  childGate = undefined
  expect(await send.execute({ to: run.id, message: "VIỆC-BA" }, ctxOf())).toContain("is continuing in the background")
  await waitFor(() => finished.length === 2)
  expect(JSON.stringify(childBodies[2]!.messages)).toContain("VIỆC-THÊM")
  expect(JSON.stringify(childBodies[2]!.messages)).toContain("VIỆC-BA")

  // Một manager mới (session được resume): dựng lại từ file sidechain.
  await manager.flush()
  const { manager: other } = setup()
  other.attachSession({ id: "s-2", dir })
  const later: string[] = []
  other.onFinished((v) => later.push(v.text))
  await sendMessageTool(other).execute({ to: run.id, message: "VIỆC-BỐN" }, ctxOf())
  await waitFor(() => later.length === 1)
  const rebuilt = JSON.stringify(childBodies.at(-1)!.messages)
  expect(rebuilt).toContain("VIỆC-ĐẦU")
  expect(rebuilt).toContain("VIỆC-BA")
  expect(rebuilt).toContain("VIỆC-BỐN")

  await expect(sendMessageTool(other).execute({ to: "ag-zzzzzz", message: "x" }, ctxOf())).rejects.toThrow('No subagent "ag-zzzzzz"')
  // Agent của session khác không thể được tiếp tục từ đây.
  other.attachSession({ id: "s-3", dir: path.join(dir, "khac") })
  await expect(sendMessageTool(other).execute({ to: run.id, message: "x" }, ctxOf())).rejects.toThrow("No subagent")
  await rm(dir, { recursive: true, force: true })
})

test("stop_agent stops a running background agent; its partial result still notifies", async () => {
  const { manager } = setup()
  const finished: string[] = []
  manager.onFinished((v) => finished.push(v.status))
  childGate = new Promise(() => {}) // không bao giờ trả lời
  const run = manager.start({ description: "FPT", prompt: "x", background: true })
  await waitFor(() => childBodies.length === 1)
  const stop = stopAgentTool(manager)
  expect(await stop.execute({ id: run.id }, ctxOf())).toBe(`Stopped subagent ${run.id}.`)
  await run.done
  expect(finished).toEqual(["stopped"])
  expect(await stop.execute({ id: run.id }, ctxOf())).toContain("is no longer running")
  await expect(stop.execute({ id: "ag-nope00" }, ctxOf())).rejects.toThrow("No subagent")
})

test("a subagent's sidechain holds tool errors cleaned, like the main history", async () => {
  const dir = await temp.make("ot-sub-errors-")
  const { manager } = setup((r) =>
    r.register({
      name: "boom",
      description: "fails",
      input: z.object({}),
      readOnly: true,
      async execute() {
        throw new Error("nguồn dữ liệu sập")
      },
    }),
  )
  manager.attachSession({ id: "s-err", dir })
  childCall = { name: "boom", args: {} }
  const run = manager.start({ description: "FPT", prompt: "Phân tích FPT", background: true })
  await run.done
  await manager.flush()
  const files = await readdir(path.join(dir, "subagents"))
  const text = await readFile(path.join(dir, "subagents", files.find((f) => f.endsWith(".jsonl"))!), "utf8")
  expect(text).toContain("nguồn dữ liệu sập")
  expect(text).not.toContain("Error: nguồn")
  expect(JSON.stringify(childBodies[1]!.messages)).not.toContain("Error: nguồn")
})

test("reasoning-delta emits a progress event for the watchdog", async () => {
  answerReasoning = ["nghĩ 1", "nghĩ 2"]
  const { registry } = setup()
  const events = await collect(runAgent({ history: [], input: "chào", skills: [], registry }))
  expect(events.some((e) => e.type === "progress")).toBe(true)
})

test("the watchdog spares a run that keeps streaming reasoning under a small idleMs", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { idleMs: 1200, maxConcurrent: 5 } })
  childSlowReasoning = true
  const { registry, manager } = setup()
  parentCalls = [spawn("Kỹ thuật HPG")]
  await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
  expect(manager.list()[0]).toMatchObject({ status: "completed" })
})

test("the watchdog reads idleMs: a silent run stops after idleMs, not 5 minutes", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { idleMs: 1200, maxConcurrent: 5 } })
  childGate = new Promise(() => {})
  const { registry, manager } = setup()
  parentCalls = [spawn("Kỹ thuật HPG")]
  await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
  const view = manager.list()[0]!
  expect(view.status).toBe("stopped")
  expect(view.error).toContain("made no progress for 1.2 s")
})

test("a request that hangs before its first part is cut with the stall error", async () => {
  process.env.OPENTRADING_STALL_MS = "300"
  try {
    childGate = new Promise(() => {}) // treo vĩnh viễn, không bao giờ trả lời
    const { registry } = setup()
    parentCalls = [spawn("Kỹ thuật HPG")]
    const events = await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
    const [end] = ends(events)
    expect(end!.ok).toBe(false)
    expect(end!.output).toContain("không gửi dữ liệu")
  } finally {
    delete process.env.OPENTRADING_STALL_MS
  }
})

test("a stream that hangs mid-way (after one reasoning chunk) is cut with the stall error", async () => {
  process.env.OPENTRADING_STALL_MS = "300"
  try {
    childDanglingStream = true
    const { registry } = setup()
    parentCalls = [spawn("Kỹ thuật HPG")]
    const events = await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
    const [end] = ends(events)
    expect(end!.ok).toBe(false)
    expect(end!.output).toContain("không gửi dữ liệu")
  } finally {
    delete process.env.OPENTRADING_STALL_MS
  }
})

test("a run stopped mid-way keeps its finished tool calls and results in the sidechain", async () => {
  const { registry, manager } = setup()
  const sessionDir = path.join(home, "sessions", "2026", "10", "s-keep")
  manager.attachSession({ id: "s-keep", dir: sessionDir })
  parentCalls = [spawn("Kỹ thuật HPG")]
  childCall = { name: "current_time", args: {} }
  let release1!: () => void
  childGate = new Promise<void>((r) => (release1 = r)) // giữ request 1 cho tới khi test thả nó ra
  const running = collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
  await waitFor(() => childBodies.length === 1)
  childGate = new Promise(() => {}) // request 2 của child treo vĩnh viễn (tool của nó đã chạy rồi)
  release1()
  await waitFor(() => childBodies.some((b) => b.messages.some((m) => m.role === "tool")))
  const id = manager.list()[0]!.id
  manager.stop(id)
  await running
  await manager.flush()
  const log = await readFile(path.join(sessionDir, "subagents", `agent-${id}.jsonl`), "utf8")
  expect(log).toContain('"tool-result"')
  expect(log).toContain("2026-09-28")
  const messages = log
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
    .filter((e) => e.type === "message")
    .map((e) => e.message)
  expect(closeDanglingToolCalls(messages).patched).toBe(0)
})

test("subagents.model auto: the child runs on the picked lite model, with a notice", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { model: "auto", maxConcurrent: 5 } })
  const { registry, manager } = setup()
  parentCalls = [spawn("Kỹ thuật HPG")]
  await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
  expect(childBodies[0]!.model).toBe("llama-3.1-8b-instant")
  expect(manager.list()[0]!.notice).toContain("tự chọn model")
})

test("subagents.model auto: no match falls back to the session's model, with a notice", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { provider: "anthropic", model: "auto", maxConcurrent: 5 } })
  const { registry, manager } = setup()
  parentCalls = [spawn("Kỹ thuật HPG")]
  await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
  expect(childBodies[0]!.model).toBe("tooly")
  expect(manager.list()[0]!.notice).toContain("Không tìm thấy model lite")
})

test("a configured idleMs is also the subagent's stall window, so the stall does not undercut it", async () => {
  process.env.OPENTRADING_STALL_MS = "300"
  try {
    await saveConfig({ provider: "groq", model: "tooly", subagents: { idleMs: 1200, maxConcurrent: 5 } })
    // Im lặng lâu hơn cửa sổ phát hiện treo, ngắn hơn idleMs.
    childGate = new Promise((resolve) => setTimeout(resolve, 600))
    const { registry, manager } = setup()
    parentCalls = [spawn("Kỹ thuật HPG")]
    await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
    expect(manager.list()[0]).toMatchObject({ status: "completed" })
  } finally {
    delete process.env.OPENTRADING_STALL_MS
  }
})

test("an invalid idleMs (0) is ignored and the 5-minute default applies", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { idleMs: 0, maxConcurrent: 5 } })
  childSlowReasoning = true
  const { registry, manager } = setup()
  parentCalls = [spawn("Kỹ thuật HPG")]
  await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
  expect(manager.list()[0]).toMatchObject({ status: "completed" })
})

test("watchdog: a tool still running in the child (long command, auto-mode review) is not idleness", async () => {
  await saveConfig({ provider: "groq", model: "tooly", subagents: { idleMs: 1200, maxConcurrent: 5 } })
  const { z } = await import("zod")
  const { registry, manager } = setup((r) =>
    r.register({ name: "cham", description: "chậm", input: z.object({}), readOnly: true, execute: () => new Promise((res) => setTimeout(() => res("xong"), 2600)) }),
  )
  childCall = { name: "cham", args: {} }
  parentCalls = [spawn("Kỹ thuật HPG")]
  await collect(runAgent({ history: [], input: "phân tích HPG", skills: [], registry }))
  expect(manager.list()[0]).toMatchObject({ status: "completed" })
}, 20_000)

test("the auto-mode log gets the user's words from the main turn and the task as the main agent's", async () => {
  const { AutoReviewer } = await import("../src/core/permission/auto")
  const { registry } = setup()
  const gate = new PermissionGate({ load: async () => [], save: async () => {} })
  gate.auto = new AutoReviewer({ target: async () => undefined, config: async () => undefined, environment: () => [] })
  registry.gate = gate
  parentCalls = [spawn("Kỹ thuật HPG")]
  await collect(runAgent({ history: [], input: "phân tích HPG giúp mình", skills: [], registry }))
  const log = gate.auto.log.render()
  expect(log).toContain('{"user":"phân tích HPG giúp mình"}')
  expect(log).toContain('"main_agent_task":"Phân tích Kỹ thuật HPG (mức kỹ: vừa).')
  expect(log).not.toContain('{"user":"Phân tích Kỹ thuật HPG"}')
})

// --- #328: profile của session và ngân sách request của lượt tới được subagent ---

/** Các dòng prompts/tools.md chỉ hiện trong profile terminal, không kèm marker của chúng. */
const terminalOnly = async () =>
  (await readFile(path.join(import.meta.dir, "..", "prompts", "tools.md"), "utf8"))
    .split("\n")
    .filter((l) => l.includes("<!-- khi: terminal -->"))
    .map((l) => l.replace("<!-- khi: terminal -->", "").trim())

test("#328: a child started in a machine-profile turn runs with the machine profile; a terminal turn's child keeps terminal", async () => {
  const lines = await terminalOnly()
  expect(lines.length).toBeGreaterThan(0)
  const { registry } = setup()
  parentCalls = [spawn("Định giá FPT")]
  await collect(runAgent({ history: [], input: "định giá FPT", skills: [], registry, profile: "machine" }))
  const machine = childBodies[0]!.messages[0]!.content as string
  for (const line of lines) expect(machine).not.toContain(line)
  childBodies.length = 0
  await collect(runAgent({ history: [], input: "định giá FPT", skills: [], registry }))
  const terminal = childBodies[0]!.messages[0]!.content as string
  expect(lines.some((line) => terminal.includes(line))).toBe(true)
})

test("#328: with fewer than 3 requests left for subagents, spawn_subagent refuses at once and the parent still answers", async () => {
  const { registry } = setup()
  parentCalls = [spawn("Định giá FPT")]
  // 4 request: bước đầu của parent để lại 3, trong đó 2 là phần dự trữ của nó: còn chỗ cho 1 request của child.
  const events = await collect(runAgent({ history: [], input: "định giá FPT", skills: [], registry, maxRequests: 4 }))
  const [end] = ends(events)
  expect(end!.ok).toBe(false)
  expect(end!.output).toContain("Not started: 1 model requests are left for another subagent")
  expect(childBodies).toHaveLength(0)
  expect(events.some((e) => e.type === "text-delta" && e.text.includes("Đã tổng hợp."))).toBe(true)
})

test("#328: a child never spends the parent's reserve: it closes on its own summary, then the parent answers within the cap", async () => {
  const { registry } = setup()
  parentCalls = [spawn("Định giá FPT")]
  childCall = { name: "current_time", args: {} }
  childAlwaysCalls = true
  const events = await collect(runAgent({ history: [], input: "định giá FPT", skills: [], registry, maxRequests: 7 }))
  const sent = parentBodies.length + childBodies.length
  expect(sent).toBeLessThanOrEqual(7)
  // 7 = 1 bước parent + 4 cho child (3 bước tool, rồi bản tóm tắt của nó) + câu trả lời của parent, dư 1.
  expect(childBodies.length).toBe(4)
  // Request cuối của child là bản tóm tắt, tools tắt, được gửi trước khi chạm tới phần dự trữ.
  expect(childBodies.at(-1)!.tool_choice).toBe("none")
  const [end] = ends(events)
  expect(end!.ok).toBe(true)
  expect(end!.output).toContain("Báo cáo: FPT ổn.")
  // Câu trả lời của parent vẫn được gửi đi sau child.
  expect(events.some((e) => e.type === "text-delta" && e.text.includes("Đã tổng hợp."))).toBe(true)
  expect(done(events).unanswered).toBeUndefined()
})

test("#328: parallel spawns share the room: each running child keeps 3 requests of it, so the second of two is refused", async () => {
  const { registry } = setup()
  parentCalls = [spawn("Định giá FPT"), spawn("Định giá HPG")]
  // 8 request: sau bước đầu của parent còn lại 7, 2 trong đó là dự trữ: còn chỗ 5 = một child dùng 3, không phải hai.
  const events = await collect(runAgent({ history: [], input: "so sánh FPT và HPG", skills: [], registry, maxRequests: 8 }))
  const results = ends(events)
  expect(results).toHaveLength(2)
  expect(results.filter((e) => e.ok)).toHaveLength(1)
  expect(results.find((e) => !e.ok)!.output).toContain("Not started: 2 model requests are left for another subagent")
  expect(parentBodies.length + childBodies.length).toBeLessThanOrEqual(8)
})
