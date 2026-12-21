import { z } from "zod"
import type { Config } from "../config"
import { loadConfig } from "../config"
import { describeError } from "../chat"
import type { AgentDefinition } from "../agents/schema"
import type { Waiver } from "../memory/binding/bind"
import { Limiter } from "../subagents/limiter"
import type { StartSpec } from "../subagents/manager"
import type { SubagentResult, SubagentView } from "../subagents/types"
import { typeSpec } from "../tools/subagent/spawn"
import { agentKey, callHash, DeskJournal, type DeskMeta, type JournalEntry } from "./journal"
import { CUT_TEXT } from "./notification"
import { cleanLabel } from "./sanitize"
import { deskSettings, type DeskSettings } from "./settings"
import type { AgentOpts, DeskAgentView, DeskContext, DeskRunView, DeskSize, Estimate, Playbook } from "./types"

/** Loại agent khi lời gọi không nêu loại nào: tra cứu dữ liệu chỉ đọc. */
export const DEFAULT_DESK_TYPE = "tra-cuu"
/** Số item một lời gọi parallel()/pipeline() nhận (Claude Code: 4096); vượt quá là lỗi, không bị cắt ngầm. */
export const MAX_ITEMS = 4096
const MAX_LOGS = 200

/** Những gì engine cần từ SubagentManager (test truyền vào một bản giả). */
export interface AgentStarter {
  start(spec: StartSpec): { id: string; done: Promise<SubagentResult> }
  onChange?(listener: (view: SubagentView) => void): () => void
}

export interface DeskDeps {
  starter: AgentStarter
  agents: () => AgentDefinition[]
  playbooks: () => Playbook[]
  config?: () => Promise<Config>
  /** Waiver của lượt chính đang chạy (runtime.turnWaiver): một lần chạy giữ waiver mà nó đã được khởi động cùng. */
  waiver?: () => Waiver | undefined
}

/** Một lời gọi agent() đã thất bại (đã hiện trong danh sách agent của lần chạy, nên không log lại). */
export class DeskAgentError extends Error {
  constructor(message: string) {
    super(message)
    this.name = "DeskAgentError"
  }
}

/** Một lần chạy kết thúc sớm có chủ đích (hết quota, chạm giới hạn, bị dừng): agent() ném lỗi này, parallel() biến nó thành null. */
export class DeskCut extends Error {
  constructor(readonly cut: NonNullable<DeskRunView["cut"]>) {
    super(CUT_TEXT[cut])
    this.name = "DeskCut"
  }
}


interface RunState {
  view: DeskRunView
  playbook: Playbook
  settings: DeskSettings
  /** Số agent của lần chạy này chạy cùng lúc: settings.maxConcurrent, giảm xuống 1 sau một lần bị rate limit. */
  concurrency: number
  /** Số lần thất bại do rate limit đến giờ (lần đầu được retry, lần thứ hai cắt lần chạy). */
  rateLimited: number
  controller: AbortController
  limiter: Limiter
  journal?: DeskJournal
  cache: Map<string, JournalEntry>
  occurrences: Map<string, number>
  phase: string
  paused?: { promise: Promise<void>; release: () => void }
  /** Effort được chọn riêng cho lần chạy này (không kế thừa từ desk.effort): khi resume vẫn giữ nó. */
  effortOverride: boolean
  /** Theo từng tiền tố prompt: được mở khi agent đầu tiên của tiền tố đó có response. */
  stagger: Map<string, { promise: Promise<void>; release: () => void }>
  /** Lựa chọn "chạy mà không …" của người dùng ở lượt đã khởi chạy lần chạy, áp cho mọi agent nó khởi động. */
  waiver?: Waiver
  done: Promise<DeskRunView>
}

const newId = () => `dk-${Math.random().toString(36).slice(2, 8).padEnd(6, "0")}`

export interface DeskStart {
  size?: DeskSize
  effort?: DeskRunView["effort"]
}

/**
 * Chạy các playbook: mỗi agent() trở thành một subagent (foreground, tool chỉ đọc, được gắn nhãn
 * lần chạy), kết quả được ghi vào journal, và mỗi lần chạy có một view để UI hiển thị.
 */
