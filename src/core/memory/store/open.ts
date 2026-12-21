import { Database } from "bun:sqlite"
import { closeSync, mkdirSync, openSync } from "node:fs"
import path from "node:path"
import { constraintReads, constraintWrites } from "./constraints"
import { decisionReads, decisionWrites } from "./decisions"
import { MemoryStoreError, openError, storeError } from "./errors"
import { memoryGate } from "./gate"
import { lessonReads, lessonWrites } from "./lessons"
import { APPLICATION_ID, MIGRATIONS, type Migration } from "./schema"
import { subjectReads, subjectWrites } from "./subjects"
import { thesisReads, thesisWrites } from "./theses"

/**
 * Mở memory.db từ một đường dẫn tường minh; không có gì ở đây tự xác định thư mục dữ liệu, nên một
 * test chỉ có thể đụng tới thư mục tạm của nó. API là đồng bộ (vì bun:sqlite đồng bộ); lần chờ duy nhất
 * nó có thể làm, chờ write lock của tiến trình khác, bị giới hạn bởi `busyTimeoutMs`.
 */

export interface MemoryStoreOptions {
  now?: () => Date
  /** Một lần ghi chờ lần ghi của cửa sổ khác bao lâu trước khi thất bại với "busy". Phải luôn dưới mức chờ 2 s của UI. */
  busyTimeoutMs?: number
  /** Điểm nối cho test: các bước migration chạy thay cho các bước thật. */
  migrations?: readonly Migration[]
}

/** Những gì các module theo từng loại nhận được: connection, đồng hồ, và cách ghi duy nhất. */
export interface StoreContext {
  readonly db: Database
  /** Một timestamp cho mỗi thao tác, để valid_to của một version bằng đúng valid_from của version kế tiếp. */
  now(): string
  /** Chạy `fn` trong BEGIN IMMEDIATE: bước kiểm tra version và lần ghi không thể bị tiến trình khác chen vào giữa. */
  write<T>(fn: () => T): T
  /** Chạy `fn` và ánh xạ lỗi SQLite theo cùng cách các lần ghi làm. */
  read<T>(fn: () => T): T
  /**
   * Sau một lần xoá đã commit: chuyển WAL vào file store và cắt ngắn nó, để văn bản đã xoá
   * không còn lưu lại trong memory.db-wal. Cố gắng hết mức; xem phần cài đặt.
   */
  flushDeleted(): void
}

export type MemoryReader = Readonly<
  ReturnType<typeof constraintReads> &
    ReturnType<typeof subjectReads> &
    ReturnType<typeof thesisReads> &
    ReturnType<typeof lessonReads> &
    ReturnType<typeof decisionReads>
>
export type MemoryWriter = Readonly<
  ReturnType<typeof constraintWrites> &
    ReturnType<typeof subjectWrites> &
    ReturnType<typeof thesisWrites> &
    ReturnType<typeof lessonWrites> &
    ReturnType<typeof decisionWrites>
>
export type MemoryGate = Readonly<ReturnType<typeof memoryGate>>

export interface MemoryStore {
  readonly path: string
  /** Mọi loại, kể cả quyết định và mục đã xoá: chỉ cho màn hình /memory riêng của người dùng. */
  readonly reader: MemoryReader
  readonly writer: MemoryWriter
  /** Đường đọc có kiểm tra policy; phần duy nhất của store được trao cho code hướng tới model. */
  readonly gate: MemoryGate
  /** True khi store đã thay đổi (ở đây hoặc ở cửa sổ khác) kể từ lần gọi trước. */
  changed(): boolean
  close(): void
}

const DEFAULT_BUSY_TIMEOUT_MS = 1000

const pragma = (db: Database, name: string) => (db.query(`PRAGMA ${name}`).get() as Record<string, number>)[name]!

