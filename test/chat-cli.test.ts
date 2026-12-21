import { afterEach, beforeEach, expect, test } from "bun:test"
import { mkdirSync, readFileSync } from "node:fs"
import { mkdtemp } from "node:fs/promises"
import { removeTempDir } from "./helpers/temp"
import os from "node:os"
import path from "node:path"
import { openMemoryStore } from "../src/core/memory/store/open"

// Kiểm tra provider không cần TUI (`bun src/core/chat.ts "…"`): một nguồn đọc thất bại phải dừng
// nó bằng một lỗi trước khi gửi bất cứ thứ gì. Không có provider nào được cấu hình trong home tạm, nên một request
// sẽ thất bại trước với "Chưa kết nối provider": việc chặn phải xảy ra trước đó.
const repo = path.join(import.meta.dir, "..")
let home = ""
beforeEach(async () => {
  home = await mkdtemp(path.join(os.tmpdir(), "ot-chat-cli-"))
})
afterEach(async () => {
  await removeTempDir(home)
})

async function chat(question: string) {
  const env: Record<string, string | undefined> = { ...process.env, OPENTRADING_HOME: home, NO_COLOR: "1" }
  // Không key nào từ môi trường của lập trình viên được biến việc này thành một request thật.
  for (const name of Object.keys(env)) if (/API_KEY$|_TOKEN$/.test(name)) delete env[name]
  const child = Bun.spawn([process.execPath, path.join(repo, "src", "core", "chat.ts"), question], {
    cwd: repo,
    env,
    stdout: "pipe",
    stderr: "pipe",
  })
  const [code, stdout, stderr] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()])
  return { code, stdout, stderr }
}

test("INVESTOR.md cannot be read: the reason, a non-zero exit, and no provider reached", async () => {
  mkdirSync(path.join(home, "INVESTOR.md"))
  const run = await chat("HPG thế nào?")
  expect(run.code).not.toBe(0)
  expect(run.stderr).toContain(
    "Chưa gửi câu hỏi: không đọc được hồ sơ nhà đầu tư (INVESTOR.md): đường dẫn là thư mục, không phải file.",
  )
  expect(run.stderr).not.toContain("provider")
}, 60_000)

test("memory.db from a newer build: the reason with its way out, a non-zero exit, the file untouched", async () => {
  const file = path.join(home, "memory.db")
  const store = openMemoryStore(file)
  store.writer.addConstraint({ kind: "constraint", text: "Không dùng margin" })
  store.close()
  const { Database } = await import("bun:sqlite")
  const raw = new Database(file)
  raw.run("PRAGMA user_version = 99")
  raw.close(true)
  const before = readFileSync(file)
  const run = await chat("HPG thế nào?")
  expect(run.code).not.toBe(0)
  expect(run.stderr).toContain(`không đọc được ràng buộc trong kho memory (${file}): kho do phiên bản OpenTrading mới hơn tạo.`)
  expect(run.stderr).toContain("OpenTrading không tự xoá hay sửa file này.")
  expect(run.stderr).not.toContain("provider")
  expect(Buffer.compare(readFileSync(file), before)).toBe(0)
}, 60_000)
