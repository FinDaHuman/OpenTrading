// Process con cho memory-store-concurrency.test.ts và memory-notebook-*.test.ts.
//   revise <file> <go> [waitMs]  mở store, in "ready", chờ file <go> (tối đa waitMs,
//                       mặc định 15 s, sau đó in "timeout" và thoát), sửa constraint #1 từ
//                       version 1, in "ok" hoặc loại lỗi.
//   hold <file> <ms>    lấy write lock (BEGIN IMMEDIATE), in "held", giữ nó <ms>, commit.
//   lock <file> <ms>    tương tự, trên file bất kỳ, kể cả một file rỗng mới: BEGIN IMMEDIATE mà không ghi.
import { Database } from "bun:sqlite"
import { existsSync } from "node:fs"
import { MemoryStoreError } from "../../../src/core/memory/store/errors"
import { openMemoryStore } from "../../../src/core/memory/store/open"

const [mode, file, arg, waitArg] = process.argv.slice(2) as [string, string, string, string | undefined]

if (mode === "revise") {
  const store = openMemoryStore(file)
  console.log("ready")
  // Có giới hạn: một test thất bại trước khi ghi <go> không được để lại process này đang giữ store.
  const deadline = Date.now() + Number(waitArg ?? 15_000)
  while (!existsSync(arg) && Date.now() < deadline) await Bun.sleep(2)
  if (!existsSync(arg)) {
    console.log("timeout")
    store.close()
    process.exit(0)
  }
  try {
    store.writer.reviseConstraint(1, 1, { text: `Bản của tiến trình ${process.pid}` })
    console.log("ok")
  } catch (error) {
    console.log(error instanceof MemoryStoreError ? error.kind : `error ${String(error)}`)
  } finally {
    store.close()
  }
} else {
  const db = new Database(file, { strict: true })
  db.run("BEGIN IMMEDIATE")
  if (mode === "hold") db.run("UPDATE counters SET value = value WHERE name = 'constraint_set'")
  console.log("held")
  await Bun.sleep(Number(arg))
  db.run("COMMIT")
  db.close(true)
}
