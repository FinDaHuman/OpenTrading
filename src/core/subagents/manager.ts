import { childConversation, conversationId } from "../conversation"
import type { Ablations } from "../ablation"
import { readFile } from "node:fs/promises"
import type { z } from "zod"
import { runAgent } from "../agent"
import { gapsNote } from "../loop/failures"
import { describeError, resolveTarget, type Target } from "../chat"
import { loadConfig, type Config } from "../config"
import type { Waiver } from "../memory/binding/bind"
import type { ConstraintReader } from "../memory/binding/constraints"
import { effectiveEffort, isEffort, savedEffort, type Effort } from "../effort"
import type { CatalogProvider } from "../catalog"
import { classifyFailure, retryText } from "../retry"
import { closeDanglingToolCalls } from "../session/store"
import type { PromptProfile } from "../prompt/assemble"
import { activeBudget, SUBAGENT_MIN_REQUESTS } from "../request-budget"
import type { Skill } from "../skills/schema"
import { loadSkillTool, loadableSkillNames } from "../tools/builtin/load-skill"
import { toolSearchTool } from "../tools/builtin/tool-search"
import { ToolRegistry } from "../tools/registry"
import type { ChartData } from "../tools/chart/data"
import type { AgentOrigin, ToolDef } from "../tools/types"
import { Limiter } from "./limiter"
import { AUTO_MODEL, autoTarget } from "./model-pick"
import { lastAssistantText } from "./result"
import { Sidechain, type SidechainEntry } from "./sidechain"
import { MAX_RESULT_ATTEMPTS, RESULT_LAST_STEP, RESULT_REMINDER, RESULT_TOOL, resultTool } from "./structured"
import { MAX_TOOL_VIEWS, type RunFailure, type SubagentResult, type SubagentRun, type SubagentView } from "./types"

export const DEFAULT_MAX_CONCURRENT = 10
export const DEFAULT_SUBAGENT_STEPS = 8
export const DEFAULT_SUBAGENT_TYPE = "nghien-cuu"
/** Một subagent không báo gì trong khoảng thời gian này (không đang xếp hàng, không chờ người dùng) sẽ bị dừng. */
export const SUBAGENT_IDLE_MS = 5 * 60_000
/** "5 phút" cho giá trị mặc định, "0.4 giây" cho một idleMs cỡ test. */
const idleText = (ms: number) => (ms >= 60_000 ? `${Math.round(ms / 60_000)} min` : `${(ms / 1000).toFixed(ms % 1000 ? 1 : 0)} s`)
/** Tần suất watchdog idle kiểm tra một lần chạy. */
const watchdogTick = (idleMs: number) => Math.min(10_000, idleMs)
/** Số lần chạy đã xong được giữ trong bộ nhớ (các file sidechain giữ phần còn lại). */
const MAX_FINISHED = 20

/**
 * Các tool mà subagent không bao giờ được nhận (Claude Code bỏ Agent tool khỏi subagent): không
 * lồng nhau, không có gì nói chuyện với người dùng hoặc panel ghim của agent cha. tool_search và
 * load_skill được tạo lại, gắn với registry riêng của agent con.
 */
// desk_run (viết literal: import desk/tool sẽ tạo vòng phụ thuộc về đây): agent con không bao giờ được
// khởi động một lần chạy desk, và nó sẽ đọc lựa chọn opt-in của lượt chính.
export const EXCLUDED_TOOLS = new Set(["spawn_subagent", "send_message", "stop_agent", "ask_user", "todo_write", "tool_search", "load_skill", "desk_run"])

/**
 * Registry của agent con: các tool của agent cha trừ EXCLUDED_TOOLS, các tool bộ nhớ (agent con
 * không được đề xuất ghi nhớ về người dùng) và các tool chỉ dành cho agent chính (lịch sử session:
 * agent chính trích dẫn những gì task cần), được thu hẹp bởi `filter`. Không filter nào mang chúng
 * trở lại. Mọi cách khởi động subagent (start, continue, ultradesk) đều đi qua đây.
 * Nó dùng chung lock (các thao tác ghi loại trừ nhau giữa các agent) và gate (phê duyệt đến UI chính) với agent cha.
 */
/** Liệu một subagent có bao giờ được nhận tool này hay không, trước danh sách riêng của loại agent; /agents hiển thị giống vậy. */
export const childMayUse = (t: ToolDef) => !EXCLUDED_TOOLS.has(t.name) && !t.source?.startsWith("memory:") && !t.mainAgentOnly

/**
 * Các tool mà một agent nhận được từ `tools`: từng tool mà filter của nó giữ lại, nếu không thì phiên bản
 * chỉ-đọc của tool đó khi filter giữ phiên bản ấy (agent chỉ-đọc nhận shell chỉ để tính toán).
 */
