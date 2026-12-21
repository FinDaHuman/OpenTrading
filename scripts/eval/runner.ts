import { setConversation } from "../../src/core/conversation"
import { createHash } from "node:crypto"
import { copyFile, mkdir, readFile, rm, writeFile } from "node:fs/promises"
import path from "node:path"
import type { ModelMessage } from "ai"
import { z } from "zod"
import { ABLATIONS, type Ablation, type Ablations } from "../../src/core/ablation"
import { runAgent } from "../../src/core/agent"
import type { Target } from "../../src/core/chat"
import type { Effort } from "../../src/core/effort"
import { cleanRouting, type OpenRouterRouting } from "../../src/core/openrouter-routing"
import { promptVersion, type PromptProfile } from "../../src/core/prompt/assemble"
import { onModelRequest } from "../../src/core/requests"
import { closeMemory, createMemory, switchMemory, type MemoryChoice, type Runtime } from "../../src/core/runtime"
import type { Skill } from "../../src/core/skills/schema"
import { currentTimeTool } from "../../src/core/tools/builtin/current-time"
import { clearResults, useResultSession } from "../../src/core/tools/refs"
import { TODO_WRITE } from "../../src/core/tools/todos"
import type { ToolDef, ToolResult } from "../../src/core/tools/types"
import type { ToolRegistry } from "../../src/core/tools/registry"
import { answerUnattended } from "./approvals"
import type { RequestLedger } from "./ledger"
import { SHELL_TOOL, shellExecMs, shellRoute } from "./shell-route"
import { useCalculatorShell } from "../../src/core/tools/shell/shell"
import { TRACE_VERSION, type TraceEvent, type TraceWriter } from "./trace"
import type { FailureThresholds } from "../../src/core/loop/failures"
import type { BreakerEvent } from "../../src/core/mcp/breaker"

const QUESTIONS = z
  .array(
    z.object({
      id: z.string().min(1),
      /** Nhóm OT-VNBench, A–F (kế hoạch đồ án). */
      group: z.enum(["A", "B", "C", "D", "E", "F"]),
      question: z.string().min(1),
      /** Thời điểm câu hỏi được đặt ra: ngày trong prompt và `current_time` dùng giá trị này. */
      now: z.iso.datetime({ offset: true }),
    }),
  )
  .min(1)
  .refine((list) => new Set(list.map((q) => q.id)).size === list.length, "id trùng nhau")

export type EvalQuestion = z.infer<typeof QUESTIONS>[number]

export const parseQuestions = (text: string): EvalQuestion[] => QUESTIONS.parse(JSON.parse(text))

/** Replay không có kết quả web, nên chỉ các báo cáo dài mới được search; các câu khác trả lời từ dữ liệu MCP. */
const WEB_GROUPS = new Set(["F"])
const WEB_TOOLS = ["web_fetch", "web_search"]

/** Được sao chép để MCP và các lời gọi phụ hoạt động; mọi thứ khác (profile, memory, skills) đứng ngoài. */
const HOME_FILES = ["auth.json", "mcp.json", "mcp-auth.json", path.join("cache", "models.json")]

/** Các phần mà một lần chạy có thể bỏ đi, được thiết lập từ đầu thay vì bật/tắt trong loop. */
const SETUP_ABLATIONS = ["todo", "tool-deferral", "skills"] as const
type SetupAblation = (typeof SETUP_ABLATIONS)[number]

export interface Ablated {
  loop: Ablations
  setup: ReadonlySet<SetupAblation>
}

/** Các giá trị `--ablate`, hoặc một lỗi nêu tên các lựa chọn có sẵn: gõ nhầm không được chạy như harness đầy đủ. */
export function parseAblations(list: string[]): Ablated {
  const known = new Set<string>([...ABLATIONS, ...SETUP_ABLATIONS])
  const wrong = list.filter((name) => !known.has(name))
  if (wrong.length > 0) throw new Error(`--ablate không biết: ${wrong.join(", ")}. Có: ${[...known].join(", ")}.`)
  return {
    loop: new Set(list.filter((name): name is Ablation => (ABLATIONS as readonly string[]).includes(name))),
    setup: new Set(list.filter((name): name is SetupAblation => (SETUP_ABLATIONS as readonly string[]).includes(name))),
  }
}

