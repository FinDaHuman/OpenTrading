import { Database } from "bun:sqlite"
import { existsSync } from "node:fs"
import { MemoryStoreError, openError } from "./errors"
import { memoryGate } from "./gate"
import { createStoreContext, type MemoryGate } from "./open"
import { readPresence, readTombstones, type PresenceRef, type PresenceVersion } from "./presence"
import { APPLICATION_ID, SCHEMA_VERSION } from "./schema"

/**
 * memory.db được mở chỉ để đọc, cho các ràng buộc áp dụng bất kể /config đã chọn gì. Khác với
 * openMemoryStore, nó không bao giờ tạo file hay thư mục của file, không bao giờ migrate và không bao giờ ghi, nên một store
 * từ bản build mới hơn, một file lạ hoặc một file hỏng được để nguyên y như cũ.
 *
 * Một migration trong tương lai thay đổi các bảng ràng buộc phải cập nhật bộ đọc này: nó chấp nhận mọi
 * schema version từ 1 tới SCHEMA_VERSION như hiện có.
 */

export type ReadOnlyStore =
  | { state: "missing" }
  /** File chưa có schema (một lần mở đầu tiên đã dừng trước khi dựng nó). */
  | { state: "empty" }
  | {
      state: "open"
      gate: MemoryGate
      /** Chỉ cho bước kiểm tra redaction (presence.ts); không phải đường đọc có kiểm tra policy. */
      presence(refs: readonly PresenceRef[]): PresenceVersion[]
      /** Chỉ cho bước kiểm tra redaction: các ref mà store đã ghi nhận việc xoá (presence.ts). */
      tombstones(refs: readonly PresenceRef[]): PresenceRef[]
      close(): void
    }

/** Điểm nối cho test (spyOn): bước tìm file trước khi SQLite mở nó. */
export const readOnlyDisk = {
  exists: (file: string) => existsSync(file),
}

const pragma = (db: Database, name: string) => (db.query(`PRAGMA ${name}`).get() as Record<string, number>)[name]!

const DEFAULT_BUSY_TIMEOUT_MS = 100

/** Ném MemoryStoreError (newer_schema, not_a_store, corrupt, busy, open_failed). */
export function openStoreReadOnly(file: string, opts: { busyTimeoutMs?: number } = {}): ReadOnlyStore {
  if (!readOnlyDisk.exists(file)) return { state: "missing" }
  let db: Database | undefined
  try {
    // readwrite + create:false: Bun 1.4.2 từ chối riêng { create: false } ("bad parameter or other API
    // misuse") kể cả với file có tồn tại. Không dùng chế độ chỉ đọc: khi đó store WAL cần một file -shm
    // có sẵn và thất bại vô cớ. Không gì bên dưới ghi, và query_only khiến SQLite từ chối việc ghi đằng nào cũng vậy.
    db = new Database(file, { readwrite: true, create: false, strict: true })
    db.run(`PRAGMA busy_timeout = ${opts.busyTimeoutMs ?? DEFAULT_BUSY_TIMEOUT_MS}`)
    db.run("PRAGMA query_only = ON")
    const tables = (db.query("SELECT count(*) AS n FROM sqlite_master").get() as { n: number }).n
    if (tables === 0) {
      db.close(true)
      return { state: "empty" }
    }
    if (pragma(db, "application_id") !== APPLICATION_ID) {
      throw new MemoryStoreError(
        "not_a_store",
        `File ${file} không phải kho memory của OpenTrading. File được giữ nguyên.`,
      )
    }
    const version = pragma(db, "user_version")
    if (version > SCHEMA_VERSION) {
      throw new MemoryStoreError(
        "newer_schema",
        `Kho memory do phiên bản OpenTrading mới hơn tạo ` +
          `(lược đồ bản ${version}, bản này hiểu tới bản ${SCHEMA_VERSION}). Kho được giữ nguyên: ${file}`,
      )
    }
    // Version 0 không có bảng ràng buộc để đọc; chỉ một migration (không bao giờ chạy ở đây) mới thêm nó.
    if (version === 0) {
      db.close(true)
      return { state: "empty" }
    }
  } catch (error) {
    // close(true) giải phóng file ngay; nếu không, Windows khoá nó cho tới khi mọi statement được thu gom.
    db?.close(true)
    // File đã biến mất giữa lúc tìm và lúc mở (bị người dùng hoặc cửa sổ khác chuyển đi): không có gì để đọc.
    if ((error as { code?: unknown }).code === "SQLITE_CANTOPEN" && !readOnlyDisk.exists(file)) {
      return { state: "missing" }
    }
    throw openError(error, file)
  }
  const conn = db
  const { ctx } = createStoreContext(conn, () => new Date(), opts.busyTimeoutMs ?? DEFAULT_BUSY_TIMEOUT_MS)
  let closed = false
  return Object.freeze({
    state: "open" as const,
    gate: Object.freeze(memoryGate(ctx)),
    presence: (refs: readonly PresenceRef[]) => ctx.read(() => readPresence(conn, refs)),
    tombstones: (refs: readonly PresenceRef[]) => ctx.read(() => readTombstones(conn, refs)),
    close() {
      if (closed) return
      closed = true
      conn.close(true)
    },
  })
}