export function childTools(tools: ToolDef[], filter?: (def: ToolDef) => boolean): ToolDef[] {
  return tools.filter(childMayUse).flatMap((t) => {
    if (!filter || filter(t)) return [t]
    return t.readOnlyVariant && filter(t.readOnlyVariant) ? [t.readOnlyVariant] : []
  })
}

export function childRegistry(parent: ToolRegistry, origin: AgentOrigin, filter?: (def: ToolDef) => boolean, skills?: () => Skill[]) {
  const child = new ToolRegistry({ lock: parent.lock, origin })
  child.gate = parent.gate
  child.workspace = parent.workspace
  const candidates = childTools(parent.list(), filter)
  if (candidates.length === 0) throw new Error("The subagent has no tools to use (the tool list is empty or matches nothing).")
  for (const def of candidates) child.register(def)
  if (candidates.some((t) => t.deferrable)) child.register(toolSearchTool(child, undefined, skills && (() => loadableSkillNames(skills()))))
  if (skills) {
    child.register(
      loadSkillTool(skills, () =>
        child
          .list()
          .filter((d) => d.deferrable)
          .map((d) => d.name),
      ),
    )
  }
  return child
}

/**
 * Effort của một lần chạy: của lời gọi hoặc của loại agent, nếu không thì config subagents.effort, nếu không thì mức đã lưu
 * cho chính model của lần chạy (effort.ts savedEffort; không bao giờ lấy mức của model khác rồi hạ xuống).
 */
export function subagentEffort(
  spec: { effort?: unknown },
  config: Pick<Config, "effort" | "efforts" | "subagents">,
  target?: { provider: CatalogProvider; model: string },
): Effort | undefined {
  return [spec.effort, config.subagents?.effort].find(isEffort) ?? (target ? savedEffort(config, target) : undefined)
}

/** Những gì một loại agent đóng góp cho một lần chạy (spawn_subagent và send_message resolve nó). */
export interface TypeSpec {
  maxSteps?: number
  /** Chỉ dẫn bổ sung của loại agent. */
  agentPrompt?: string
  /** Thu hẹp các tool thêm ngoài EXCLUDED_TOOLS. */
  toolFilter?: (def: ToolDef) => boolean
  /** Model của loại agent; nếu không thì config subagents, nếu không thì của session. */
  model?: { provider?: string; model?: string }
  /** Reasoning effort; nếu không thì config subagents.effort, nếu không thì config effort. */
  effort?: Effort
}

export interface StartSpec extends TypeSpec {
  type?: string
  description: string
  prompt: string
  /** Lời gọi spawn_subagent trong transcript của agent cha. */
  parentCallId?: string
  /** Abort subagent cùng với lượt của agent cha (foreground); các lần chạy background không có. */
  parentSignal?: AbortSignal
  background?: boolean
  /**
   * Structured output: agent phải gọi tra_ket_qua với input khớp schema này (bước
   * cuối của nó bị ép làm vậy); `data` của kết quả chứa nó. Tối đa MAX_RESULT_ATTEMPTS lượt.
   */
  schema?: z.ZodObject
  /** Lần chạy ultradesk mà agent này thuộc về. */
  deskRunId?: string
  /**
   * Waiver của lượt đã khởi động lần chạy desk của agent này (DeskEngine đọc nó một lần lúc bắt đầu), để
   * các agent mà lần chạy khởi động sau khi lượt đó kết thúc vẫn giữ lựa chọn của người dùng. Được ưu tiên hơn deps.waiver.
   */
  waiver?: Waiver
}

export interface ManagerDeps {
  parent: ToolRegistry
  skills?: () => Skill[]
  serverInstructions?: () => { server: string; text: string }[]
  /** Các ràng buộc của người dùng: mọi lượt của mọi sub-agent đều đọc chúng (runtime.constraints). */
  constraints?: ConstraintReader
  /** Waiver của lượt chính đang chạy (runtime.turnWaiver); undefined khi ở ngoài một lượt như vậy. */
  waiver?: () => Waiver | undefined
}

type Listener = (view: SubagentView) => void

/** State theo từng lần chạy mà các view không bao giờ mang. */
interface RunContext {
  child: ToolRegistry
  spec: StartSpec
  /** Structured result, khi tra_ket_qua đã chấp nhận một kết quả. */
  data?: unknown
  /** Các message từ send_message, được lấy sau lượt hiện tại. */
  inbox: string[]
  /** Signal của lượt agent cha, cho các lần chạy foreground. */
  parentSignal?: AbortSignal
  /**
   * Waiver của lượt chính đã khởi động hoặc tiếp tục lần chạy này, được giữ cho lượt đầu tiên của nó kể cả khi
   * nó phải chờ slot. Các lượt sau (message gửi trong lúc đó) đọc waiver có hiệu lực lúc ấy.
   */
  waiver?: Waiver
  /** Prompt profile của lượt chính đã khởi động nó (#328): con của một lần chạy `machine` cũng là `machine`. */
  profile?: PromptProfile
}

