import { stat } from "node:fs/promises"
import type { MemoryRole } from "../policy"
import { MemoryStoreError } from "../store/errors"
import { openStoreReadOnly } from "../store/read-only"
import { DEADLINE_MS, diskReason, isPassingCode, ReadTimeout, timedRead, timeoutReason } from "./timed-read"

/**
 * Các ràng buộc của người dùng như host gửi cho agent chính và mọi sub-agent, bất kể /config
 * chọn gì cho memory. Mỗi lần đọc mở memory.db chỉ-đọc và đóng ngay: không bao giờ giữ handle nào,
 * nên Windows không bao giờ thấy file bị giữ, và đổi memory trong /config không cần đóng gì ở đây.
 */

export interface ConstraintLine {
  id: number
  version: number
  text: string
}

/** Lý do một nguồn không đọc được: hiển thị cho người dùng, và dạng ngắn cho model hoặc agent chính. */
export interface SourceFailure {
  file: string
  /** Lý do ngắn bằng tiếng Việt, không bao giờ là nội dung file. */
  reason: string
  /** Sẽ không tự hết (schema mới hơn, file lạ, dữ liệu hỏng): khi đó thông báo chỉ ra cách thoát. */
  lasting: boolean
  newerSchema: boolean
}

export type ConstraintRead =
  | { state: "none" }
  | { state: "loaded"; lines: ConstraintLine[] }
  | { state: "failed"; failure: SourceFailure }

export interface ConstraintReader {
  readonly file: string
  read(role: Extract<MemoryRole, "main_agent" | "subagent">): Promise<ConstraintRead>
}

export interface ConstraintReaderOptions {
  /** Toàn bộ lần đọc, kể cả các lần retry. */
  deadlineMs?: number
  /** Lỗi tạm thời được retry khi lỗi đầu tiên còn mới hơn khoảng này. */
  retryWindowMs?: number
  /** Một lần mở chờ khóa của cửa sổ khác bao lâu. */
  busyTimeoutMs?: number
}

/**
 * Điểm nối cho test (spyOn). bun:sqlite là đồng bộ và không thể cắt ngang, nên một lần xem bất đồng bộ
 * vào file được thực hiện trước: ổ đĩa chưa sẵn sàng sẽ treo ở đây, nơi deadline có hiệu lực.
 */
export const constraintDisk = {
  async probe(file: string): Promise<"missing" | "present"> {
    try {
      await stat(file)
      return "present"
    } catch (error) {
      const code = (error as { code?: unknown }).code
      if (code === "ENOENT" || code === "ENOTDIR") return "missing"
      throw error
    }
  },
}

const BUSY_TIMEOUT_MS = 100

const LASTING_KINDS = new Set(["newer_schema", "not_a_store", "corrupt"])

/** Cùng câu chữ mà notebook dùng cho model. */
const STORE_REASON: Record<string, string> = {
  newer_schema: "kho do phiên bản OpenTrading mới hơn tạo",
  not_a_store: "file không phải kho memory của OpenTrading",
  corrupt: "dữ liệu trong kho bị hỏng",
  busy: "một cửa sổ OpenTrading khác đang nâng cấp kho",
  open_failed: "không mở được file kho",
}

/** Lỗi đĩa đáng để retry, hoặc kho dữ liệu đang bận vì cửa sổ khác đang ghi. */
export const isPassing = (error: unknown) => (error instanceof MemoryStoreError ? error.kind === "busy" : isPassingCode(error))

export function failureOf(file: string, error: unknown, deadlineMs: number): SourceFailure {
  if (error instanceof MemoryStoreError) {
    return {
      file,
      reason: STORE_REASON[error.kind] ?? "kho báo lỗi khi đọc",
      lasting: LASTING_KINDS.has(error.kind),
      newerSchema: error.kind === "newer_schema",
    }
  }
  const reason = error instanceof ReadTimeout ? timeoutReason(deadlineMs) : diskReason(error)
  return { file, reason, lasting: false, newerSchema: false }
}

export function createConstraintReader(file: string, opts: ConstraintReaderOptions = {}): ConstraintReader {
  const deadlineMs = opts.deadlineMs ?? DEADLINE_MS
  const busyTimeoutMs = opts.busyTimeoutMs ?? BUSY_TIMEOUT_MS

  async function once(role: "main_agent" | "subagent"): Promise<ConstraintRead> {
    if ((await constraintDisk.probe(file)) === "missing") return { state: "none" }
    const store = openStoreReadOnly(file, { busyTimeoutMs })
    if (store.state !== "open") return { state: "none" }
    try {
      // Bảng chính sách quyết định mỗi vai trò đọc gì; ở đây chỉ lấy các ràng buộc từ nó.
      const lines = store.gate
        .read(role, "system")
        .filter((item) => item.kind === "constraint")
        .map((item) => ({
          id: item.fields.id as number,
          version: item.fields.version as number,
          text: item.fields.text as string,
        }))
      return { state: "loaded", lines }
    } finally {
      store.close()
    }
  }

  return {
    file,
    async read(role) {
      try {
        return await timedRead(() => once(role), { passing: isPassing, deadlineMs, retryWindowMs: opts.retryWindowMs })
      } catch (error) {
        return { state: "failed", failure: failureOf(file, error, deadlineMs) }
      }
    },
  }
}
