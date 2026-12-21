import { setConversation } from "../core/conversation"
import path from "node:path"
import type { ModelMessage } from "ai"
import { runAgent } from "../core/agent"
import { shortLabel } from "../core/tools/label"
import { agentRoots, loadAgents } from "../core/agents/loader"
import { describeError, resolveTarget, type Target } from "../core/chat"
import { loadConfig, memoryChoiceOf, shellSandboxOn } from "../core/config"
import { FolderTrust, projectExtras } from "../core/folder-trust"
import { MODE_LABEL, startMode } from "../core/permission/mode"
import { promptVersion } from "../core/prompt/assemble"
import { onModelRequest } from "../core/requests"
import { useCalculatorShell } from "../core/tools/shell/shell"
import { probeSandbox, sandboxNotice } from "../core/tools/shell/sandbox"
import { closeMemory, createMemory, initRuntime, setAgents, type Runtime } from "../core/runtime"
import { useResultSession } from "../core/tools/refs"
import { Session, sessionsDir } from "../core/session/store"
import { loadSkills, skillRoots } from "../core/skills/loader"
import type { PrintFormat } from "./args"

/**
 * `ot -p "câu hỏi"`: một lượt chạy qua cùng agent loop như TUI, nhưng không có TUI. Các
 * harness tham chiếu cũng có lệnh tương tự (`claude -p`, `codex exec`, `opencode run`), nên một
 * benchmark có thể điều khiển tất cả chúng theo cùng một cách.
 *
 * - Không ai có thể trả lời một yêu cầu xin quyền: mọi lệnh gọi cần hỏi đều bị từ chối (gate không
 *   tương tác), nên model sẽ đọc được thông báo từ chối. `--yolo` thì cho chạy luôn (▸▸▸ bypass), trừ
 *   những gì bypass vẫn dành cho người dùng quyết định, những thứ đó cũng bị từ chối.
 * - stdout chỉ chứa câu trả lời (text) hoặc một object JSON (json); tiến trình chạy được ghi ra stderr.
 * - Lượt chạy được lưu thành một session như mọi session khác (`ot -r <id>` mở lại sau).
 * - Exit code: 0 là đã trả lời, 1 trong các trường hợp khác (không có câu trả lời, có lỗi, đối số sai).
 */

export interface PrintOptions {
  prompt?: string
  yolo?: boolean
  /** `--sandbox`: shell tool chạy trong sandbox của hệ điều hành (cũng có thể bật bằng config `shell.sandbox`). */
  sandbox?: boolean
  /** Dạng `provider/model`. */
  model?: string
  format: PrintFormat
  /** `--profile machine`: một chương trình sẽ đọc câu trả lời (prompt/assemble.ts PromptProfile). */
  profile?: "machine"
  /** `--turn-requests`: giới hạn số request tới model của lượt chạy (core/request-budget.ts). */
  maxRequests?: number
}

export interface PrintResult {
  type: "result"
  answer: string
  /** "completed", hoặc cách lượt chạy kết thúc (agent.ts `done.outcome`). */
  outcome: string
  unanswered: boolean
  provider: string
  model: string
  permission_mode: string
  session_id: string
  /** Đường dẫn tuyệt đối của file session; không có khi không ghi được file. */
  session_file?: string
  /** Số request đã gửi tới model, của agent chính và các subagent của nó (kể cả các lần retry). */
  requests: number
  steps: number
  input_tokens: number
  output_tokens: number
  duration_ms: number
  data_gaps: string[]
  errors: string[]
}

/** Câu trả lời mà lượt chạy giữ lại: bản nháp bị stop gate trả về thì đã được stream nhưng không nằm trong đó. */
function finalText(messages: ModelMessage[]) {
  const content = messages.findLast((m) => m.role === "assistant")?.content
  if (typeof content === "string") return content
  return (content ?? []).flatMap((part) => (part.type === "text" ? [part.text] : [])).join("")
}

