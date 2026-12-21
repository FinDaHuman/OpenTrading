/**
 * Kết quả của một server dữ liệu OpenTrading nói gì về chính dữ liệu của nó. Một nguồn bị lỗi trả
 * về như một kết quả bình thường (`availability: "unavailable"`, isError false), nên nếu không có phần này thì
 * model và UI sẽ đọc sự cố ngừng hoạt động như là dữ liệu. Ở đây không có retry: negative cache của server
 * trả lời một lần lặp ngay lập tức bằng cùng lỗi đó, và mỗi lời gọi đều tốn quota. Model
 * tự quyết định, dựa trên một dòng nói điều gì đã xảy ra và nó có thể làm gì.
 *
 * Thời gian chờ hay tool thay thế chỉ được nêu khi server đưa ra. Đoán mò sẽ ngăn
 * model thử lại một lần có thể thành công: negative cache thường còn ít hơn nhiều so với 90s của nó.
 */

/** Dòng đầu tiên của một kết quả có nguồn bị lỗi; UI và compaction nhận ra nó. */
export const SOURCE_FAILED_PREFIX = "[Source failed]"

const MAX_WARNING_CHARS = 160
const MAX_ENVELOPE_CHARS = 5_000_000

export interface SourceState {
  availability: "unavailable" | "partial" | "stale"
  reason?: string
  retryable?: boolean
  retryAfterS?: number
  alternatives: string[]
  warning?: string
}

/** Lý do một nguồn bị lỗi, ứng với các giá trị `reason` mà server gửi. */
const REASONS: Record<string, string> = {
  upstream_timeout: "the source timed out",
  upstream_down: "the source is down",
  upstream_rate_limited: "the source is rate-limiting",
  not_configured: "the source is not configured",
  auth_missing: "the source needs a login",
  recent_failure: "the source just failed",
  busy: "the server is overloaded",
}

const strings = (value: unknown) => (Array.isArray(value) ? value.filter((v): v is string => typeof v === "string" && v.length > 0) : [])

/** State của một kết quả không ở trạng thái available rõ ràng; undefined cho mọi trường hợp khác, dù là JSON hay không. */
export function readSourceState(text: string): SourceState | undefined {
  if (text.length > MAX_ENVELOPE_CHARS || !text.includes('"availability"')) return undefined
  let parsed: unknown
  try {
    parsed = JSON.parse(text)
  } catch {
    return undefined
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return undefined
  const env = parsed as Record<string, unknown>
  const availability = env.availability
  if (availability !== "unavailable" && availability !== "partial" && availability !== "stale") return undefined
  const after = env.retry_after_s
  return {
    availability,
    ...(typeof env.reason === "string" ? { reason: env.reason } : {}),
    ...(typeof env.retryable === "boolean" ? { retryable: env.retryable } : {}),
    ...(typeof after === "number" && Number.isFinite(after) && after > 0 ? { retryAfterS: Math.ceil(after) } : {}),
    alternatives: strings(env.alternatives),
    ...(strings(env.warnings)[0] ? { warning: strings(env.warnings)[0]!.slice(0, MAX_WARNING_CHARS) } : {}),
  }
}

/** Tên tool theo cách server đặt: `mcp__server__tool` → `tool`. */
const shortName = (name: string) => name.replace(/^mcp__.+?__/, "")

/**
 * Việc cần làm, dưới dạng mệnh lệnh nêu tên lời gọi: thấy ngày 05/11 trên gemini-3.1-flash-lite, "có thể thử lại"
 * chỉ khiến model gọi lại 1 trong 3 lần chạy, dù gọi lại thì sẽ thành công. Model không có cách nào để chờ, nên
 * thời gian chờ được nêu như một sự thật về nguồn, sau bước mà model có thể làm ngay.
 */
function nextStep(state: SourceState) {
  const alternatives = state.alternatives.join(", ")
  if (alternatives) {
    const later = state.retryable !== false && state.retryAfterS !== undefined ? ` This source can be retried after ${state.retryAfterS}s.` : ""
    return `Call ${alternatives} in the very next step.${later}`
  }
  if (state.retryable === false) return "Calling again will not help."
  if (state.retryAfterS !== undefined) return `This source can be retried after ${state.retryAfterS}s.`
  return "Repeat this exact call once in the next step before concluding the data is missing."
}

const ALTERNATIVES = /(?:Call (.+?) in the very next step|Gọi (.+?) ngay ở bước kế tiếp)/

/**
 * Các tool mà một thông báo đã lưu nêu tên. Đọc từ thông báo vì nó luôn là dòng đầu tiên:
 * sau envelope bên dưới nó còn có dòng provenance, nên toàn bộ văn bản không phải là JSON.
 */
export function noticeAlternatives(text: string): string[] {
  const m = ALTERNATIVES.exec(text.split("\n", 1)[0]!)
  return (m?.[1] ?? m?.[2])?.split(", ") ?? []
}

/** Dòng đặt trước kết quả, để nó được đọc trước envelope. */
export function sourceNotice(toolName: string, state: SourceState): string {
  const detail = state.warning ? `: ${state.warning}` : ""
  if (state.availability === "partial") return `[Partial data]${detail || ": the result is incomplete"}. State this limit when using the figures.`
  if (state.availability === "stale") return `[Stale data]${detail || ": the result is not the latest"}. State the figures' date when using them.`
  const why = (state.reason && REASONS[state.reason]) ?? state.warning ?? "the source is temporarily unavailable"
  return `${SOURCE_FAILED_PREFIX} ${shortName(toolName)}: ${why}. ${nextStep(state)} If it is still missing, report what is missing; never fill in numbers yourself.`
}
