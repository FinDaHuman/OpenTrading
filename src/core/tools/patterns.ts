import { sanitize } from "../mcp/naming"

/** Một tên có ký tự đại diện `*` chuyển thành phần thân regex; các ký tự khác được làm sạch như tên tool. */
const glob = (text: string) => text.split("*").map(sanitize).join("[A-Za-z0-9_-]*")

/**
 * Các tool mà một mục `requires_tools` của skill nêu tên. Các dạng viết, để người viết skill không cần biết
 * cách đặt tên `mcp__server__tool` của harness:
 * - tên đầy đủ: `mcp__opentrading__vn_quote_history`, `current_time`
 * - `server/tool`: `opentrading/vn_quote_history`
 * - tên tool trần, khớp với tool có sẵn hoặc tool của bất kỳ server nào: `vn_quote_history`
 * `*` khớp với bất kỳ chuỗi ký tự tên nào trong mỗi dạng (`opentrading/vn_*_ohlcv`).
 */
export function matchToolPattern(pattern: string, names: Iterable<string>): string[] {
  const p = pattern.trim()
  if (!p) return []
  let regex: RegExp
  const slash = p.indexOf("/")
  if (slash > 0) regex = new RegExp(`^mcp__${glob(p.slice(0, slash))}__${glob(p.slice(slash + 1))}$`)
  else if (p.startsWith("mcp__")) regex = new RegExp(`^${glob(p)}$`)
  else regex = new RegExp(`^(mcp__[A-Za-z0-9_-]+__)?${glob(p)}$`)
  return [...names].filter((n) => regex.test(n))
}