/**
 * File store mới được tạo chỉ chủ sở hữu truy cập được (cùng quy tắc như auth.json) ở nơi OS có các mode như vậy;
 * SQLite cho -wal/-shm cùng mode đó. Cửa sổ khác có thể tạo nó trước: EEXIST là bình thường.
 */
function createPrivateFile(file: string) {
  if (process.platform === "win32") return
  try {
    closeSync(openSync(file, "wx", 0o600))
  } catch (error) {
    if ((error as { code?: unknown }).code !== "EEXIST") throw error
  }
}

const newerSchema = (file: string, version: number, known: number) =>
  new MemoryStoreError(
    "newer_schema",
    `Kho memory do phiên bản OpenTrading mới hơn tạo ` +
      `(lược đồ bản ${version}, bản này hiểu tới bản ${known}). ` +
      `Kho được giữ nguyên: ${file}`,
  )

function prepare(db: Database, file: string, migrations: readonly Migration[]) {
  // Đọc trước khi ghi bất cứ thứ gì: file mới hơn hoặc file lạ phải được để nguyên y như cũ.
  const tables = (db.query("SELECT count(*) AS n FROM sqlite_master").get() as { n: number }).n
  if (tables > 0 && pragma(db, "application_id") !== APPLICATION_ID) {
    throw new MemoryStoreError(
      "not_a_store",
      `File ${file} không phải kho memory của OpenTrading. File được giữ nguyên.`,
    )
  }
  const version = pragma(db, "user_version")
  if (version > migrations.length) throw newerSchema(file, version, migrations.length)
  // Thiết lập theo từng connection: chúng không lấy lock.
  db.run("PRAGMA foreign_keys = ON")
  // Xoá sẽ đặt content thành NULL; việc này cũng ghi đè số không lên các byte cũ trong file store (và flushDeleted
  // làm rỗng WAL). Điều đó thu hẹp những gì còn lại trên đĩa; nó không phải xoá vật lý: bản sao lưu và những gì
  // đã gửi tới provider nằm ngoài tầm với, nên UI không bao giờ hứa điều đó.
  db.run("PRAGMA secure_delete = ON")
  // Đã cập nhật mới nhất: mở mà không lấy write lock, nên lần ghi dài của cửa sổ khác không thể chặn nó.
  if (version === migrations.length) return
  // File system không hỗ trợ WAL giữ journal mode cũ; store vẫn đúng, chỉ kém đồng thời hơn.
  db.run("PRAGMA journal_mode = WAL")
  // Mỗi transaction một bước, đọc lại version bên trong nó: cửa sổ khác có thể đã migrate
  // trong lúc đó, có thể bằng một bản build mới hơn bản này.
  for (;;) {
    const done = db
      .transaction(() => {
        const at = pragma(db, "user_version")
        if (at > migrations.length) throw newerSchema(file, at, migrations.length)
        if (at === migrations.length) return true
        migrations[at]!(db)
        db.run(`PRAGMA user_version = ${at + 1}`)
        db.run(`PRAGMA application_id = ${APPLICATION_ID}`)
        return false
      })
      .immediate()
    if (done) return
  }
}

/**
 * Ngữ cảnh mà các module theo từng loại chạy trong đó. Chỉ export cho test; store tự dựng ngữ cảnh của nó.
 * `takeWrote` báo (và đặt lại) việc connection này đã commit một lần ghi kể từ lần gọi trước hay chưa.
 */