export class DeskEngine {
  private runs = new Map<string, RunState>()
  private listeners = new Set<(view: DeskRunView) => void>()
  private finished = new Set<(view: DeskRunView) => void>()
  private session?: { id: string; dir: string }
  /** Các lần resume đang được thiết lập, theo run id: lần resume thứ hai của cùng lần chạy nhận cùng handle. */
  private resuming = new Map<string, Promise<{ id: string; done: Promise<DeskRunView> }>>()
  onPersistError?: (error: unknown) => void

  constructor(private deps: DeskDeps) {}

  attachSession(session: { id: string; dir: string } | undefined) {
    this.session = session
  }

  onChange(listener: (view: DeskRunView) => void) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  /** Kích hoạt một lần cho mỗi lần chạy khi nó kết thúc: thông báo duy nhất mà agent chính nhận được. */
  onFinished(listener: (view: DeskRunView) => void) {
    this.finished.add(listener)
    return () => this.finished.delete(listener)
  }

  playbook(name: string): Playbook | undefined {
    return this.deps.playbooks().find((p) => p.meta.name === name)
  }

  list(): DeskRunView[] {
    return [...this.runs.values()].map((s) => snapshot(s.view))
  }

  get(id: string): DeskRunView | undefined {
    const state = this.runs.get(id)
    return state && snapshot(state.view)
  }

  /** Chi phí dự kiến của một lần chạy, và thẻ phê duyệt có nên cảnh báo hay không. */
  async estimate(name: string, args: unknown, size?: DeskSize): Promise<Estimate & { size: DeskSize; warn: boolean }> {
    const playbook = this.require(name)
    const settings = deskSettings(await this.config())
    const chosen = size ?? settings.size
    const parsed = parseArgs(playbook, args)
    const estimate = playbook.meta.estimate(parsed, chosen)
    return { ...estimate, size: chosen, warn: estimate.requests > settings.warnRequests || estimate.agents > settings.maxAgents }
  }

  /** Khởi động một lần chạy ở nền; `done` resolve với view cuối cùng của nó. Tham số sai sẽ ném lỗi ngay tại đây. */
  async start(name: string, args: unknown, opts: DeskStart = {}): Promise<{ id: string; done: Promise<DeskRunView> }> {
    // Đọc một lần, ngay bây giờ, bên trong lời gọi desk_run của lượt: các phase sau bắt đầu khi lượt đó đã kết thúc.
    const waiver = this.deps.waiver?.()
    const playbook = this.require(name)
    const parsed = parseArgs(playbook, args)
    return this.launch(newId(), playbook, parsed, opts, new Map(), undefined, waiver)
  }

  /**
   * Chạy lại một lần chạy đã dừng hoặc bị cắt: các agent đã có câu trả lời được lấy lại từ journal của nó.
   * Idempotent trong lúc thiết lập: phần kiểm tra bên dưới và launch() cách nhau bởi các lần đọc file, nên
   * hai lần resume của cùng một lần chạy (bấm r hai lần, model và người dùng cùng lúc) dùng chung một lần launch.
   */
  resume(id: string): Promise<{ id: string; done: Promise<DeskRunView> }> {
    const pending = this.resuming.get(id)
    if (pending) return pending
    const started = this.resumeOnce(id).finally(() => this.resuming.delete(id))
    this.resuming.set(id, started)
    return started
  }

  private async resumeOnce(id: string): Promise<{ id: string; done: Promise<DeskRunView> }> {
    // Lần chạy được resume nhận lựa chọn của lượt đang resume nó (không có khi người dùng resume từ /desk).
    const waiver = this.deps.waiver?.()
    const live = this.runs.get(id)
    if (live && (live.view.status === "running" || live.view.status === "paused")) throw new Error(`Run ${id} vẫn đang chạy.`)
    if (!this.session) throw new Error("Chưa có phiên nào để tìm run.")
    const journal = new DeskJournal(this.session.dir, id)
    const meta = await journal.readMeta()
    if (!meta) throw new Error(`Không tìm thấy run ${id} trong phiên này.`)
    const playbook = this.require(meta.playbook)
    const cache = await journal.load()
    // Effort kế thừa từ desk.effort đi theo config ở thời điểm hiện tại (người dùng có thể đã
    // tăng nó sau khi hết quota); chỉ effort được chọn riêng cho lần chạy này mới được giữ.
    const effort = meta.effortOverride ? meta.effort : undefined
    const handle = await this.launch(id, playbook, parseArgs(playbook, meta.args), { size: meta.size, effort }, cache, meta, waiver)
    if (meta.version !== playbook.meta.version) this.log(this.runs.get(id)!, `Playbook đã đổi phiên bản (${meta.version} → ${playbook.meta.version}): mọi agent chạy lại.`)
    return handle
  }

