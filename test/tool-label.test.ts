import { expect, test } from "bun:test"
import { label, LABEL_MAX } from "../src/core/agent"
import { compactArgs } from "../src/core/mcp/manager"
import { shortLabel } from "../src/core/tools/label"
import { ToolRegistry } from "../src/core/tools/registry"

// Nhãn giữ nguyên đối số của lời gọi không cắt: transcript cắt dòng thu gọn theo độ rộng của nó,
// ctrl+o hiện toàn bộ (trước 14/12/2026 bản thân nhãn kết thúc ở 57 ký tự).
test("a tool label keeps every argument", () => {
  const input = { symbol: "FPT", period: "quarter", statement: "all", periods: 8, lang: "vi", tail: "ĐUÔI-THAM-SỐ" }
  const text = label(new ToolRegistry(), "financial_statements", input)
  expect(text).toBe(`financial_statements(${JSON.stringify(input)})`)
  expect(text).not.toContain("…")
})

test("an MCP tool's label keeps every argument", () => {
  const input = { symbol: "FPT", period: "quarter", statement: "all", periods: 8, lang: "vi", tail: "ĐUÔI-THAM-SỐ" }
  expect(compactArgs(input)).toBe(JSON.stringify(input))
  expect(compactArgs({})).toBe("")
})

test("a huge argument is capped at LABEL_MAX", () => {
  const text = label(new ToolRegistry(), "demo", { blob: "x".repeat(LABEL_MAX * 2) })
  expect(text.length).toBe(LABEL_MAX)
  expect(text.endsWith("…")).toBe(true)
})

test("plain-text output gets the label on one short line", () => {
  expect(shortLabel("shell a\n  b")).toBe("shell a b")
  const cut = shortLabel("y".repeat(500))
  expect(cut.length).toBe(200)
  expect(cut.endsWith("…")).toBe(true)
})