const newId = () => `ag-${Math.random().toString(36).slice(2, 8).padEnd(6, "0")}`

/** Một bản sao không có các phần sống (controller, messages, promise): thứ mà UI lưu. */
export function viewOf(run: SubagentRun): SubagentView {
  const { controller: _c, messages: _m, done: _d, ...view } = run
  return { ...view, tools: run.tools.map((t) => ({ ...t })), usage: { ...run.usage }, retry: run.retry ? { ...run.retry } : undefined, ...(run.servedBy ? { servedBy: { ...run.servedBy } } : {}) }
}

const isActive = (run: { status: string }) => run.status === "queued" || run.status === "running"

/**
 * Khởi động, theo dõi, tiếp tục và dừng các subagent cho một runtime. UI theo dõi tiến độ
 * qua `onChange` (tool call của agent cha vẫn đang chờ trong khi agent con làm việc, nên
 * không có gì đến stream sự kiện của agent cho tới khi nó trả về), và các kết quả background
 * qua `onFinished`.
 */
export class SubagentManager {
  readonly limiter: Limiter
  private runs = new Map<string, SubagentRun>()
  private contexts = new Map<string, RunContext>()
  private listeners = new Set<Listener>()
  private finished = new Set<Listener>()
  private session?: { id: string; dir: string }
  private max = DEFAULT_MAX_CONCURRENT
  /** Ngưỡng dừng khi không có sự kiện; config `subagents.idleMs`, mặc định 5 phút. */
  private idleMs = SUBAGENT_IDLE_MS
  /**
   * `subagents.idleMs` khi được đặt: cửa sổ stall của lần chạy đi theo nó (runAgent `stallMs`), đặt
   * sau lần kiểm tra kế tiếp của watchdog để watchdog, chứ không phải stall, dừng một lần chạy im lặng.
   */
  private idleConfigured?: number
  /** Các thao tác ghi sidechain chưa xong (khi thoát sẽ chờ chúng). */
  private writes = new Set<Promise<unknown>>()
  /**
   * Phần thiết lập (config, model) chạy lần spawn này sau lần spawn khác, để các slot được lấy theo thứ tự
   * model yêu cầu chúng, không theo thứ tự mà phần thiết lập async tình cờ hoàn thành.
   */
  private setup: Promise<unknown> = Promise.resolve()
  /** Lỗi đĩa, báo một lần mỗi lần chạy cho bất kỳ ai đang lắng nghe (TUI hiển thị chúng). */
  onPersistError?: (error: unknown) => void

  constructor(private deps: ManagerDeps) {
    this.limiter = new Limiter(() => this.max)
  }

  /** Thời điểm mà các lần chạy tin là hiện tại; undefined = đồng hồ thật. Một eval phát lại một ngày trong quá khứ. */
  clock?: () => Date
  /** Những gì một eval đã tắt (ablation.ts). */
  disabled?: Ablations

  /** Session mà mỗi lần chạy thuộc về: chỉ các lần chạy của session đang gắn mới thông báo (/clear, /new, resume). */
  private owners = new Map<string, string | undefined>()

  /** Nơi lưu sidechain; undefined (lần chạy headless) = không lưu lại. */
  attachSession(session: { id: string; dir: string } | undefined) {
    this.session = session
  }

  setMax(n: number) {
    this.max = n
    this.limiter.drain()
  }

  onChange(listener: Listener) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private chartListeners = new Set<(chart: ChartData, view: SubagentView, callId: string) => void>()

  /** Tool của một subagent đã vẽ biểu đồ: UI của agent cha hiển thị nó (agent con không có transcript riêng). */
  onChart(listener: (chart: ChartData, view: SubagentView, callId: string) => void) {
    this.chartListeners.add(listener)
    return () => this.chartListeners.delete(listener)
  }

  /** Một lần chạy background đã xong một lượt (completed, failed hoặc stopped): kết quả của nó đã sẵn sàng. */
  onFinished(listener: Listener) {
    this.finished.add(listener)
    return () => this.finished.delete(listener)
  }

  get(id: string): SubagentView | undefined {
    const run = this.runs.get(id)
    return run && viewOf(run)
  }

  list(): SubagentView[] {
    return [...this.runs.values()].map(viewOf)
  }

  /** Dừng một subagent (đang xếp hàng hoặc đang chạy). */
  stop(id: string) {
    const run = this.runs.get(id)
    if (!run || !isActive(run)) return false
    run.controller.abort()
    return true
  }

