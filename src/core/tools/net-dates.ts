/**
 * Ngày JSON kiểu ASP.NET ("/Date(1791532464487)/", ms tính từ epoch) đổi thành ISO 8601 theo giờ Việt Nam.
 *
 * Các tool MCP lấy dữ liệu từ Vietstock gửi nguyên dạng thô (stock_overview, financial_ratios,
 * company_events…). Model không đọc được chúng: ngày 11/10 Gemini đã lấy provenance.as_of, tức
 * thời điểm lấy dữ liệu ngày Chủ nhật, làm ngày giao dịch của dữ liệu thứ Sáu. Server cũng đang được sửa
 * (opentrading-mcp#10); đoạn này xử lý kết quả từ bất kỳ server nào trong lúc chờ và cả sau đó.
 */

const VN_OFFSET_MS = 7 * 3_600_000
/** Nguyên một giá trị chuỗi JSON: "/Date(ms)/" hoặc "/Date(ms+0700)/", dấu gạch chéo có thể bị escape. */
const NET_DATE = /"\\?\/Date\((-?\d{1,15})(?:[+-]\d{4})?\)\\?\/"/g

const pad = (n: number) => String(n).padStart(2, "0")

/** Nửa đêm giờ Việt Nam → "YYYY-MM-DD"; mọi thời điểm khác → "YYYY-MM-DDTHH:MM:SS+07:00". */
export function isoFromNetDate(ms: number): string | undefined {
  if (!Number.isFinite(ms)) return undefined
  const vn = new Date(ms + VN_OFFSET_MS)
  if (Number.isNaN(vn.getTime())) return undefined
  const day = `${vn.getUTCFullYear()}-${pad(vn.getUTCMonth() + 1)}-${pad(vn.getUTCDate())}`
  const [h, m, s] = [vn.getUTCHours(), vn.getUTCMinutes(), vn.getUTCSeconds()]
  return h === 0 && m === 0 && s === 0 ? day : `${day}T${pad(h)}:${pad(m)}:${pad(s)}+07:00`
}

/** Một thời điểm theo giờ Việt Nam, "YYYY-MM-DDTHH:MM:SS+07:00" (nguồn web: lúc trang được đọc). */
export function vnStamp(ms = Date.now()): string {
  const vn = new Date(ms + VN_OFFSET_MS)
  return `${vnDay(ms)}T${pad(vn.getUTCHours())}:${pad(vn.getUTCMinutes())}:${pad(vn.getUTCSeconds())}+07:00`
}

/**
 * Ngày ở Việt Nam, "YYYY-MM-DD". Trước đây các tool web dùng ngày UTC: lúc 03:23 ngày 30/10 ở Việt Nam
 * tiêu đề kết quả tìm kiếm ghi "2026-10-29".
 */
export function vnDay(ms = Date.now()): string {
  const vn = new Date(ms + VN_OFFSET_MS)
  return `${vn.getUTCFullYear()}-${pad(vn.getUTCMonth() + 1)}-${pad(vn.getUTCDate())}`
}

/** Mọi ngày .NET nằm trong dấu nháy ở đầu ra văn bản của tool đều được viết lại; mọi thứ khác giữ nguyên. */
export function normalizeNetDates(text: string): string {
  if (!text.includes("Date(")) return text
  return text.replace(NET_DATE, (whole, ms: string) => {
    const iso = isoFromNetDate(Number(ms))
    return iso ? `"${iso}"` : whole
  })
}