  stop(id: string) {
    const state = this.runs.get(id)
    if (!state || (state.view.status !== "running" && state.view.status !== "paused")) return false
    this.cut(state, "stop")
    state.controller.abort()
    state.paused?.release()
    return true
  }

  /** Dừng mọi lần chạy đang sống (/clear, /new, exit): mỗi lần chạy bị cắt với trạng thái stopped, nên không agent mới nào bắt đầu. */
  stopAll() {
    let n = 0
    for (const state of this.runs.values()) if (this.stop(state.view.id)) n++
    return n
  }

  /** Tạm dừng: các agent đang chạy sẽ chạy xong; không agent mới nào bắt đầu cho đến khi tiếp tục. */
  pause(id: string) {
    const state = this.runs.get(id)
    if (!state || state.view.status !== "running") return false
    let release!: () => void
    const promise = new Promise<void>((r) => (release = r))
    state.paused = { promise, release }
    state.view.status = "paused"
    this.emit(state)
    return true
  }

  unpause(id: string) {
    const state = this.runs.get(id)
    if (!state?.paused) return false
    const { release } = state.paused
    state.paused = undefined
    if (state.view.status === "paused") state.view.status = "running"
    release()
    this.emit(state)
    return true
  }

  async flush() {
    await Promise.all([...this.runs.values()].map((s) => s.journal?.flush()))
  }

  private require(name: string) {
    const playbook = this.playbook(name)
    if (!playbook) {
      const known = this.deps.playbooks().map((p) => p.meta.name)
      throw new Error(`No playbook "${name}".${known.length ? ` Available: ${known.join(", ")}.` : ""}`)
    }
    return playbook
  }

  private config() {
    return this.deps.config ? this.deps.config() : loadConfig()
  }

  private async launch(
    id: string,
    playbook: Playbook,
    args: unknown,
    opts: DeskStart,
    cache: Map<string, JournalEntry>,
    previous?: DeskMeta,
    waiver?: Waiver,
  ) {
    const settings = deskSettings(await this.config())
    const size = opts.size ?? settings.size
    const effort = opts.effort ?? settings.effort
    const view: DeskRunView = {
      id,
      playbook: playbook.meta.name,
      version: playbook.meta.version,
      args,
      size,
      effort,
      status: "running",
      phases: playbook.meta.phases.map((title) => ({ title, total: 0, done: 0, failed: 0 })),
      agents: [],
      logs: [],
      createdAt: previous ? Date.parse(previous.createdAt) || Date.now() : Date.now(),
      counters: { agents: 0, cached: 0, requests: 0, input: 0, output: 0 },
      sessionId: this.session?.id,
    }
    const state: RunState = {
      view,
      playbook,
      settings: { ...settings, effort },
      effortOverride: opts.effort !== undefined,
      concurrency: settings.maxConcurrent,
      rateLimited: 0,
      controller: new AbortController(),
      limiter: new Limiter(() => state.concurrency),
      journal: this.session ? new DeskJournal(this.session.dir, id) : undefined,
      cache,
      occurrences: new Map(),
      phase: playbook.meta.phases[0] ?? "Chạy",
      stagger: new Map(),
      waiver,
      done: Promise.resolve(undefined as never),
    }
    this.runs.set(id, state)
    this.writeMeta(state)
    state.done = this.execute(state)
    this.emit(state)
    return { id, done: state.done }
  }