/**
 * Các skill của một lần chạy ablate. Nó cũng phải đi qua runtime: subagents đọc skill
 * từ đó, nên nếu chỉ bỏ chúng khỏi agent chính thì catalog vẫn còn trong mọi agent con.
 */
export const skillsFor = (skills: Skill[], ablated?: Ablated) => (ablated?.setup.has("skills") ? [] : skills)

/** Những gì một lần chạy thiết lập ngoài model (#338): nêu bằng các flag của nó, không bao giờ đọc từ config riêng của người dùng. */
export interface HomeOptions {
  /** Mức reasoning effort được ghi vào config của lần chạy (`--effort`). */
  effort?: Effort
  /** Một fixture được sao chép làm INVESTOR.md của lần chạy (`--investor`); hồ sơ riêng của người dùng thì không bao giờ. */
  investor?: string
}

/**
 * Home riêng của một lần chạy: cùng model và kết nối như `from`, không có state nào khác của người dùng.
 * Trả về sha256 của fixture nhà đầu tư, khi có, để ghi vào trace.
 */
export async function prepareHome(from: string, to: string, target: { provider: string; model: string }, ablated?: Ablated, routing?: OpenRouterRouting, options: HomeOptions = {}) {
  await mkdir(path.join(to, "cache"), { recursive: true })
  for (const file of HOME_FILES) await copyFile(path.join(from, file), path.join(to, file)).catch(() => {})
  // Việc ghim chỉ đến từ các flag của lần chạy này, không bao giờ từ config của người dùng: lần chạy tự nêu nó.
  const pin = routing ? { openrouter: { routing: { [target.model]: routing } } } : {}
  await writeFile(path.join(to, "config.json"), JSON.stringify({ ...target, ...(options.effort ? { efforts: { [target.provider]: { [target.model]: options.effort } } } : {}), ...(ablated?.setup.has("tool-deferral") ? { toolSearch: "off" } : {}), ...pin }))
  if (!options.investor) return {}
  const body = await readFile(options.investor)
  await writeFile(path.join(to, "INVESTOR.md"), body)
  return { investorSha256: createHash("sha256").update(body).digest("hex") }
}

/** Số bước model đã hoàn thành theo từng provider phía trên qua các câu trả lời của một trace (`served_by` của OpenRouter). */
export function servedSummary(events: TraceEvent[]): Record<string, number> {
  const total: Record<string, number> = {}
  for (const event of events) {
    if (event.type !== "answer" || !event.served_by) continue
    for (const [by, n] of Object.entries(event.served_by)) total[by] = (total[by] ?? 0) + n
  }
  return total
}

/**
 * Ghim OpenRouter của một lần eval, lấy từ các flag (mỗi flag một khoá): `--or-provider a,b` → order,
 * `--or-no-fallback` → allow_fallbacks false, `--or-quant fp8` → quantizations. Undefined khi
 * không có flag nào; lỗi khi chúng được đưa cho provider khác. `warnings`: lý do lần chạy vẫn
 * có thể trộn lẫn các provider.
 */
