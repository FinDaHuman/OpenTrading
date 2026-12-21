import { afterAll, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import { localWatchlistTools } from "../src/core/tools/watchlist/local"

/**
 * Vòng chạy với key thật 15/11 (MyToDoList 45i-1): `create` với `symbols` tạo ra một danh sách rỗng, rồi model nói
 * danh sách có FPT và HPG. Một danh sách tạo kèm symbols sẽ chứa chúng, trong cùng một lần ghi.
 */

const root = mkdtempSync(path.join(os.tmpdir(), "ot-watch-create-"))
afterAll(() => rmSync(root, { recursive: true, force: true }))

test("create with symbols holds them at once; invalid ones are named; create alone stays empty", async () => {
  const [tool] = localWatchlistTools(root)
  const run = (input: Record<string, unknown>) => tool!.execute(input as never, {} as never) as Promise<string>
  const made = await run({ action: "create", name: "cong nghe", symbols: ["fpt", "HPG", "hpg", "??"] })
  expect(made).toContain("FPT, HPG")
  expect(made).toContain("??")
  expect(await run({ action: "get", name: "cong nghe" })).toContain("(2 tickers")
  await run({ action: "create", name: "trong" })
  expect(await run({ action: "get", name: "trong" })).toContain("(empty)")
  // Một tên đã bị dùng vẫn là lỗi, và không có gì được thêm vào danh sách đang có.
  await expect(run({ action: "create", name: "cong nghe", symbols: ["VCB"] })).rejects.toThrow("already exists")
  expect(await run({ action: "get", name: "cong nghe" })).not.toContain("VCB")
})