  private async execute(state: RunState): Promise<DeskRunView> {
    const { view } = state
    try {
      view.result = await state.playbook.run(this.context(state, state.playbook, 0))
      view.status = view.cut === "stop" ? "stopped" : view.cut ? "partial" : "done"
    } catch (error) {
      if (error instanceof DeskCut || view.cut) {
        view.status = view.cut === "stop" ? "stopped" : "partial"
      } else {
        view.status = "failed"
        view.error = describeError(error)
      }
    } finally {
      state.paused?.release()
      view.endedAt = Date.now()
    }
    this.writeMeta(state)
    this.emit(state)
    const final = snapshot(view)
    for (const listener of this.finished) listener(final)
    return final
  }

  private context(state: RunState, playbook: Playbook, depth: number): DeskContext {
    const prefix = depth > 0 ? `${playbook.meta.name} › ` : ""
    const ctx: DeskContext = {
      args: undefined,
      size: state.view.size,
      agent: (prompt, opts = {}) => this.agent(state, playbook, prompt, { ...opts, phase: opts.phase !== undefined ? prefix + opts.phase : undefined }),
      parallel: (thunks) => {
        if (thunks.length > MAX_ITEMS) throw new Error(`parallel() takes at most ${MAX_ITEMS} tasks, got ${thunks.length}.`)
        return Promise.all(thunks.map((thunk) => Promise.resolve().then(thunk).catch((error) => this.dropped(state, error))))
      },
      pipeline: (items, ...stages) => {
        if (items.length > MAX_ITEMS) throw new Error(`pipeline() takes at most ${MAX_ITEMS} items, got ${items.length}.`)
        return Promise.all(
          items.map((item, index) =>
            stages
              .reduce<Promise<unknown>>((prev, stage) => prev.then((value) => stage(value, item, index)), Promise.resolve(item))
              .catch((error) => this.dropped(state, error)),
          ),
        )
      },
      phase: (title) => {
        state.phase = prefix + title
        phaseOf(state.view, state.phase)
        this.emit(state)
      },
      log: (message) => this.log(state, message),
      budget: {
        maxAgents: state.settings.maxAgents,
        maxRequests: state.settings.maxRequests,
        agents: () => state.view.counters.agents,
        requests: () => state.view.counters.requests,
      },
      playbook: async (name, args, opts) => {
        if (depth >= 1) throw new Error("Playbooks nest only one level deep.")
        const child = this.require(name)
        const childCtx = this.context(state, child, depth + 1)
        childCtx.args = parseArgs(child, args)
        if (opts?.size) childCtx.size = opts.size
        const outer = state.phase
        try {
          return (await child.run(childCtx)) as never
        } finally {
          state.phase = outer
        }
      },
      stopping: () => !!state.view.cut,
    }
    ctx.args = depth === 0 ? state.view.args : undefined
    return ctx
  }