export function routingFromFlags(provider: string, flags: { orProvider?: string; noFallback?: boolean; quant?: string }): { routing?: OpenRouterRouting; error?: string; warnings: string[] } {
  const list = (value?: string) => value?.split(",").map((s) => s.trim()).filter(Boolean)
  const order = list(flags.orProvider)
  const quantizations = list(flags.quant)
  const any = flags.orProvider !== undefined || flags.noFallback || flags.quant !== undefined
  if (provider !== "openrouter") return any ? { error: `--or-provider/--or-no-fallback/--or-quant chỉ dùng với model openrouter/… (đang là ${provider}).`, warnings: [] } : { warnings: [] }
  const routing = cleanRouting({ order, quantizations, ...(flags.noFallback ? { allow_fallbacks: false } : {}) })
  const warnings: string[] = []
  if (!routing.order) warnings.push("Provider OpenRouter không cố định (thiếu --or-provider): kết quả có thể lẫn provider.")
  else if (routing.allow_fallbacks !== false) warnings.push("Vẫn cho fallback (thiếu --or-no-fallback): kết quả vẫn có thể lẫn provider.")
  return { ...(Object.keys(routing).length > 0 ? { routing } : {}), warnings }
}

interface Asked {
  q: string
  rep: number
}

interface Observed {
  callId: string
  tool: string
  input: unknown
  ok: boolean
  raw: string
  agent?: string
}

/**
 * Báo cáo mỗi tool đã trả về gì trước khi bị giới hạn output. Các định nghĩa được sửa tại chỗ, nên
 * các registry mà subagents dựng từ chúng cũng báo cáo; gọi hàm này lần nữa là an toàn. `asked` được
 * đọc khi một lời gọi bắt đầu: một lời gọi kéo dài quá câu hỏi của nó vẫn thuộc về câu hỏi đó.
 */
export function observeTools(registry: ToolRegistry, seen: WeakSet<ToolDef>, asked: () => Asked, report: (asked: Asked, call: Observed) => void) {
  for (const def of registry.list()) {
    if (seen.has(def)) continue
    seen.add(def)
    const execute = def.execute.bind(def)
    def.execute = async (input, ctx) => {
      const tag = asked()
      const base = { callId: ctx.callId, tool: def.name, input, ...(ctx.agent ? { agent: ctx.agent.type } : {}) }
      try {
        const result: string | ToolResult = await execute(input, ctx)
        report(tag, { ...base, ok: true, raw: typeof result === "string" ? result : result.output })
        return result
      } catch (error) {
        report(tag, { ...base, ok: false, raw: error instanceof Error ? error.message : String(error) })
        throw error
      }
    }
  }
}

export interface EvalRun {
  failureThresholds?: FailureThresholds
  breakerEvents?: { server: string; event: BreakerEvent }[]
  httpCap?: { readonly capped: boolean; readonly refused: boolean; readonly sent: number; cap: number }
  runtime: Runtime
  /** Tiền tố id hội thoại của mỗi câu hỏi (`eval-<stamp>-<q>#<rep>`); runEval đặt giá trị khi bị thiếu. */
  conversationStamp?: string
  skills: Skill[]
  target: Target
  questions: EvalQuestion[]
  repeat?: number
  /** Giới hạn cho mỗi câu hỏi; câu hỏi vượt quá sẽ kết thúc ở trạng thái aborted và lần chạy tiếp tục. */
  timeoutMs?: number
  write: TraceWriter
  version: string
  commit?: string
  /** Những gì phải giữ cố định giữa các lần chạy để so sánh chúng (effort, tool search, giới hạn số bước). */
  settings?: Record<string, unknown>
  /** Dừng lần chạy khi chạm trần. Chạm trần giữa chừng một câu hỏi thì câu hỏi đó bị abort. */
  ledger?: RequestLedger
  ablated?: Ablated
  /** --yolo: bypass ▸▸▸ thay cho danh sách hẹp dùng khi không người trông (approvals.ts). */
  yolo?: boolean
  /**
   * --memory: "notebook" cho mỗi câu hỏi một notebook rỗng riêng trong home của lần chạy (hướng dẫn
   * và memory_read có trong prompt, không có gì được chuyển sang câu sau); "none" (mặc định của sản phẩm) thì không có.
   */
  memory?: MemoryChoice
  /** --profile machine: prompt dành cho nơi gọi là chương trình (prompt/assemble.ts), và shell máy tính. */
  profile?: PromptProfile
  /** --turn-requests: trần số request model của mỗi câu hỏi (core/request-budget.ts), như một benchmark đặt ra. */
  turnRequests?: number
}