async function readStdin(): Promise<string> {
  if (process.stdin.isTTY) return ""
  return (await Bun.stdin.text()).trim()
}

const err = (line: string) => process.stderr.write(`${line}\n`)
/** stdout, được flush trước khi nơi gọi thoát: runner đọc nó qua một pipe. */
const print = (text: string) => new Promise<void>((resolve) => process.stdout.write(text, () => resolve()))

/** Chạy một lượt và in kết quả ra. Trả về exit code. */
export async function runPrint(opts: PrintOptions, deps: { runtime?: Runtime; target?: Target; stdin?: () => Promise<string> } = {}): Promise<number> {
  const prompt = (opts.prompt ?? (await (deps.stdin ?? readStdin)())).trim()
  if (!prompt) {
    err('Thiếu câu hỏi: ot -p "câu hỏi", hoặc đưa câu hỏi qua stdin.')
    return 1
  }
  const config = await loadConfig()
  // Skill và agent riêng của một thư mục chỉ được dùng khi người dùng đã tin thư mục đó trong TUI: --yolo là về
  // việc duyệt quyền, không phải để một repo tải về điều khiển prompt. Các server trong `.mcp.json` của project
  // vẫn giữ cơ chế chấp thuận riêng cho từng server (mcp/trust.ts): server chưa được tin sẽ không bao giờ khởi động ở đây.
  const folder = deps.runtime?.mcp.cwd ?? process.cwd()
  const extras = await projectExtras(folder)
  const trusted = !extras || (await new FolderTrust().isTrusted(folder))
  if (!trusted) err(`Bỏ qua skill/agent riêng của ${extras!.dir}: thư mục chưa được tin (mở bằng TUI một lần để chọn).`)
  const { skills } = await loadSkills(skillRoots(folder, { project: trusted }))
  const runtime =
    deps.runtime ?? initRuntime({ skills: () => skills, memory: createMemory(memoryChoiceOf(config)), workspaceDirs: config.workspace?.dirs, scratchpad: false, resultFiles: config.results?.exportDir, sandbox: shellSandboxOn(config, opts.sandbox) })
  const gate = runtime.permissions
  gate.setMode(startMode(config.permissions))
  if (opts.yolo) {
    // Setter bỏ qua chế độ bypass cho tới khi flag làm cho nó khả dụng.
    gate.bypassAvailable = true
    gate.setMode("bypass")
    err(`${MODE_LABEL.bypass} (--yolo): ghi file, chạy lệnh và tool ghi chạy luôn, không ai duyệt. Vẫn chặn: luật deny/ask, file khoá, .git/.opentrading/.ssh, ngoài workspace.`)
  }
  const sandboxLine = sandboxNotice(runtime.shellSandbox, runtime.shellSandbox ? probeSandbox() : undefined, { bypass: opts.yolo === true })
  if (sandboxLine) err(sandboxLine.text)
  await gate.refreshRules()
  setAgents(runtime, (await loadAgents(agentRoots(folder, { project: trusted }))).agents)

  const errors: string[] = []
  let requests = 0
  const stopMeter = onModelRequest(() => {
    requests++
  })
  const session = Session.create()
  useResultSession(session.id, undefined, session.dir)
  const started = Date.now()
  const result = { text: "", outcome: "failed", unanswered: false, steps: 0, input: 0, output: 0, gaps: [] as string[], messages: [] as ModelMessage[] }
  let target: Target | undefined
  const controller = new AbortController()
  const onSigint = () => controller.abort()
  process.on("SIGINT", onSigint)
  // Khôi phục lại sau lượt chạy: nơi gọi có thể truyền runtime riêng (deps.runtime) và tiếp tục dùng nó.
  let restoreShell = () => {}
  try {
    const slash = opts.model?.indexOf("/") ?? -1
    target = deps.target ?? (await resolveTarget(opts.model ? { provider: opts.model.slice(0, slash), model: opts.model.slice(slash + 1) } : undefined))
    await runtime.mcp.start()
    setConversation(session.id)
    const before = new Set(runtime.subagents.list().map((v) => v.id))
    // Ở đây không ai duyệt được lệnh nếu không có --yolo: calculator là phần duy nhất của shell được chạy.
    if (opts.profile === "machine" && !opts.yolo) restoreShell = useCalculatorShell(runtime.registry)
    for await (const event of runAgent({
      history: [],
      input: prompt,
      ...(opts.profile ? { profile: opts.profile } : {}),
      ...(opts.maxRequests !== undefined ? { maxRequests: opts.maxRequests } : {}),
      skills,
      registry: runtime.registry,
      target,
      signal: controller.signal,
      sessionId: session.id,
      hooks: runtime.hooks,
      memory: runtime.memory,
      constraints: runtime.constraints,
      redaction: runtime.redaction,
      serverInstructions: () => runtime.mcp.instructions(),
    })) {
      if (event.type === "tool-start") err(`⚙ ${shortLabel(event.label)}`)
      else if (event.type === "tool-end" && !event.ok) err(`✕ ${event.output.split("\n")[0]!.slice(0, 200)}`)
      else if (event.type === "notice") err(event.text)
      else if (event.type === "error") {
        errors.push(event.message)
        err(event.message)
      } else if (event.type === "step") result.steps++
      else if (event.type === "step-usage") {
        result.input += event.inputTokens
        result.output += event.outputTokens
      } else if (event.type === "done") {
        result.outcome = event.outcome ?? "completed"
        // Một lượt bị lỗi hoặc bị dừng kết thúc bằng một dấu đánh dấu cho transcript, không phải câu trả lời.
        const text = finalText(event.messages).trim()
        result.text = result.outcome !== "completed" && (text === "(lỗi)" || text === "(đã dừng)") ? "" : text
        result.unanswered = event.unanswered ?? false
        result.gaps = event.dataGaps ?? []
        result.messages = event.messages
      }
    }
    // Các subagent chạy nền kết thúc cùng lượt chạy: không còn ai đọc kết quả của chúng.
    runtime.subagents.stopAll()
    await runtime.subagents.flush()
    for (const view of runtime.subagents.list()) {
      if (before.has(view.id)) continue
      result.input += view.usage.input
      result.output += view.usage.output
    }
  } catch (error) {
    const message = describeError(error)
    errors.push(message)
    err(message)
  } finally {
    process.off("SIGINT", onSigint)
    restoreShell()
    stopMeter()
    await runtime.mcp.stop()
  }

  let sessionFile: string | undefined
  if (result.messages.length > 0) {
    const receipt = await session.appendTurn(result.messages, {
      cwd: process.cwd(),
      provider: target?.provider.id,
      model: target?.model,
      promptVersion: promptVersion(),
      skills: skills.map((s) => ({ name: s.name, version: s.version })),
      unanswered: result.unanswered,
      dataGaps: result.gaps,
    })
    if (receipt.error) err(`Không lưu được phiên: ${receipt.error.message}`)
    if (session.file) sessionFile = path.join(sessionsDir(), session.file)
  }
  const answered = result.text.length > 0 && !result.unanswered && errors.length === 0
  if (opts.format === "json") {
    const out: PrintResult = {
      type: "result",
      answer: result.text,
      outcome: result.outcome,
      unanswered: result.unanswered,
      provider: target?.provider.id ?? "",
      model: target?.model ?? "",
      permission_mode: gate.mode,
      session_id: session.id,
      ...(sessionFile ? { session_file: sessionFile } : {}),
      requests,
      steps: result.steps,
      input_tokens: result.input,
      output_tokens: result.output,
      duration_ms: Date.now() - started,
      data_gaps: result.gaps,
      errors,
    }
    await print(`${JSON.stringify(out)}\n`)
  } else if (result.text) await print(`${result.text}\n`)
  if (!deps.runtime) closeMemory(runtime)
  return answered ? 0 : 1
}