  /** Dừng mọi thứ vẫn đang xếp hàng hoặc đang chạy (thoát, /clear). Trả về số lượng. */
  stopAll() {
    let n = 0
    for (const run of this.runs.values()) if (this.stop(run.id)) n++
    return n
  }

  /** Chờ các thao tác ghi sidechain đang dở (trước khi process thoát). */
  async flush() {
    await Promise.all([...this.writes])
  }

  /** Câu trả lời của người dùng cho prompt phê duyệt của một subagent, hiển thị dưới lời gọi con đó. */
  recordDecision(agentId: string, callId: string | undefined, text: string) {
    const run = this.runs.get(agentId)
    const call = run?.tools.find((t) => t.callId === callId)
    if (!run || !call) return
    call.decision = text
    this.emit(run)
  }

  /**
   * Khởi động một subagent. Throw ngay khi nó sẽ không có tool nào; mọi thứ về sau
   * (thiết lập model, lỗi provider, abort) đều kết thúc trong kết quả.
   */
  start(spec: StartSpec): SubagentRun {
    // Agent con dùng chung ngân sách request của lượt nhưng không dùng phần dự trữ cho câu trả lời của agent cha (#328):
    // khi còn quá ít, nó sẽ kết thúc trước khi làm được gì, nên agent chính tự trả lời.
    // Các agent con vẫn đang chạy hoặc đang chờ chia nhau phần còn lại đó: mỗi agent giữ SUBAGENT_MIN_REQUESTS trong đó, để
    // một loạt spawn song song không thể cùng vượt qua rồi làm nhau cạn kiệt.
    const room = activeBudget()?.childRoom()
    const others = [...this.runs.values()].filter((r) => r.status === "running" || r.status === "queued").length
    const left = room === undefined ? undefined : room - others * SUBAGENT_MIN_REQUESTS
    if (left !== undefined && left < SUBAGENT_MIN_REQUESTS) {
      throw new Error(
        `Not started: ${Math.max(0, left)} model requests are left for another subagent in this turn's budget (at least ${SUBAGENT_MIN_REQUESTS} needed). Do the step yourself, or answer with the data you already have.`,
      )
    }
    const id = newId()
    const type = spec.type ?? DEFAULT_SUBAGENT_TYPE
    const child = childRegistry(this.deps.parent, { id, type, description: spec.description }, spec.toolFilter, this.deps.skills)
    const run: SubagentRun = {
      id,
      type,
      description: spec.description,
      prompt: spec.prompt,
      parentCallId: spec.parentCallId,
      background: !!spec.background,
      model: "",
      status: "queued",
      createdAt: Date.now(),
      tools: [],
      toolCount: 0,
      usage: { input: 0, output: 0 },
      requests: 0,
      text: "",
      controller: new AbortController(),
      messages: [],
      done: Promise.resolve(undefined as never),
      sessionId: this.session?.id,
      deskRunId: spec.deskRunId,
    }
    const context: RunContext = { child, spec, inbox: [], parentSignal: spec.parentSignal, waiver: spec.waiver ?? this.deps.waiver?.(), profile: this.deps.parent.turnProfile }
    if (spec.schema) child.register(resultTool(spec.schema, (data) => (context.data = data)))
    this.runs.set(id, run)
    this.owners.set(id, this.session?.id)
    this.contexts.set(id, context)
    this.prune()
    run.done = this.loop(run, spec.prompt, true)
    this.emit(run)
    return run
  }

  /**
   * send_message: một agent đang chạy nhận message sau lượt hiện tại của nó; một agent đã xong
   * tiếp tục ở background với cuộc hội thoại của nó (từ bộ nhớ, nếu không thì từ sidechain).
   * `resolve` cung cấp cài đặt của loại agent khi nó phải được dựng lại từ đĩa.
   */
  async continue(id: string, message: string, resolve: (type: string) => TypeSpec | undefined): Promise<"queued" | "resumed"> {
    let run = this.runs.get(id)
    // Agent của session khác (sau /clear hoặc resume) không thuộc cuộc hội thoại này để tiếp tục.
    if (run && this.owners.get(id) !== this.session?.id) run = undefined
    if (!run) run = await this.restore(id, resolve)
    const context = this.contexts.get(id)!
    if (isActive(run)) {
      context.inbox.push(message)
      return "queued"
    }
    context.parentSignal = undefined
    // Khi được tiếp tục ngoài một lượt có waiver (một agent background về sau), một lần đọc thất bại lại giữ nó lần nữa.
    context.waiver = this.deps.waiver?.()
    // Một lần tiếp tục phải tạo ra structured result của riêng nó, không bao giờ trả về kết quả trước đó.
    context.data = undefined
    Object.assign(run, { status: "queued", background: true, controller: new AbortController(), text: "", error: undefined, endedAt: undefined })
    run.done = this.loop(run, message, false)
    this.emit(run)
    return "resumed"
  }

