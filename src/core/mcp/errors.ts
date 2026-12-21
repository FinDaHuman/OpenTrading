/**
 * Lỗi MCP theo cách model đọc chúng (#326). Lỗi của một server có thể là cả một trang HTML (một
 * proxy đứng trước nó), một stack trace, hoặc nhiều đoạn văn xuôi; model cần một dòng
 * ngắn cùng các mã mà nó hành động theo (HTTP status, `error_code` / `reason`, gợi ý retry) để
 * quyết định có thử lại hay nói rõ những gì còn thiếu.
 */

/** Độ dài tối đa của văn bản lỗi MCP mà model đọc; các mã vẫn được giữ kể cả khi văn bản bị cắt. */
export const MAX_MODEL_ERROR = 300

/**
 * Một lỗi mà harness tự viết cho model (lời khuyên retry, quota, đăng nhập): nó
 * vốn đã ngắn và bằng tiếng Anh, nên bộ làm sạch cho nó đi qua nguyên vẹn.
 */
export class McpModelError extends Error {}

/** Các trường envelope đáng giữ lại, theo thứ tự chúng được hiển thị. */
const FIELDS = ["error_code", "error", "reason", "status", "retryable", "retry_after", "retry_after_s"] as const

/** `"key": "short value"` hoặc `"key": 12` / `true`, như JSON hoặc văn bản kiểu JSON viết nó. */
function field(text: string, key: string) {
  const m = new RegExp(`"${key}"\\s*:\\s*(?:"([^"\\\\\\n]{1,60})"|(-?\\d+(?:\\.\\d+)?|true|false)\\b)`).exec(text)
  return m ? (m[1] ?? m[2]) : undefined
}

/** Các mã mà một lỗi thô mang theo, được tìm trước khi cắt để không mất mã nào. */
function codesOf(raw: string, status?: number) {
  const codes: string[] = []
  const http = status ?? Number(/\bHTTP (\d{3})\b/.exec(raw)?.[1] ?? NaN)
  if (Number.isFinite(http)) codes.push(`HTTP ${http}`)
  const rpc = /\bMCP error (-?\d+):/.exec(raw)?.[1]
  if (rpc) codes.push(`code ${rpc}`)
  for (const key of FIELDS) {
    const value = field(raw, key)
    if (value === undefined) continue
    if (key === "status" && Number(value) === http) continue
    codes.push(`${key}=${value}`)
  }
  return codes
}

/** Bỏ các stack frame của JS (`    at f (file:1:2)`) và Python (`Traceback …`, `  File "…"`). */
function dropStacks(text: string) {
  const out: string[] = []
  let frame = false
  for (const line of text.split(/\r?\n/)) {
    if (/^\s+at\s+\S/.test(line) || /^\s*Traceback \(most recent call last\)/.test(line)) continue
    if (/^\s+File "/.test(line)) {
      frame = true
      continue
    }
    // Dòng mã nguồn mà Python in ra dưới mỗi dòng `File`.
    if (frame && /^\s{4,}\S/.test(line)) continue
    frame = false
    out.push(line)
  }
  return out.join("\n")
}

/** Thân lỗi JSON đọc dễ hơn khi là message của nó thay vì JSON. */
function messageOf(text: string) {
  const trimmed = text.trim()
  if (!trimmed.startsWith("{")) return text
  try {
    const parsed = JSON.parse(trimmed) as Record<string, unknown>
    for (const key of ["message", "detail", "error_description", "error"]) {
      const value = parsed[key]
      if (typeof value === "string" && value.trim()) return value
      if (value && typeof value === "object" && typeof (value as { message?: unknown }).message === "string") return (value as { message: string }).message
    }
  } catch {}
  return text
}

/**
 * Một dòng tiếng Anh ngắn cho model: trang HTML rút gọn còn tiêu đề, bỏ các stack
 * frame, gộp khoảng trắng, cắt còn `max` ký tự với các mã nối thêm sau
 * chỗ cắt (`… [HTTP 502, reason=upstream_down]`).
 */
export function modelErrorText(raw: string, opts: { status?: number; max?: number } = {}): string {
  const max = opts.max ?? MAX_MODEL_ERROR
  const codes = codesOf(raw, opts.status)
  let body = raw
  const html = body.search(/<!doctype html|<html[\s>]/i)
  if (html >= 0) {
    const title = body.match(/<title[^>]*>([^<]*)<\/title>/i)?.[1]?.replace(/\s+/g, " ").trim()
    body = `${body.slice(0, html).trim()} [HTML error page${title ? ` "${title}"` : ""}]`
  }
  body = messageOf(dropStacks(body))
    .replace(/\bMCP error -?\d+:\s*/g, "")
    .replace(/<[^>]{1,200}>/g, " ")
    .replace(/\s+/g, " ")
    .trim()
  if (!body) body = "the server reported an error without a message"
  // Các mã chiếm tối đa một nửa chỗ, để một server liệt kê nhiều trường vẫn còn chỗ cho lý do.
  let tag = codes.length > 0 ? ` [${codes.join(", ")}]` : ""
  if (tag.length > max / 2) tag = tag.slice(0, Math.floor(max / 2) - 2) + "…]"
  const room = max - tag.length
  if (body.length > room) body = body.slice(0, room - 1).trimEnd() + "…"
  return body + tag
}