/** Một notebook rỗng mới cho câu hỏi tiếp theo: notebook trước được đóng lại (Windows khoá nó) và các file của nó bị xoá. */
async function freshMemory(runtime: Runtime, choice: MemoryChoice) {
  closeMemory(runtime)
  if (choice === "notebook") for (const suffix of ["", "-wal", "-shm"]) await rm(path.join(runtime.home, `memory.db${suffix}`), { force: true })
  switchMemory(runtime, createMemory(choice, runtime.home))
}

const DEFAULT_TIMEOUT_MS = 15 * 60_000

/** Mọi câu hỏi, mỗi câu một hội thoại mới. Không có gì một câu hỏi làm lan sang câu tiếp theo. */
export async function runEval(run: EvalRun) {
  const { runtime, write, ledger } = run
  run.conversationStamp ??= Date.now().toString(36)
  const { registry } = runtime
  const web = WEB_TOOLS.flatMap((name) => registry.get(name) ?? [])
  // Bypass không cần ai trả lời: những gì nó vẫn giữ lại cho người dùng thì bị từ chối (không tương tác).
  if (run.yolo) {
    runtime.permissions.bypassAvailable = true
    runtime.permissions.setMode("bypass")
  }
  const stopAnswering = run.yolo ? () => {} : answerUnattended(runtime.permissions, "eval")
  const restoreShell = run.profile === "machine" && !run.yolo ? useCalculatorShell(registry) : () => {}
  runtime.subagents.disabled = run.ablated?.loop
  if (run.ablated?.setup.has("todo")) registry.unregister(TODO_WRITE)
  if (run.ablated?.setup.has("skills")) registry.unregister("load_skill")
  write({
    type: "run",
    trace_version: TRACE_VERSION,
    harness: "opentrading",
    harness_version: run.version,
    ...(run.commit ? { commit: run.commit } : {}),
    prompt_version: promptVersion(),
    provider: run.target.provider.id,
    model: run.target.model,
    started_at: new Date().toISOString(),
    memory: run.memory ?? "none",
    tools: registry.list().length,
    // Bypass khai báo đầy đủ các tool ghi (~850 token mỗi lượt): prompt khác đi, không chỉ phần phê duyệt.
    permission_mode: runtime.permissions.mode,
    ...(run.settings ? { settings: run.settings } : {}),
  })
  const seen = new WeakSet<ToolDef>()
  /** Các lời gọi của câu hỏi hiện tại mà tool thực sự đã chạy (observeTools báo cáo trước tool-end). */
  const executed = new Set<string>()
  let asked: Asked = { q: "", rep: 0 }
  const meter = { requests: 0, capped: new AbortController() }
  const stopMeter = onModelRequest((request) => {
    meter.requests++
    ledger?.note(`${request.provider}/${request.model}`)
    if (ledger?.exhausted) meter.capped.abort()
  })
  try {
    for (let rep = 1; rep <= (run.repeat ?? 1); rep++) {
      for (const question of run.questions) {
        if (run.httpCap?.capped) {
          write({ type: "stopped", reason: "request-cap", spent: run.httpCap.sent, cap: run.httpCap.cap })
          return
        }
        if (ledger?.exhausted) {
          write({ type: "stopped", reason: "request-cap", spent: ledger.spent, cap: ledger.cap })
          return
        }
        const now = new Date(question.now)
        registry.register(currentTimeTool(() => now))
        for (const def of web) {
          if (WEB_GROUPS.has(question.group)) registry.register(def)
          // Theo tiền tố: cũng bỏ luôn mọi tool sau này có tên web_fetch_…, thứ mà replay sẽ không bao được.
          else registry.unregister(def.name)
        }
        asked = { q: question.id, rep }
        if (run.breakerEvents) run.breakerEvents.length = 0
        observeTools(
          registry,
          seen,
          () => asked,
          (tag, { callId, ...call }) => {
            executed.add(callId)
            write({ type: "tool_raw", ...tag, call_id: callId, ...call })
          },
        )
        meter.requests = 0
        await freshMemory(runtime, run.memory ?? "none")
        executed.clear()
        await ask(run, question, asked, now, meter, executed)
        await ledger?.flush()
      }
    }
  } finally {
    stopMeter()
    stopAnswering()
    restoreShell()
    closeMemory(runtime)
    if (run.yolo) {
      runtime.permissions.setMode("read-only")
      runtime.permissions.bypassAvailable = false
    }
  }
}