  /** Dựng lại một agent đã xong từ sidechain của nó (session được resume, hoặc đã bị đẩy khỏi bộ nhớ). */
  private async restore(id: string, resolve: (type: string) => TypeSpec | undefined): Promise<SubagentRun> {
    const known = this.list()
      .filter((v) => this.owners.get(v.id) === this.session?.id)
      .map((v) => v.id)
    const missing = () => new Error(`No subagent "${id}".${known.length > 0 ? ` Existing subagents: ${known.join(", ")}.` : ""}`)
    if (!this.session || !/^ag-[a-z0-9]+$/.test(id)) throw missing()
    const text = await readFile(new Sidechain(this.session.dir, id).file, "utf8").catch(() => undefined)
    if (!text) throw missing()
    const entries = text
      .split("\n")
      .filter((l) => l.trim())
      .flatMap((l) => {
        try {
          return [JSON.parse(l) as SidechainEntry]
        } catch {
          return []
        }
      })
    const meta = entries.find((e) => e.type === "agent_meta")
    if (meta?.type !== "agent_meta") throw missing()
    const { messages } = closeDanglingToolCalls(entries.flatMap((e) => (e.type === "message" ? [e.message] : [])))
    const ends = entries.filter((e) => e.type === "agent_end")
    const type = resolve(meta.agentType)
    const spec: StartSpec = {
      ...type,
      type: meta.agentType,
      description: meta.description,
      prompt: meta.prompt,
      model: type?.model ?? { provider: meta.provider || undefined, model: meta.model },
      background: true,
    }
    const child = childRegistry(this.deps.parent, { id, type: meta.agentType, description: meta.description }, spec.toolFilter, this.deps.skills)
    const run: SubagentRun = {
      id,
      type: meta.agentType,
      description: meta.description,
      prompt: meta.prompt,
      parentCallId: meta.parentCallId,
      background: true,
      model: "",
      status: "completed",
      createdAt: Date.parse(meta.createdAt) || Date.now(),
      tools: [],
      toolCount: ends.reduce((n, e) => n + (e.type === "agent_end" ? e.toolCount : 0), 0),
      usage: { input: 0, output: 0 },
      requests: 0,
      text: lastAssistantText(messages),
      controller: new AbortController(),
      messages,
      done: Promise.resolve(undefined as never),
      sessionId: this.session.id,
      deskRunId: meta.deskRunId,
    }
    this.runs.set(id, run)
    this.owners.set(id, this.session.id)
    this.contexts.set(id, { child, spec, inbox: [] })
    return run
  }

