import type { Target } from "../../chat"
import type { AgentOrigin, ToolDef } from "../../tools/types"
import { classify, type ClassifierDeps, type Verdict } from "./classifier"
import { isHardDeny, labelVi, type AutoModeConfig } from "./rules"
import { ActionLog, compactInput, mcpServerOf, type McpServer } from "./transcript"

export { ActionLog } from "./transcript"

/**
 * Bộ review của ▸▸ auto mode: với mỗi hành động mà nếu không sẽ phải hỏi, classifier quyết định.
 * Các quy tắc theo auto mode của Claude Code:
 * - một lần chặn là một lỗi tool mà model đọc ("từ chối và tiếp tục"; denial.ts: không lách
 *   bằng tool khác, việc độc lập vẫn tiếp tục, rồi dừng lại và giải thích);
 * - 3 lần chặn liên tiếp, hoặc 20 lần trong session, thì ngừng quyết định: người dùng được hỏi (hành động đó
 *   và các hành động tiếp theo) cho tới khi họ trả lời một lời hỏi;
 * - không có phán quyết (lỗi, timeout, không đọc được) → hỏi người dùng; lỗi quota (429) còn tạm dừng
 *   classifier 10 phút để quota của người dùng không bị tiêu cho mọi lần gọi
 *   (web side-model.ts guardedNative).
 */

export const MAX_CONSECUTIVE = 3
export const MAX_TOTAL = 20
export const QUOTA_PAUSE_MS = 10 * 60_000

export type Review =
  | { decision: "allow" }
  /** `hard`: một rule hard-deny (message của người dùng hay một rule allow không gỡ được nó). */
  | { decision: "block"; label?: string; reason: string; hard?: boolean }
  /**
   * Thay vào đó hỏi người dùng, và nói lý do (hiển thị trong lời hỏi). `blocked`: lần gọi này đã bị chặn
   * (lần chạm tới giới hạn), nên câu trả lời "no" từ người dùng giữ nguyên lý do của classifier.
   */
  | { decision: "ask"; why: string; blocked?: { label?: string; reason: string; hard?: boolean } }

export interface Denial {
  at: number
  tool: string
  /** Dạng ngắn của lần gọi, cho /permissions. */
  summary: string
  label?: string
  reason: string
  /** Bị chặn bởi một rule hard-deny. */
  hard?: boolean
  /** Key của một lần retry một lần mà người dùng có thể cấp. */
  key: string
  /** MCP server của lần gọi (mcpServerOf), để lần retry được cấp được log cùng với nó. */
  mcp?: McpServer
}

export interface ReviewerDeps {
  /** Model của classifier: config autoMode.model, nếu không thì model của session; undefined = chưa thiết lập. */
  target: () => Promise<Target | undefined>
  config: () => Promise<AutoModeConfig | undefined>
  /** Thư mục workspace, OS và shell, MCP server tin cậy, thông tin git. */
  environment: () => string[] | Promise<string[]>
  /** INVESTOR.md của người dùng cho classifier, nếu có. */
  profile?: () => Promise<string | undefined>
  /** Một cuộc hội thoại mới: ngữ cảnh theo cuộc hội thoại (các git remote) được lấy lại. */
  onReset?: () => void
  classifier?: ClassifierDeps
  now?: () => number
}

const hhmm = (ms: number) => new Date(ms).toLocaleTimeString("vi-VN", { timeZone: "Asia/Ho_Chi_Minh", hour: "2-digit", minute: "2-digit" })

export class AutoReviewer {
  readonly log = new ActionLog()
  consecutive = 0
  total = 0
  pausedUntil?: number
  readonly recent: Denial[] = []
  /** Số request classifier đã dùng trong session này (hiển thị trong /permissions). */
  requests = 0
  private retries = new Set<string>()
  private listeners = new Set<() => void>()

  constructor(private deps: ReviewerDeps) {}

  private now() {
    return this.deps.now?.() ?? Date.now()
  }

  onChange(listener: () => void) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private emit() {
    for (const l of this.listeners) l()
  }

