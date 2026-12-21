/**
 * Nơi duy nhất lỗi SQLite trở thành lỗi memory-store. Nơi gọi (UI /memory trong một spec
 * sau) switch theo `kind`; `message` là tiếng Việt. Một message chỉ được trích văn bản người dùng sau khi nó
 * đã qua các bước kiểm tra đầu vào (text.ts), vốn từ chối bí mật; thứ chưa kiểm tra thì không bao giờ được trích.
 */

export type MemoryStoreErrorKind =
  | "newer_schema"
  | "not_a_store"
  | "open_failed"
  | "busy"
  | "write_failed"
  | "corrupt"
  | "conflict"
  | "deleted"
  | "not_found"
  | "invalid"
  | "limit"
  | "secret"
  | "alias_taken"

export class MemoryStoreError extends Error {
  override readonly name = "MemoryStoreError"

  constructor(
    readonly kind: MemoryStoreErrorKind,
    message: string,
    /** Bản ghi hiện tại khi có conflict, để form có thể hiển thị diff. */
    readonly current?: unknown,
  ) {
    super(message)
  }
}

const sqliteCode = (error: unknown) => (error as { code?: unknown }).code

const detail = (error: unknown) => (error instanceof Error ? error.message : String(error))

const isBusy = (code: unknown) => typeof code === "string" && code.startsWith("SQLITE_BUSY")
const isCorrupt = (code: unknown) => typeof code === "string" && code.startsWith("SQLITE_CORRUPT")

const busy = () =>
  new MemoryStoreError("busy", "Kho memory đang bận (một cửa sổ OpenTrading khác đang ghi). Thử lại.")

const corrupt = (error: unknown) =>
  new MemoryStoreError("corrupt", `Dữ liệu trong kho memory bị hỏng: ${detail(error)}`)

/** Lỗi khi mở, kiểm tra hoặc migrate file store. */
export function openError(error: unknown, file: string): MemoryStoreError {
  if (error instanceof MemoryStoreError) return error
  const code = sqliteCode(error)
  if (isBusy(code)) return busy()
  if (isCorrupt(code)) return corrupt(error)
  if (code === "SQLITE_NOTADB") {
    return new MemoryStoreError(
      "not_a_store",
      `File ${file} không phải kho memory của OpenTrading (${detail(error)}). File được giữ nguyên.`,
    )
  }
  return new MemoryStoreError("open_failed", `Không mở được kho memory ${file}: ${detail(error)}`)
}

/** Lỗi bên trong một transaction đọc hoặc ghi. */
export function storeError(error: unknown): MemoryStoreError {
  if (error instanceof MemoryStoreError) return error
  const code = sqliteCode(error)
  if (isBusy(code)) return busy()
  // Cột danh sách không parse được là đã bị hỏng từ bên ngoài store: nói rõ ra, không bao giờ đọc nó như rỗng.
  if (isCorrupt(code) || code === "SQLITE_NOTADB" || error instanceof SyntaxError) return corrupt(error)
  return new MemoryStoreError("write_failed", `Kho memory báo lỗi: ${detail(error)}`)
}