  /** Một lần chạy: thiết lập, một slot, rồi các lượt cho tới khi hộp thư trống. */
  private async loop(run: SubagentRun, input: string, first: boolean): Promise<SubagentResult> {
    const context = this.contexts.get(run.id)!
    const { child, spec } = context
    const signal = context.parentSignal ? AbortSignal.any([context.parentSignal, run.controller.signal]) : run.controller.signal
    const session = this.session
    const sidechain = session ? new Sidechain(session.dir, run.id) : undefined
    const persistError = once(this.onPersistError)
    const entries: SidechainEntry[] = []
    const started = Date.now()
    const toolsBefore = run.toolCount
    const usageBefore = { ...run.usage }
    const requestsBefore = run.requests ?? 0
    let release: (() => void) | undefined
    let watchdog: ReturnType<typeof setInterval> | undefined
    let idleStop = false
    let streamed = ""
    /** Vị trí trong `streamed` nơi request vẫn đang streaming bắt đầu (mất kết nối sẽ lấy lại văn bản của nó). */
    let stepStart = 0
    let effort: Effort | undefined
    let failure: RunFailure | undefined
    let attempts = 0
    /** Lượt này kết thúc vì model đã bỏ qua lời gọi tra_ket_qua bị ép. */
    let missedTool = false
    /** Các nguồn thất bại trên mọi lượt của lần chạy này (SubagentResult.dataGaps). */
    const gaps = new Set<string>()
    try {
      const fallback: SidechainEntry[] = []
      const prepared = this.setup.then(async () => {
        const config = await loadConfig()
        this.max = config.subagents?.maxConcurrent ?? this.max
        const idle = config.subagents?.idleMs
        this.idleConfigured = typeof idle === "number" && Number.isFinite(idle) && idle >= 1_000 ? idle : undefined
        this.idleMs = this.idleConfigured ?? SUBAGENT_IDLE_MS
        const resolved = await this.targetFor(spec, config.subagents, fallback)
        effort = subagentEffort(spec, config, resolved)
        return resolved
      })
      this.setup = prepared.catch(() => {})
      const target = await prepared
      run.model = `${target.provider.name} · ${target.model}`
      const fell = fallback.find((e) => e.type === "notice")
      if (fell?.type === "notice") run.notice = fell.text
      // Một mức được ghi trong loại agent, một playbook hoặc subagents.effort mà model này không có
      // vẫn bị hạ xuống (effort.ts); được nói trên dòng của lần chạy, không bao giờ im lặng.
      const sent = effectiveEffort(target, effort)
      if (effort && sent && sent !== effort) run.notice = [run.notice, `effort ${effort} chạy như ${sent}: ${target.model} không có ${effort}`].filter(Boolean).join(" · ")
      if (target.provider.models[target.model]?.tool_call === false) {
        throw new Error(`Model ${target.model} does not support tool calls, so the subagent cannot run. Change "Model cho subagent" in /config.`)
      }
      this.emit(run)
      if (sidechain && session && first) {
        entries.push({
          type: "agent_meta",
          format: 1,
          agentId: run.id,
          agentType: run.type,
          description: run.description,
          prompt: run.prompt,
          parentSessionId: session.id,
          parentCallId: run.parentCallId,
          ...(run.deskRunId ? { deskRunId: run.deskRunId } : {}),
          background: run.background,
          provider: target.provider.id ?? "",
          model: target.model,
          createdAt: new Date(run.createdAt).toISOString(),
        })
      }
      entries.push(...fallback)

      release = await this.limiter.acquire(signal)
      run.status = "running"
      run.startedAt ??= Date.now()
      this.emit(run)

      // Watchdog idle thay cho giới hạn theo thời gian thực: thời gian chờ slot hoặc chờ phê duyệt
      // của người dùng không bao giờ được tính.
      let last = Date.now()
      watchdog = setInterval(() => {
        // Đang chờ người dùng, hoặc chờ một tool vẫn đang chạy (một lệnh shell dài, một lần review
        // của auto mode), không phải là idle.
        const asking = child.gate?.pending().some((r) => r.agent?.id === run.id)
        if (asking || run.tools.some((t) => t.status === "running")) last = Date.now()
        else if (Date.now() - last > this.idleMs) {
          idleStop = true
          run.controller.abort()
        }
      }, watchdogTick(this.idleMs))
      watchdog.unref?.()

      // Mỗi message một lượt: task, rồi bất cứ thứ gì send_message đã xếp hàng trong lúc đó. Khi có
      // schema, một lượt kết thúc mà không có kết quả hợp lệ sẽ được theo sau bởi một lượt nhắc.
      // Các lượt nhắc chỉ có một bước, và bước đó là bước bị ép: các phát hiện đã
      // nằm trong cuộc hội thoại, chỉ thiếu lời gọi. Vì vậy một lần chạy có schema gửi
      // tối đa maxSteps + MAX_RESULT_ATTEMPTS - 1 request (ước tính của ultradesk dựa vào điều này).
      let reminding = false
      const following = () => {
        reminding = false
        if (context.inbox.length > 0) return context.inbox.splice(0).join("\n\n")
        if (spec.schema && context.data === undefined && run.status === "completed" && attempts < MAX_RESULT_ATTEMPTS) {
          reminding = true
          return RESULT_REMINDER
        }
        return undefined
      }
      for (let next: string | undefined = input; next !== undefined; next = following()) {
        const history = run.messages
        streamed = ""
        stepStart = 0
        run.status = "running"
        attempts++
        for await (const event of runAgent({
          history,
          input: next,
          skills: this.deps.skills?.() ?? [],
          registry: child,
          maxSteps: reminding ? 1 : (spec.maxSteps ?? DEFAULT_SUBAGENT_STEPS),
          signal,
          stallMs: this.idleConfigured === undefined ? undefined : this.idleConfigured + 2 * watchdogTick(this.idleConfigured),
          role: "subagent",
          target,
          // Cuộc hội thoại riêng của nó cho các gateway cache theo cuộc hội thoại, ổn định qua các lần resume của agent.
          // Khi không có session đang gắn (ot -p, eval), nó được nhóm vào cuộc hội thoại của process.
          conversationId: childConversation(run.sessionId ?? conversationId(), run.id),
          now: this.clock?.(),
          disabled: this.disabled,
          agentPrompt: spec.agentPrompt,
          serverInstructions: this.deps.serverInstructions,
          // Host tự đọc các ràng buộc cho mọi lượt, bất kể brief của agent chính nói gì.
          constraints: this.deps.constraints,
          // Lượt đầu tiên và các lượt nhắc kết quả là cùng một task: waiver được giữ lúc start/continue.
          // Một message gửi trong lúc đó là việc mới: waiver đang có hiệu lực bây giờ (của chính lần chạy desk, nếu có).
          waive: attempts === 1 || reminding ? context.waiver : (spec.waiver ?? this.deps.waiver?.()),
          // Được dựng lại từ sidechain (send_message sau khi khởi động lại): profile của lượt đang chạy.
          profile: context.profile ?? this.deps.parent.turnProfile,
          effort,
          ...(spec.schema ? { finalTool: RESULT_TOOL, finalPrompt: RESULT_LAST_STEP } : {}),
        })) {
          last = Date.now()
          // Bất cứ thứ gì sau một thông báo retry nghĩa là việc chờ đã kết thúc (request đã được gửi lại).
          if (run.retry && event.type !== "retry") {
            run.retry = undefined
            this.emit(run)
          }
          switch (event.type) {
            case "text-delta":
              streamed += event.text
              break
            case "tool-start":
              run.toolCount++
              run.tools.push({ callId: event.callId, name: event.name, label: event.label, status: "running" })
              if (run.tools.length > MAX_TOOL_VIEWS) run.tools.splice(0, run.tools.length - MAX_TOOL_VIEWS)
              this.emit(run)
              break
            case "tool-end": {
              const call = run.tools.find((t) => t.callId === event.callId)
              if (call) Object.assign(call, { status: event.ok ? "ok" : "error", durationMs: event.durationMs })
              this.emit(run)
              if (event.ok && event.chart) for (const listener of this.chartListeners) listener(event.chart, viewOf(run), event.callId)
              break
            }
            case "retract":
              // Một request bị cắt do mất kết nối sẽ được gửi lại: nửa câu trả lời của nó không phải là báo cáo.
              if (event.steps === 0) streamed = streamed.slice(0, stepStart)
              break
            case "step":
              stepStart = streamed.length
              run.requests = (run.requests ?? 0) + 1
              if (event.servedBy) run.servedBy = { ...run.servedBy, [event.servedBy]: (run.servedBy?.[event.servedBy] ?? 0) + 1 }
              this.emit(run)
              break
            case "step-usage":
              run.usage.input += event.inputTokens
              run.usage.output += event.outputTokens
              this.emit(run)
              break
            case "notice":
              entries.push({ type: "notice", ts: new Date().toISOString(), text: event.text })
              break
            case "retry":
              entries.push({ type: "notice", ts: new Date().toISOString(), text: retryText(event) })
              run.retry = { attempt: event.attempt, max: event.max, until: event.until, label: event.label }
              this.emit(run)
              break
            case "error":
              // Văn xuôi ở chỗ bắt buộc phải có tra_ket_qua là một kết quả bị thiếu, không phải thất bại:
              // các lượt nhắc bên dưới sẽ hỏi lại.
              if (event.kind === "tool-choice" && spec.schema) {
                missedTool = true
                break
              }
              run.error = event.message
              failure = event.kind === "tool-choice" ? "fatal" : event.kind
              break
            case "done": {
              run.messages = [...history, ...event.messages]
              for (const gap of event.dataGaps ?? []) gaps.add(gap)
              const ts = new Date().toISOString()
              for (const message of event.messages) entries.push({ type: "message", ts, message })
              if (event.outcome === "completed") {
                const text = lastAssistantText(event.messages)
                run.text = text === "(không có câu trả lời)" ? "" : text
                // Agent cha chỉ đọc báo cáo: những gì agent con không lấy được phải có trong đó.
                if (event.dataGaps && !spec.schema) run.text = `${run.text}\n\n${gapsNote(event.dataGaps)}`.trim()
                run.status = "completed"
              } else if (missedTool && event.outcome === "failed") {
                run.text = streamed.trim()
                run.status = "completed"
              } else {
                run.text = streamed.trim()
                run.status = event.outcome === "aborted" ? "stopped" : "failed"
              }
              missedTool = false
              break
            }
          }
        }
        if (run.status !== "completed") break
      }
      if (run.status === "running") run.status = signal.aborted ? "stopped" : "failed"
      // Các message đến cho một lượt không bao giờ diễn ra: nói rõ điều đó thay vì bỏ chúng đi.
      if (context.inbox.length > 0) {
        const lost = context.inbox.splice(0)
        run.error = `${run.error ? `${run.error}. ` : ""}${lost.length} follow-up messages were not handled: ${lost.join(" / ").slice(0, 300)}`
      }
      if (idleStop) {
        run.error = `The subagent made no progress for ${idleText(this.idleMs)}, so it was stopped.`
        failure = "stall"
      }
      if (spec.schema && run.status === "completed" && context.data === undefined) {
        run.status = "failed"
        run.error = `The subagent did not return a schema-valid result through ${RESULT_TOOL} after ${attempts} turns.`
        failure = "invalid-output"
      }
    } catch (error) {
      run.status = signal.aborted ? "stopped" : "failed"
      if (!signal.aborted) {
        run.error = describeError(error)
        failure = classifyFailure(error).kind
      }
      run.text = streamed.trim()
    } finally {
      clearInterval(watchdog)
      release?.()
      run.endedAt = Date.now()
      run.retry = undefined
      for (const call of run.tools) if (call.status === "running") call.status = "error"
      this.emit(run)
    }

    // ▸▸: xem lại những gì sub-agent đã làm trước khi kết quả của nó đến agent chính.
    const gate = this.deps.parent.gate
    const warning =
      run.status === "completed" && gate?.mode === "auto" && gate.auto
        ? await gate.auto.handoff({ id: run.id, type: run.type, description: run.description }, signal).catch(() => undefined)
        : undefined
    if (warning) run.text = `${warning}\n\n${run.text}`
    // Các lần từ chối và phê duyệt của nó không còn bị tính cho các lời gọi sau.
    gate?.auto?.log.agentDone({ id: run.id, type: run.type, description: run.description })
    const result: SubagentResult = {
      status: run.status,
      text: run.text,
      error: run.error,
      ...(run.status === "failed" ? { failure: failure ?? "fatal" } : {}),
      ...(context.data !== undefined ? { data: context.data } : {}),
      ...(gaps.size > 0 ? { dataGaps: [...gaps] } : {}),
      toolCount: run.toolCount - toolsBefore,
      usage: { input: run.usage.input - usageBefore.input, output: run.usage.output - usageBefore.output },
      requests: (run.requests ?? 0) - requestsBefore,
      durationMs: run.endedAt! - (first ? (run.startedAt ?? run.createdAt) : started),
    }
    if (sidechain) {
      entries.push({ type: "agent_end", ts: new Date().toISOString(), ...result })
      void sidechain.append(entries, persistError)
      const written = sidechain.writeMeta(
        {
          agentId: run.id,
          agentType: run.type,
          description: run.description,
          status: run.status,
          createdAt: new Date(run.createdAt).toISOString(),
          updatedAt: new Date().toISOString(),
          toolCount: run.toolCount,
          usage: { ...run.usage },
          parentCallId: run.parentCallId,
          ...(run.deskRunId ? { deskRunId: run.deskRunId } : {}),
        },
        persistError,
      )
      this.writes.add(written)
      void written.finally(() => this.writes.delete(written))
    }
    if (run.background && this.owners.get(run.id) === this.session?.id) {
      const view = viewOf(run)
      for (const listener of this.finished) listener(view)
    }
    return result
  }