  private async agent(state: RunState, playbook: Playbook, prompt: string, opts: AgentOpts): Promise<never> {
    const { view, settings } = state
    if (view.cut) throw new DeskCut(view.cut)
    const type = opts.type ?? DEFAULT_DESK_TYPE
    if (!playbook.meta.agentTypes.includes(type)) throw new Error(`Playbook ${playbook.meta.name} does not declare the agent type "${type}".`)
    const effort = opts.effort ?? settings.effort
    const model = opts.model ?? settings.model
    // Key giữ những gì playbook yêu cầu, không phải settings: người dùng đổi
    // desk.model sau khi hết quota vẫn nhận lại các agent đã có câu trả lời khi resume.
    const identity = { type, schema: schemaKey(opts.schema), effort: opts.effort, model: opts.model, maxSteps: opts.maxSteps }
    const hash = callHash(playbook.meta.version, prompt, identity)
    const occurrence = state.occurrences.get(hash) ?? 0
    state.occurrences.set(hash, occurrence + 1)
    const key = agentKey(hash, occurrence)
    const phase = opts.phase ?? state.phase
    const entry: DeskAgentView = {
      key,
      label: cleanLabel(opts.label ?? prompt.split("\n")[0] ?? prompt, 60),
      phase,
      type,
      status: "queued",
      requests: 0,
      tokens: { input: 0, output: 0 },
    }
    view.agents.push(entry)
    phaseOf(view, phase).total++

    const cached = state.cache.get(key)
    // Câu trả lời trong journal mà playbook không còn chấp nhận (được ghi trước khi có phần kiểm tra) sẽ chạy lại.
    if (cached && opts.accept?.(cached.value) === undefined) {
      entry.status = "cached"
      entry.agentId = cached.agentId
      const gaps = Array.isArray(cached.dataGaps) ? cached.dataGaps.filter((g): g is string => typeof g === "string") : []
      if (gaps.length > 0) entry.dataGaps = gaps
      view.counters.cached++
      phaseOf(view, phase).done++
      this.emit(state)
      return cached.value as never
    }
    this.emit(state)

    let release: (() => void) | undefined
    const prefix = JSON.stringify([identity.type, identity.schema, identity.effort, identity.model])
    let leads = false
    try {
      if (state.paused) await state.paused.promise
      release = await state.limiter.acquire(state.controller.signal)
      release = await this.holdWhilePaused(state, release)
      // Các giới hạn được kiểm tra khi agent thực sự sắp bắt đầu (agent lấy từ cache không tốn gì). Lần
      // kiểm tra sớm này chỉ giúp agent đã chạm giới hạn khỏi phải chờ stagger; claimAgent bên dưới mới quyết định.
      this.checkCaps(state)
      leads = await this.staggered(state, prefix)
      release = await this.holdWhilePaused(state, release)
      if (view.cut) throw new DeskCut(view.cut)

      const spec = typeSpec(this.deps.agents(), type)
      if (!spec) throw new Error(`No agent type "${type}".`)
      const narrowed = spec.toolFilter
      this.claimAgent(state)
      entry.status = "running"
      const startSpec: StartSpec = {
        ...spec,
        type,
        description: entry.label,
        prompt,
        // Agent của desk chỉ đọc: playbook không bao giờ có thể nới rộng những gì người dùng đã cho phép (ADR 0005).
        toolFilter: (def) => def.readOnly && (!narrowed || narrowed(def)),
        ...(opts.schema ? { schema: opts.schema } : {}),
        ...(effort ? { effort } : {}),
        ...(model ? { model } : {}),
        ...(opts.maxSteps ? { maxSteps: opts.maxSteps } : {}),
        deskRunId: view.id,
        ...(state.waiver ? { waiver: state.waiver } : {}),
        background: false,
        parentSignal: state.controller.signal,
      }
      let run = this.deps.starter.start(startSpec)
      entry.agentId = run.id
      if (leads) this.releaseOnAnswer(state, prefix, run.id)
      leads = false
      this.emit(state)
      let result = await run.done
      // Giới hạn theo phút kéo dài quá request thì retry: làm chậm toàn bộ lần chạy xuống một
      // agent mỗi lúc và thử agent này thêm một lần; lần thứ hai, tính cả lần của retry,
      // dừng lần chạy (có thể resume).
      if (this.rateLimited(state, result)) {
        this.log(state, "Bị giới hạn tốc độ (429): chạy từng agent một và thử lại agent này.")
        this.addRequests(view, entry, result)
        // Retry là thêm một lần khởi động agent: nó được tính vào desk.maxAgents như mọi lần khác.
        this.claimAgent(state)
        run = this.deps.starter.start(startSpec)
        entry.agentId = run.id
        this.emit(state)
        result = await run.done
        this.rateLimited(state, result)
      }
      this.addRequests(view, entry, result)
      const value = result.status === "completed" ? (opts.schema ? result.data : result.text) : undefined
      const rejected = result.status === "completed" ? opts.accept?.(value) : undefined
      if (rejected !== undefined) {
        entry.error = `Unusable result: ${rejected}`
        throw new Error(entry.error)
      }
      if (result.status === "completed") {
        entry.status = "done"
        if (result.dataGaps?.length) entry.dataGaps = [...result.dataGaps]
        phaseOf(view, phase).done++
        state.journal?.append(
          {
            type: "result",
            key,
            label: entry.label,
            phase,
            value,
            requests: entry.requests,
            tokens: entry.tokens,
            agentId: run.id,
            ...(entry.dataGaps ? { dataGaps: entry.dataGaps } : {}),
            ts: new Date().toISOString(),
          },
          this.onPersistError,
        )
        return value as never
      }
      entry.error = result.error
      entry.failure = result.failure
      if (result.failure === "daily-quota") this.cut(state, "quota")
      if (result.status === "stopped" && view.cut) throw new DeskCut(view.cut)
      throw new Error(result.error ?? (result.status === "stopped" ? "The agent was stopped." : "The agent failed."))
    } catch (error) {
      // Agent đầu tiên chưa bao giờ bắt đầu thì không được bắt các agent anh em phải chờ.
      if (leads) state.stagger.get(prefix)?.release()
      // Không bắt đầu vì lần chạy đã bị cắt (giới hạn, quota, dừng — việc chờ slot cũng bị hủy).
      const cut = error instanceof DeskCut ? error.cut : entry.status === "queued" ? view.cut : undefined
      if (entry.status === "queued" || entry.status === "running") {
        if (cut) {
          entry.status = "skipped"
          entry.failure = cut === "stop" ? "stopped" : "cap"
        } else {
          entry.status = "failed"
          entry.error ??= describeError(error)
          phaseOf(view, phase).failed++
        }
      }
      if (cut) throw new DeskCut(cut)
      if (view.cut) throw new DeskCut(view.cut)
      throw error instanceof DeskAgentError || !(error instanceof Error) || entry.status !== "failed" ? error : new DeskAgentError(error.message)
    } finally {
      release?.()
      this.emit(state)
    }
  }