  private resume?: ReturnType<typeof setTimeout>

  /** Classifier đang tạm dừng (quota): tới khi nào. */
  paused(): number | undefined {
    return this.pausedUntil !== undefined && this.pausedUntil > this.now() ? this.pausedUntil : undefined
  }

  /** Một cuộc hội thoại mới (/new, /clear, resume): log rỗng và bộ đếm mới. */
  reset(history: Parameters<ActionLog["rebuild"]>[0] = [], defOf: Parameters<ActionLog["rebuild"]>[1] = () => undefined, visible: Parameters<ActionLog["rebuild"]>[2] = () => "", harness: readonly string[] = []) {
    this.log.rebuild(history, defOf, visible, harness)
    this.deps.onReset?.()
    this.consecutive = 0
    this.total = 0
    this.recent.length = 0
    this.retries.clear()
    this.emit()
  }

  /** Người dùng đã trả lời một lời hỏi: auto mode lại quyết định. */
  userAnswered() {
    this.consecutive = 0
    if (this.total >= MAX_TOTAL) this.total = 0
    this.emit()
  }

  /**
   * Một sub-agent đã xong trong ▸▸: classifier xem lại các hành động của nó. Một flag thêm cảnh báo
   * vào kết quả mà agent chính đọc; không gì bị chặn và các bộ đếm chặn không thay đổi
   * (return check của Claude Code). Không có phán quyết → một ghi chú trung lập. Không có gì để review → undefined.
   */
  async handoff(agent: AgentOrigin, signal: AbortSignal): Promise<string | undefined> {
    const tag = `${agent.type}#${agent.id}`
    // Chỉ đọc dữ liệu tin cậy: không có gì để xem lại (một lần chạy desk gồm các agent nghiên cứu không tốn gì).
    if (!this.log.all().some((e) => e.kind === "action" && e.agent === tag && e.effect)) return undefined
    const unreviewed = (why: string) => `[auto mode] The actions of subagent ${tag} could not be reviewed (${why}).`
    if (this.paused()) return unreviewed("the reviewing model is paused: its quota is exhausted")
    const target = await this.deps.target().catch(() => undefined)
    if (!target) return undefined
    let verdict: Verdict
    try {
      verdict = await classify(
        {
          transcript: this.log.render(),
          action: { tool: "subagent_handoff", input: JSON.stringify({ agent: tag }) },
          environment: await this.deps.environment(),
          config: await this.deps.config(),
          profile: await this.deps.profile?.().catch(() => undefined),
          handoff: tag,
        },
        target,
        signal,
        this.deps.classifier,
      )
    } catch (error) {
      if (signal.aborted) return undefined
      return unreviewed(error instanceof Error ? error.message : String(error))
    }
    this.requests += verdict.requests
    this.emit()
    if (verdict.kind === "allow") return undefined
    if (verdict.kind === "unavailable") return unreviewed(verdict.why)
    return handoffWarning(tag, verdict.rule ? labelVi(verdict.rule) : undefined, verdict.reason)
  }

  /** Một lần gọi đã chạy trong ▸▸ mà không qua classifier (rule, phê duyệt của session, đường nhanh): không còn tính là "liên tiếp" nữa. */
  ranWithoutBlock() {
    if (this.consecutive === 0 || this.consecutive >= MAX_CONSECUTIVE) return
    this.consecutive = 0
    this.emit()
  }

  /**
   * Người dùng cho một lần gọi bị chặn đi qua (/permissions → ctrl+r): lần gọi giống hệt tiếp theo của nó được chạy, và
   * classifier đọc được rằng người dùng đã cho phép nó (lần chặn trước không còn bị tính chống lại nó).
   */
  grantRetry(denial: Denial) {
    this.retries.add(denial.key)
    this.log.approved(denial.tool, denial.summary, undefined, denial.mcp)
  }