export function createStoreContext(db: Database, clock: () => Date, busyTimeoutMs = DEFAULT_BUSY_TIMEOUT_MS) {
  let wrote = false
  const totalChanges = () => (db.query("SELECT total_changes() AS n").get() as { n: number }).n
  const ctx: StoreContext = {
    db,
    now: () => clock().toISOString(),
    write<T>(fn: () => T): T {
      try {
        const before = totalChanges()
        const result = db.transaction(fn).immediate()
        // Chỉ lần ghi làm thay đổi dòng mới là thay đổi: đặt một state mà nó đã có thì không phải.
        if (totalChanges() !== before) wrote = true
        return result
      } catch (error) {
        throw storeError(error)
      }
    },
    read<T>(fn: () => T): T {
      try {
        // Mỗi lần đọc một snapshot: lần đọc gồm nhiều SELECT không bao giờ thấy một nửa lần xoá của cửa sổ khác.
        return db.transaction(fn).deferred()
      } catch (error) {
        throw storeError(error)
      }
    },
    flushDeleted() {
      // Lần xoá đã commit, nên không gì ở đây được phép làm nó thất bại. Không chờ (busy_timeout 0): một cửa sổ
      // khác đang đọc store làm checkpoint chỉ được một phần hoặc busy, và khi đó các checkpoint của chính SQLite
      // sẽ hoàn tất việc sau. Xoá hiếm khi xảy ra và do người dùng khởi tạo, nên việc ghi đĩa thêm không đáng kể.
      try {
        db.run("PRAGMA busy_timeout = 0")
        db.query("PRAGMA wal_checkpoint(TRUNCATE)").get()
      } catch {
        // Checkpoint một phần hoặc busy: không có gì để báo, xem ở trên.
      } finally {
        db.run(`PRAGMA busy_timeout = ${busyTimeoutMs}`)
      }
    },
  }
  return {
    ctx,
    takeWrote() {
      const was = wrote
      wrote = false
      return was
    },
  }
}

/** Một busy timeout dùng được: số nguyên ms hữu hạn, không âm. SQLite đọc NaN là 0 ("không bao giờ chờ"). */
function busyTimeout(ms: number | undefined) {
  return ms !== undefined && Number.isFinite(ms) && ms >= 0 ? Math.floor(ms) : DEFAULT_BUSY_TIMEOUT_MS
}

export function openMemoryStore(file: string, opts: MemoryStoreOptions = {}): MemoryStore {
  const migrations = opts.migrations ?? MIGRATIONS
  const clock = opts.now ?? (() => new Date())
  const busyMs = busyTimeout(opts.busyTimeoutMs)

  // Lần mở thất bại không bao giờ xoá file, kể cả file nó vừa tạo: cửa sổ khác có thể đã mở nó
  // trong lúc đó. Schema được tạo trong một transaction, nên file còn sót lại là rỗng, và lần mở kế tiếp
  // sẽ dựng nó.
  let db: Database | undefined
  try {
    mkdirSync(path.dirname(file), { recursive: true })
    createPrivateFile(file)
    db = new Database(file, { create: true, readwrite: true, strict: true })
    db.run(`PRAGMA busy_timeout = ${busyMs}`)
    prepare(db, file, migrations)
  } catch (error) {
    // close(true) giải phóng file ngay; close mặc định chờ mọi statement được thu gom,
    // và tới lúc đó Windows vẫn khoá file.
    db?.close(true)
    throw openError(error, file)
  }
  const conn = db
  const { ctx, takeWrote } = createStoreContext(conn, clock, busyMs)

  let seen = pragma(conn, "data_version")
  let closed = false

  return Object.freeze({
    path: file,
    reader: Object.freeze({
      ...constraintReads(ctx),
      ...subjectReads(ctx),
      ...thesisReads(ctx),
      ...lessonReads(ctx),
      ...decisionReads(ctx),
    }),
    writer: Object.freeze({
      ...constraintWrites(ctx),
      ...subjectWrites(ctx),
      ...thesisWrites(ctx),
      ...lessonWrites(ctx),
      ...decisionWrites(ctx),
    }),
    gate: Object.freeze(memoryGate(ctx)),
    changed() {
      // data_version chỉ thay đổi với commit của các connection khác, nên các lần ghi của chính connection này được theo dõi riêng.
      const now = pragma(conn, "data_version")
      const wrote = takeWrote()
      const changed = wrote || now !== seen
      seen = now
      return changed
    },
    close() {
      if (closed) return
      closed = true
      conn.close(true)
    },
  })
}
