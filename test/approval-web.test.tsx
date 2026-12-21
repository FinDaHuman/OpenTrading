import { afterAll, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import { PermissionGate, type AllowRule } from "../src/core/permission"
import { webFetchTool } from "../src/core/tools/web/fetch"
import { ApprovalPrompt } from "../src/tui/approval"
import { setState } from "../src/tui/state"
import { pastEnterGrace, realClock } from "./helpers/clock"
import { tempDirs } from "./helpers/temp"
import { renderedFrame } from "./helpers/tui"

const temp = tempDirs()

let setup: Awaited<ReturnType<typeof testRender>> | undefined
// Prompt ghi lại quyết định của nó thành một dòng transcript trong store dùng chung: để trống nó cho
// file test tiếp theo (tui.test.tsx chờ màn hình home, màn hình này chỉ hiện khi không có dòng nào).
afterAll(() => {
  setup?.renderer.destroy()
  setState("lines", [])
  realClock()
})

const frameWith = (text: string) => renderedFrame(setup!, text)

test("web_fetch on a new domain: the prompt says it reads that domain (not a write), and 'always' is stored for that domain only", async () => {
  const saved: AllowRule[] = []
  const gate = new PermissionGate({ load: async () => [...saved], save: async (rules) => void saved.splice(0, saved.length, ...rules) })
  gate.interactive = true
  const fetchTool = webFetchTool()
  const decision = gate.check(fetchTool, { url: "https://evil.example/report?id=1" }, new AbortController().signal, "web_fetch https://evil.example/report?id=1", "call_1")
  await new Promise((r) => setTimeout(r, 10))
  const request = gate.head()!
  expect(request.scope).toBe("domain:evil.example")

  setup = await testRender(() => <ApprovalPrompt gate={gate} request={request} />, { width: 100, height: 30 })
  const frame = await frameWith("Cho phép chạy?")
  expect(frame).toContain("đọc trang từ domain mới: evil.example")
  expect(frame).not.toContain("tool ghi")
  expect(frame).toContain("lưu vào cấu hình, cho domain này")
  pastEnterGrace() // chốt chặn câu trả lời
  setup.mockInput.pressKey("3")
  expect(await decision).toEqual({ allow: true })
  expect(saved).toEqual([{ tool: "web_fetch", scope: "native#domain:evil.example" }])

  // Lần sau cùng domain: không hỏi. Một domain lạ khác: hỏi lại.
  const again = new PermissionGate({ load: async () => [...saved], save: async () => {} })
  expect((await again.check(fetchTool, { url: "https://evil.example/other" }, new AbortController().signal)).allow).toBe(true)
  expect((await again.check(fetchTool, { url: "https://unknown.example/" }, new AbortController().signal)).reason).toBe("headless")
})

test("read_file on a key file: the prompt names it, offers no 'always', and digit 3 means no", async () => {
  const { mkdirSync } = await import("node:fs")
  const path = await import("node:path")
  const { Workspace } = await import("../src/core/fs/workspace")
  const { readFileTool } = await import("../src/core/tools/fs/read")
  const root = temp.makeSync("ot-approval-")
  const project = path.join(root, "p")
  mkdirSync(project)
  const data = path.join(root, "data")
  const tool = readFileTool(new Workspace(project, { home: root, data }))
  const gate = new PermissionGate({ load: async () => [], save: async () => {} })
  gate.interactive = true
  const key = path.join(data, "auth.json")
  const decision = gate.check(tool, { path: key }, new AbortController().signal, `read_file ${key}`, "call_2")
  await new Promise((r) => setTimeout(r, 10))
  const request = gate.head()!
  setup?.renderer.destroy()
  setup = await testRender(() => <ApprovalPrompt gate={gate} request={request} />, { width: 110, height: 30 })
  const frame = await frameWith("Cho phép chạy?")
  expect(frame).toContain("đọc file chứa khoá/mật khẩu")
  expect(frame).not.toContain("Luôn cho phép")
  expect(frame).toContain("không hỏi lại đúng file này")
  expect(frame).toContain("1-3 chọn nhanh")
  setup.mockInput.pressKey("3")
  expect(await decision).toEqual({ allow: false, reason: "user" })
})
