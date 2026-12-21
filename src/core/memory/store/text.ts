import { countChars, MEMORY_LIMITS, type LimitKey } from "../limits"
import { MemoryStoreError } from "./errors"
import { looksLikeSecret } from "./secrets"

/**
 * Mọi đầu vào mà một lần ghi lưu lại đều đi qua đây: văn bản (NFC, đã trim, không rỗng, không có bí mật, trong
 * giới hạn của nó), giá trị enum và kích thước danh sách. Một nơi duy nhất, để đường ghi mới không thể quên một bước kiểm tra.
 * Thông báo lỗi nêu tên trường và không bao giờ lặp lại những gì đã gõ: đó có thể là bí mật.
 */

function overLimit(label: string, n: number, max: number) {
  return new MemoryStoreError("limit", `«${label}» dài ${n} ký tự, vượt giới hạn ${max}.`)
}

/** Trường văn bản bắt buộc, được lưu không có khoảng trắng bao quanh (dấu xuống dòng thừa ở cuối khi dán không phải nội dung). */
export function requiredText(label: string, value: string, limit: LimitKey): string {
  const text = value.normalize("NFC").trim()
  if (!text) throw new MemoryStoreError("invalid", `«${label}» không được để trống.`)
  // Thông báo không bao giờ trích văn bản, kể cả khi đã mask: nó chính là bí mật.
  if (looksLikeSecret(text)) {
    throw new MemoryStoreError(
      "secret",
      `«${label}» có chuỗi giống khoá bí mật (khoá API). ` +
        "Kho memory không lưu khoá; bỏ chuỗi đó rồi lưu lại.",
    )
  }
  const n = countChars(text)
  const max = MEMORY_LIMITS[limit].max
  if (n > max) throw overLimit(label, n, max)
  return text
}

/** Trường văn bản tuỳ chọn: thiếu hoặc rỗng được lưu là không có. */
export function optionalText(label: string, value: string | undefined, limit: LimitKey): string | undefined {
  if (value === undefined || !value.trim()) return undefined
  return requiredText(label, value, limit)
}

/** Danh sách văn bản ngắn (điều kiện, tag): mọi mục đều bắt buộc, số lượng bị giới hạn. */
export function textList(label: string, values: readonly string[], count: LimitKey, each: LimitKey): string[] {
  const max = MEMORY_LIMITS[count].max
  if (values.length > max) {
    throw new MemoryStoreError("limit", `«${label}» có ${values.length} mục, vượt giới hạn ${max}.`)
  }
  return values.map((value, i) => requiredText(`${label} ${i + 1}`, value, each))
}

/** Giá trị enum được kiểm tra lúc chạy: kiểu dữ liệu chặn nó lúc biên dịch, nhưng phép ép kiểu của nơi gọi thì không. */
export function oneOf<T extends string>(label: string, value: T, allowed: readonly T[]): T {
  if (!allowed.includes(value)) {
    throw new MemoryStoreError("invalid", `«${label}» không hợp lệ; chỉ nhận: ${allowed.join(", ")}.`)
  }
  return value
}

/** Kích thước danh sách so với giới hạn của nó. */
export function checkCount(label: string, n: number, limit: LimitKey) {
  const max = MEMORY_LIMITS[limit].max
  if (n > max) throw new MemoryStoreError("limit", `«${label}» có ${n} mục, vượt giới hạn ${max}.`)
}

/** Tổng trên các mục đang hoạt động của một loại sau lần lưu này, được kiểm tra bên trong transaction ghi. */
export function checkTotal(label: string, current: number, adding: number, limit: LimitKey) {
  const max = MEMORY_LIMITS[limit].max
  if (current + adding > max) {
    throw new MemoryStoreError(
      "limit",
      `Tổng ${label} đang có hiệu lực sẽ là ${current + adding} ký tự, ` +
        `vượt giới hạn ${max} (hiện có ${current}).`,
    )
  }
}