/** Câu trả lời mà lượt đó giữ lại: một bản nháp bị stop gate trả lại vẫn được stream nhưng không nằm trong đó. */
function finalText(messages: ModelMessage[]) {
  const content = messages.findLast((m) => m.role === "assistant")?.content
  if (typeof content === "string") return content
  return (content ?? []).flatMap((part) => (part.type === "text" ? [part.text] : [])).join("")
}

/** Trường `shell` trong dòng result của một shell call: gate đã hiểu lệnh đó thế nào. */
async function shellOutcome(registry: ToolRegistry, input: unknown, executed: boolean, ok: boolean, visible: string) {
  // Input là của chính model, chưa được kiểm tra với schema (issue #268 có các lời gọi với
  // tham số hỏng): việc đọc nó không bao giờ được làm kết thúc câu hỏi mà nó chỉ dùng để đo.
  try {
    const def = registry.get(SHELL_TOOL)
    const readOnly = (await def?.autoSafe?.(input as never)) ?? false
    const route = shellRoute({ scope: def?.askFor?.(input), readOnly, executed, ok, visible })
    const exec_ms = executed ? shellExecMs(visible) : undefined
    return { route, ...(exec_ms !== undefined ? { exec_ms } : {}) }
  } catch {
    return { route: "error" as const }
  }
}