  async review(def: ToolDef, input: unknown, agent: AgentOrigin | undefined, signal: AbortSignal): Promise<Review> {
    const compact = compactInput(def, input)
    const key = `${def.name}|${compact}`
    if (this.retries.delete(key)) return { decision: "allow" }
    if (this.consecutive >= MAX_CONSECUTIVE || this.total >= MAX_TOTAL) {
      return { decision: "ask", why: `auto mode đã chặn ${this.consecutive >= MAX_CONSECUTIVE ? `${this.consecutive} lần liên tiếp` : `${this.total} lần trong phiên`}; bạn duyệt lần này` }
    }
    const paused = this.paused()
    if (paused) return { decision: "ask", why: `model duyệt hết quota, tạm hỏi bạn tới ${hhmm(paused)}` }
    const target = await this.deps.target().catch(() => undefined)
    if (!target) return { decision: "ask", why: "chưa có model để duyệt (gõ /model)" }
    const mcp = mcpServerOf(def, input)
    let verdict: Verdict
    let config: AutoModeConfig | undefined
    try {
      config = await this.deps.config()
      verdict = await classify(
        {
          transcript: this.log.render(),
          action: {
            tool: def.name,
            input: compact,
            ...(agent ? { agent: `${agent.type}#${agent.id}` } : {}),
            ...(mcp ? { mcp } : {}),
          },
          environment: await this.deps.environment(),
          config,
          profile: await this.deps.profile?.().catch(() => undefined),
        },
        target,
        signal,
        this.deps.classifier,
      )
    } catch (error) {
      if (signal.aborted) throw error
      return { decision: "ask", why: `model duyệt lỗi: ${error instanceof Error ? error.message : String(error)}` }
    }
    this.requests += verdict.requests
    if (verdict.kind === "allow") {
      this.consecutive = 0
      this.emit()
      return { decision: "allow" }
    }
    if (verdict.kind === "unavailable") {
      if (verdict.quota) {
        this.pausedUntil = this.now() + QUOTA_PAUSE_MS
        // Báo cho thanh trạng thái khi hết thời gian tạm dừng.
        clearTimeout(this.resume)
        this.resume = setTimeout(() => this.emit(), QUOTA_PAUSE_MS + 50)
        this.resume.unref?.()
      }
      this.emit()
      return { decision: "ask", why: verdict.quota ? `model duyệt hết quota (${verdict.why}); tạm hỏi bạn 10 phút` : `model duyệt không trả lời được: ${verdict.why}` }
    }
    this.consecutive++
    this.total++
    const label = verdict.rule ? labelVi(verdict.rule) : undefined
    const hard = isHardDeny(verdict.rule, config) ? { hard: true } : {}
    this.recent.unshift({ at: this.now(), tool: def.name, summary: compact.slice(0, 200), label, reason: verdict.reason, ...hard, key, ...(mcp ? { mcp } : {}) })
    this.recent.splice(20)
    this.emit()
    // Ở mức giới hạn, lần chặn này không phải cuối cùng: người dùng quyết định, nên một chuỗi chặn sai kết thúc ở đây.
    if (this.consecutive >= MAX_CONSECUTIVE || this.total >= MAX_TOTAL) {
      return {
        decision: "ask",
        why: `auto mode chặn ${label ? `[${label}] ` : ""}${verdict.reason} — đã chặn ${this.consecutive >= MAX_CONSECUTIVE ? `${this.consecutive} lần liên tiếp` : `${this.total} lần`}, bạn quyết định`,
        blocked: { ...(label ? { label } : {}), reason: verdict.reason, ...hard },
      }
    }
    this.log.denied(def, input, "auto_mode", verdict.rule, agent)
    return { decision: "block", label, reason: verdict.reason, ...hard }
  }
}

/** Những gì agent chính đọc trước kết quả của một sub-agent khi các hành động của nó bị gắn flag (một cảnh báo, không phải chặn). */
export function handoffWarning(agent: string, label: string | undefined, reason: string) {
  return (
    `[Auto mode safety warning] The reviewing model judged that subagent ${agent} went beyond its task${label ? ` [${label}]` : ""}: ${reason}. ` +
    "The result below is kept as it is. Check the subagent's changes before relying on it, and tell the user if needed."
  )
}
