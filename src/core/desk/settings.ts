import type { Config } from "../config"
import { isEffort, supportedEfforts, type Effort } from "../effort"
import type { CatalogProvider } from "../catalog"
import { DESK_SIZES, type DeskSize } from "./types"

/** Giá trị mặc định được chọn cho các gói miễn phí (Gemini 500 request mỗi ngày, một host MCP 0.1-CPU). */
export const DESK_DEFAULTS = {
  size: "small" as DeskSize,
  /** Giới hạn cứng số agent một lần chạy được khởi động (chốt chặn vòng lặp mất kiểm soát; Claude Code: 1000). */
  maxAgents: 100,
  /** Số agent của một lần chạy cùng lúc, nằm trong subagents.maxConcurrent; giữ ở mức bằng hoặc dưới 4 của MCP. */
  maxConcurrent: 3,
  /** Thẻ phê duyệt cảnh báo khi số request model dự kiến vượt quá con số này. */
  warnRequests: 150,
  /** Giữ các agent anh em có cùng tiền tố prompt trong khoảng thời gian này để chúng đọc cache của agent đầu tiên. */
  staggerMs: 3000,
}

export interface DeskSettings {
  size: DeskSize
  maxAgents: number
  maxConcurrent: number
  /** Giới hạn cứng số request model mỗi lần chạy; undefined = không giới hạn. */
  maxRequests?: number
  warnRequests: number
  effort?: Effort
  model?: { provider?: string; model?: string }
  keyword: boolean
  alwaysOn: boolean
  staggerMs: number
}

const posInt = (v: unknown) => (typeof v === "number" && Number.isInteger(v) && v >= 1 ? v : undefined)

/**
 * Các mức effort của model mà agent desk chạy trên đó (desk.model, nếu không thì subagents.model, nếu không thì model của
 * session): thẻ phê duyệt chỉ đưa ra các mức này. undefined khi model đó chỉ được chọn vào
 * lúc chạy ("auto") hoặc không có trong catalog.
 */
export function deskEffortLevels(config: Pick<Config, "desk" | "subagents" | "provider" | "model">, catalog: Record<string, CatalogProvider>): Effort[] | undefined {
  const own = config.desk?.model ? { provider: config.desk.provider, model: config.desk.model } : config.subagents?.model ? { provider: config.subagents.provider, model: config.subagents.model } : undefined
  const ref = own ?? { provider: config.provider, model: config.model }
  if (!ref.model || ref.model === "auto") return undefined
  const provider = catalog[ref.provider ?? config.provider ?? ""]
  return provider ? supportedEfforts({ provider, model: ref.model }) : undefined
}

/** config.desk với các giá trị mặc định; giá trị vô nghĩa sẽ fallback về mặc định. */
export function deskSettings(config: Pick<Config, "desk">): DeskSettings {
  const d = config.desk ?? {}
  const stagger = typeof d.staggerMs === "number" && Number.isFinite(d.staggerMs) && d.staggerMs >= 0 ? Math.min(d.staggerMs, 10_000) : DESK_DEFAULTS.staggerMs
  return {
    size: DESK_SIZES.includes(d.size as DeskSize) ? (d.size as DeskSize) : DESK_DEFAULTS.size,
    maxAgents: posInt(d.maxAgents) ?? DESK_DEFAULTS.maxAgents,
    maxConcurrent: posInt(d.maxConcurrent) ?? DESK_DEFAULTS.maxConcurrent,
    maxRequests: posInt(d.maxRequests),
    warnRequests: posInt(d.warnRequests) ?? DESK_DEFAULTS.warnRequests,
    effort: isEffort(d.effort) ? d.effort : undefined,
    model: d.model ? { provider: d.provider, model: d.model } : undefined,
    keyword: d.keyword !== false,
    alwaysOn: d.alwaysOn === true,
    staggerMs: stagger,
  }
}