async function ask(run: EvalRun, question: EvalQuestion, asked: Asked, now: Date, meter: { requests: number; capped: AbortController }, executed: ReadonlySet<string> = new Set()) {
  const { runtime, write } = run
  const shellInputs = new Map<string, unknown>()
  clearResults()
  useResultSession(`${asked.q}#${asked.rep}`)
  // Mỗi câu hỏi là một hội thoại riêng đối với các gateway cache theo hội thoại (OpenCode).
  setConversation(`eval-${run.conversationStamp ?? "run"}-${asked.q}#${asked.rep}`)
  runtime.subagents.clock = () => now
  write({ type: "question", ...asked, group: question.group, question: question.question, now: question.now })
  const before = new Set(runtime.subagents.list().map((v) => v.id))
  const started = Date.now()
  const result = { text: "", streamed: "", steps: 0, input: 0, output: 0, outcome: "failed", unanswered: false, recoveries: [] as { kind: string; attempt: number }[], gaps: [] as string[], ungrounded: [] as string[], markup: [] as string[], fallback: false, cached: undefined as number | undefined }
  const served: Record<string, number> = {}
  const serve = (by: string, n = 1) => (served[by] = (served[by] ?? 0) + n)
  const say = (event: TraceEvent) => write(event)
  const timeout = AbortSignal.timeout(run.timeoutMs ?? DEFAULT_TIMEOUT_MS)
  try {
    for await (const event of runAgent({
      history: [],
      input: question.question,
      ...(run.profile ? { profile: run.profile } : {}),
      ...(run.turnRequests !== undefined ? { maxRequests: run.turnRequests } : {}),
      skills: skillsFor(run.skills, run.ablated),
      registry: runtime.registry,
      memory: runtime.memory,
      constraints: runtime.constraints,
      redaction: runtime.redaction,
      serverInstructions: () => runtime.mcp.instructions(),
      target: run.target,
      now,
      disabled: run.ablated?.loop,
      failureThresholds: run.failureThresholds,
      onFailurePolicy: (event) => say({ type: "notice", ...asked, text: `Failure policy: ${event.action} at streak ${event.streak}, step ${event.step}.`, failure_policy: event }),
      signal: AbortSignal.any([timeout, meter.capped.signal]),
    })) {
      for (const event of run.breakerEvents?.splice(0) ?? []) say({ type: "notice", ...asked, text: `MCP breaker ${event.server}: ${event.event}.`, breaker: event })
      if (event.type === "text-delta") result.streamed += event.text
      else if (event.type === "tool-start") {
        if (event.name === SHELL_TOOL) shellInputs.set(event.callId, event.input)
        say({ type: "tool_call", ...asked, call_id: event.callId, tool: event.name, input: event.input, step: event.step })
      } else if (event.type === "tool-end") {
        const shell = shellInputs.has(event.callId) ? await shellOutcome(runtime.registry, shellInputs.get(event.callId), executed.has(event.callId), event.ok, event.output) : undefined
        say({ type: "tool_result", ...asked, call_id: event.callId, ok: event.ok, visible: event.output, duration_ms: event.durationMs, ...(shell ? { shell } : {}) })
      }
      else if (event.type === "retry") say({ type: "retry", ...asked, attempt: event.attempt, delay_ms: event.delayMs, label: event.label })
      else if (event.type === "notice") say({ type: "notice", ...asked, text: event.text })
      else if (event.type === "error") say({ type: "error", ...asked, message: event.message, ...(event.kind ? { kind: event.kind } : {}) })
      else if (event.type === "step") {
        result.steps++
        if (event.servedBy) serve(event.servedBy)
      }
      else if (event.type === "step-usage") {
        result.input += event.inputTokens
        if (event.cachedInputTokens !== undefined) result.cached = (result.cached ?? 0) + event.cachedInputTokens
        result.output += event.outputTokens
      } else if (event.type === "done") {
        result.text = finalText(event.messages)
        result.outcome = event.outcome ?? "completed"
        result.unanswered = event.unanswered ?? false
        result.recoveries = event.recoveries ?? []
        result.gaps = event.dataGaps ?? []
        result.ungrounded = event.ungrounded ?? []
        result.markup = event.markup ?? []
        result.fallback = event.fallback ?? false
      }
    }
  } catch (error) {
    say({ type: "error", ...asked, message: error instanceof Error ? error.message : String(error) })
  }
  // Một subagent chạy nền không được ghi vào trace của câu hỏi tiếp theo.
  runtime.subagents.stopAll()
  await runtime.subagents.flush()
  for (const event of run.breakerEvents?.splice(0) ?? []) say({ type: "notice", ...asked, text: `MCP breaker ${event.server}: ${event.event}.`, breaker: event })
  for (const view of runtime.subagents.list()) {
    if (before.has(view.id)) continue
    result.steps += view.requests ?? 0
    result.input += view.usage.input
    result.output += view.usage.output
    for (const [by, n] of Object.entries(view.servedBy ?? {})) serve(by, n)
  }
  write({
    type: "answer",
    ...asked,
    text: result.text.trim(),
    streamed: result.streamed.trim(),
    outcome: result.outcome,
    ...(meter.capped.signal.aborted || run.httpCap?.refused ? { abort: "cap" as const } : timeout.aborted ? { abort: "timeout" as const } : {}),
    unanswered: result.unanswered,
    recoveries: result.recoveries,
    data_gaps: result.gaps,
    ungrounded: result.ungrounded,
    ...(result.markup.length > 0 ? { markup_stripped: result.markup } : {}),
    ...(result.fallback ? { fallback: true } : {}),
    model_steps: result.steps,
    ...(Object.keys(served).length > 0 ? { served_by: served } : {}),
    requests: meter.requests,
    input_tokens: result.input,
    ...(result.cached !== undefined ? { cached_input_tokens: result.cached } : {}),
    output_tokens: result.output,
    duration_ms: Date.now() - started,
  })
}