  /**
   * Model của loại agent, nếu không thì config `subagents`, nếu không thì model của session. Một
   * model được chọn nhưng không dùng được (đã xóa key, provider không còn) sẽ fallback về model của session,
   * kèm một ghi chú: model của session vẫn hoạt động, nên agent con cũng nên hoạt động.
   */
  private async targetFor(spec: StartSpec, config: { provider?: string; model?: string } | undefined, notes: SidechainEntry[]): Promise<Target> {
    const own = spec.model?.model || spec.model?.provider ? spec.model : undefined
    const configured = config?.model || config?.provider ? { provider: config.provider, model: config.model } : undefined
    const chosen = own ?? configured
    if (!chosen) return resolveTarget()
    if (chosen.model === AUTO_MODEL) {
      const picked = await autoTarget(chosen.provider)
      if (picked) {
        notes.push({ type: "notice", ts: new Date().toISOString(), text: `Subagent tự chọn model: ${picked.provider.name} · ${picked.model} (đổi trong /config).` })
        return picked
      }
      notes.push({ type: "notice", ts: new Date().toISOString(), text: "Không tìm thấy model lite phù hợp cho subagent; dùng model của phiên." })
      return resolveTarget()
    }
    try {
      return await resolveTarget(chosen)
    } catch (error) {
      notes.push({ type: "notice", ts: new Date().toISOString(), text: `Không dùng được model cho subagent (${describeError(error)}); dùng model của phiên.` })
      return resolveTarget()
    }
  }

  private prune() {
    const finished = [...this.runs.values()].filter((r) => !isActive(r))
    for (const run of finished.slice(0, Math.max(0, finished.length - MAX_FINISHED))) {
      this.runs.delete(run.id)
      this.contexts.delete(run.id)
      this.owners.delete(run.id)
    }
  }

  private emit(run: SubagentRun) {
    if (this.listeners.size === 0) return
    const view = viewOf(run)
    for (const listener of this.listeners) listener(view)
  }
}

function once(fn: ((error: unknown) => void) | undefined) {
  let called = false
  return (error: unknown) => {
    if (called) return
    called = true
    fn?.(error)
  }
}

