import { Database } from "bun:sqlite"
import { mkdtemp } from "node:fs/promises"
import { removeTempDir } from "./temp"
import { tmpdir } from "node:os"
import path from "node:path"
import { afterEach, beforeEach } from "bun:test"
import { openMemoryStore, type MemoryStore, type MemoryStoreOptions } from "../../src/core/memory/store/open"

export const FIXED_TIME = new Date("2026-11-01T08:00:00.000Z")

/** Một đồng hồ mà test chỉnh bằng tay, để valid_from / valid_to và created_at là chính xác. */
export function testClock(start = FIXED_TIME) {
  let t = start.getTime()
  return {
    now: () => new Date(t),
    advance(ms: number) {
      t += ms
    },
  }
}

/**
 * Một thư mục tạm cho mỗi test, và mọi store hoặc kết nối thô mở qua nó đều được đóng trong
 * afterEach TRƯỚC KHI thư mục bị xóa: trên Windows một kết nối SQLite đang mở sẽ khóa file.
 */
export function useTempStores() {
  let dir = ""
  const stores: MemoryStore[] = []
  const raws: Database[] = []
  beforeEach(async () => {
    dir = await mkdtemp(path.join(tmpdir(), "ot-mem-"))
  })
  afterEach(async () => {
    for (const s of stores.splice(0)) s.close()
    for (const d of raws.splice(0)) d.close(true)
    await removeTempDir(dir)
  })
  const file = (name = "memory.db") => path.join(dir, name)
  return {
    dir: () => dir,
    file,
    open(opts: MemoryStoreOptions = {}, name?: string) {
      const store = openMemoryStore(file(name), { now: testClock().now, ...opts })
      stores.push(store)
      return store
    },
    /** Một kết nối thường để sắp xếp hoặc kiểm tra file sau lưng store. */
    raw(name?: string) {
      const db = new Database(file(name), { strict: true })
      raws.push(db)
      return db
    },
  }
}