  /** Cắt lần chạy khi nó đã chạm desk.maxAgents hoặc desk.maxRequests; ném lỗi nếu nó đã bị cắt. */
  private checkCaps(state: RunState) {
    const { view, settings } = state
    if (!view.cut) {
      if (view.counters.agents >= settings.maxAgents) this.cut(state, "agents")
      else if (settings.maxRequests !== undefined && view.counters.requests >= settings.maxRequests) this.cut(state, "requests")
    }
    if (view.cut) throw new DeskCut(view.cut)
  }

  /**
   * Kiểm tra các giới hạn và đếm một lần khởi động agent, không có await ở giữa: các agent anh em đã qua
   * một lần kiểm tra trước đó trong lúc chờ (slot, stagger hoặc tạm dừng) không được bắt đầu tất cả cùng lúc.
   * Chỉ các giới hạn riêng của lần chạy (desk.*): subagents.maxConcurrent, dùng chung với spawn_subagent, có thể
   * xếp agent vào queue sau bước này, nhưng nó được đếm ở đây, khi lần chạy yêu cầu nó.
   */
  private claimAgent(state: RunState) {
    this.checkCaps(state)
    state.view.counters.agents++
  }

  /**
   * Đếm một lần thất bại do rate limit: lần đầu làm chậm lần chạy xuống một agent mỗi lúc và báo
   * "retry" (true); bất kỳ lần nào sau đó, tính cả lần của retry, sẽ cắt lần chạy.
   */
  private rateLimited(state: RunState, result: SubagentResult): boolean {
    if (result.failure !== "rate-limit" || state.view.cut) return false
    state.rateLimited++
    if (state.rateLimited === 1) {
      state.concurrency = 1
      return true
    }
    this.cut(state, "rate")
    return false
  }

  /**
   * Lệnh tạm dừng đến trong lúc agent này chờ slot (hoặc stagger) cũng giữ nó lại:
   * slot được trả lại trong lúc tạm dừng, nên lệnh dừng hay tiếp tục không bao giờ phải chờ nó.
   */
  private async holdWhilePaused(state: RunState, release: () => void): Promise<() => void> {
    while (state.paused && !state.view.cut) {
      release()
      await state.paused.promise
      if (state.view.cut) return () => {}
      release = await state.limiter.acquire(state.controller.signal)
    }
    return release
  }

  /**
   * Các agent anh em có cùng tiền tố prompt sẽ chờ (tối đa staggerMs) response của agent đầu tiên,
   * để các request đầu tiên của chúng đọc được cache của nó.
   */
  private async staggered(state: RunState, prefix: string): Promise<boolean> {
    if (state.settings.staggerMs <= 0 || !this.deps.starter.onChange) return false
    const gate = state.stagger.get(prefix)
    if (!gate) {
      let release!: () => void
      const promise = new Promise<void>((r) => (release = r))
      state.stagger.set(prefix, { promise, release })
      return true
    }
    let timer: ReturnType<typeof setTimeout> | undefined
    await Promise.race([gate.promise, new Promise<void>((resolve) => (timer = setTimeout(resolve, state.settings.staggerMs)))])
    clearTimeout(timer)
    return false
  }

