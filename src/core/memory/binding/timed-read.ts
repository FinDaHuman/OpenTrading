/**
 * Deadline và chính sách retry duy nhất cho hai lần đọc của phần binding lượt (INVESTOR.md và kho
 * ràng buộc), cùng câu chữ dùng để hiển thị lỗi đĩa. Một lần đọc thất bại không bao giờ bị biến thành "không
 * có gì": nơi gọi nhận lỗi và giữ lượt lại.
 */

const DEADLINE_MS = 2000
// Phần mềm diệt virus và công cụ đồng bộ trên Windows giữ file trong chốc lát: retry trong tổng cộng chưa tới một giây.
const RETRY_WINDOW_MS = 900
const RETRY_DELAYS_MS = [100, 200, 300]

/** Đã quá deadline (ổ đĩa chưa sẵn sàng, ổ mạng chia sẻ bị treo). */
export class ReadTimeout extends Error {}

export const errorCode = (error: unknown) => String((error as { code?: unknown }).code ?? "")

const REASONS: Record<string, string> = {
  EACCES: "không có quyền đọc file",
  EPERM: "không có quyền đọc file",
  EBUSY: "file đang bị chương trình khác giữ",
  EAGAIN: "file đang bị chương trình khác giữ",
  EISDIR: "đường dẫn là thư mục, không phải file",
  // Không bao giờ dùng mã gốc: retry.ts đọc "ETIMEDOUT" trong lỗi là lỗi mạng và sẽ retry cả lần chạy.
  ETIMEDOUT: "ổ đĩa không phản hồi",
}

/** Lý do ngắn bằng tiếng Việt cho lỗi đĩa; không bao giờ là nội dung file. */
export function diskReason(error: unknown): string {
  const code = errorCode(error)
  return REASONS[code] ?? `lỗi ${code || "không rõ"}`
}

const duration = (ms: number) => (ms < 1000 ? `${ms} ms` : `${ms / 1000} giây`)

export function timeoutReason(deadlineMs: number): string {
  return `đọc quá ${duration(deadlineMs)} (ổ đĩa chưa sẵn sàng?)`
}

/** Các lỗi đĩa đáng retry; mỗi reader tự thêm lỗi riêng (kho dữ liệu bận). */
export const isPassingCode = (error: unknown) => ["EBUSY", "EPERM", "EAGAIN"].includes(errorCode(error))

/**
 * Chạy `once`, retry cách nhau 100, 200, 300 ms khi `passing` cho biết lỗi là tạm thời và lần
 * thất bại đầu tiên còn mới hơn khoảng cửa sổ, tất cả trong một deadline. Ném ReadTimeout hoặc lỗi cuối cùng.
 */
export async function timedRead<T>(
  once: () => Promise<T>,
  opts: { passing: (error: unknown) => boolean; deadlineMs?: number; retryWindowMs?: number },
): Promise<T> {
  const retryWindowMs = opts.retryWindowMs ?? RETRY_WINDOW_MS
  const withRetries = async () => {
    let firstFailure: number | undefined
    for (let attempt = 0; ; attempt++) {
      try {
        return await once()
      } catch (error) {
        firstFailure ??= Date.now()
        const delay = RETRY_DELAYS_MS[attempt]
        if (!opts.passing(error) || delay === undefined || Date.now() - firstFailure + delay > retryWindowMs) throw error
        await Bun.sleep(delay)
      }
    }
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  const deadline = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new ReadTimeout()), opts.deadlineMs ?? DEADLINE_MS)
  })
  try {
    return await Promise.race([withRetries(), deadline])
  } finally {
    clearTimeout(timer)
  }
}

export { DEADLINE_MS }