  /** Mở cổng của tiền tố khi agent đầu tiên của nó có câu trả lời (một request xong, một tool, hoặc kết thúc). */
  private addRequests(view: DeskRunView, entry: DeskAgentView, result: SubagentResult) {
    entry.requests += result.requests ?? 0
    entry.tokens = { input: entry.tokens.input + result.usage.input, output: entry.tokens.output + result.usage.output }
    view.counters.requests += result.requests ?? 0
    view.counters.input += result.usage.input
    view.counters.output += result.usage.output
  }

  private releaseOnAnswer(state: RunState, prefix: string, agentId: string) {
    const gate = state.stagger.get(prefix)
    if (!gate || !this.deps.starter.onChange) return
    const stopListening = this.deps.starter.onChange((v) => {
      if (v.id !== agentId) return
      const answered = (v.requests ?? 0) > 0 || v.usage.input > 0 || v.tools.length > 0 || (v.status !== "queued" && v.status !== "running")
      if (!answered) return
      stopListening()
      gate.release()
    })
  }

  /** Một item đã thành null: lỗi trong chính code của playbook được log (các lỗi agent đã được liệt kê sẵn). */
  private dropped(state: RunState, error: unknown): null {
    if (!(error instanceof DeskCut) && !(error instanceof DeskAgentError)) this.log(state, `Lỗi trong code playbook: ${describeError(error)}`)
    return null
  }

  private cut(state: RunState, cut: NonNullable<DeskRunView["cut"]>) {
    if (state.view.cut) return
    state.view.cut = cut
    this.log(state, CUT_TEXT[cut])
  }

  private log(state: RunState, message: string) {
    state.view.logs.push(cleanLabel(message, 200))
    if (state.view.logs.length > MAX_LOGS) state.view.logs.splice(0, state.view.logs.length - MAX_LOGS)
    this.emit(state)
  }

  private writeMeta(state: RunState) {
    const { view } = state
    state.journal?.writeMeta(
      {
        format: 1,
        id: view.id,
        playbook: view.playbook,
        version: view.version,
        args: view.args,
        size: view.size,
        effort: view.effort,
        ...(state.effortOverride ? { effortOverride: true } : {}),
        status: view.status,
        cut: view.cut,
        createdAt: new Date(view.createdAt).toISOString(),
        updatedAt: new Date().toISOString(),
        counters: { ...view.counters },
        sessionId: view.sessionId,
      },
      this.onPersistError,
    )
  }

  private emit(state: RunState) {
    if (this.listeners.size === 0) return
    const view = snapshot(state.view)
    for (const listener of this.listeners) listener(view)
  }
}

/** JSON Schema của một result schema, dùng cho key; transform và date không được ném lỗi ở đây. */
function schemaKey(schema: z.ZodObject | undefined) {
  return schema ? z.toJSONSchema(schema, { io: "input", unrepresentable: "any" }) : undefined
}

function parseArgs(playbook: Playbook, args: unknown) {
  const parsed = playbook.meta.args.safeParse(args)
  if (!parsed.success) {
    const issues = parsed.error.issues.map((i) => `${i.path.join(".") || "(root)"}: ${i.message}`).join("; ")
    throw new Error(`Invalid arguments for playbook ${playbook.meta.name}: ${issues}`)
  }
  return parsed.data
}

function phaseOf(view: DeskRunView, title: string) {
  let phase = view.phases.find((p) => p.title === title)
  if (!phase) view.phases.push((phase = { title, total: 0, done: 0, failed: 0 }))
  return phase
}

function snapshot(view: DeskRunView): DeskRunView {
  return {
    ...view,
    phases: view.phases.map((p) => ({ ...p })),
    agents: view.agents.map((a) => ({ ...a, tokens: { ...a.tokens }, ...(a.dataGaps ? { dataGaps: [...a.dataGaps] } : {}) })),
    logs: [...view.logs],
    counters: { ...view.counters },
  }
}
