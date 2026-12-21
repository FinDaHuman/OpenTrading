import { afterEach, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { ModelMessage } from "ai"
import { compactPair } from "../src/core/compact-marker"
import { PRUNED_TEXT } from "../src/core/compact"
import { groupTools, historyBreakdown, mcpDetail, toolText, wireSections } from "../src/core/context-report"
import { assemble } from "../src/core/prompt/assemble"
import { loadCalendar } from "../src/core/prompt/market-clock"
import { ContextView, wrapText, type ContextPreview } from "../src/tui/dialogs/context"
import { NO_COMPACTION, setState } from "../src/tui/state"
import { allocate, gauge, mini, stacked } from "../src/tui/ui/bar"
import { captureIdle, renderedFrame } from "./helpers/tui"

const calendar = loadCalendar()

const history: ModelMessage[] = [
  ...compactPair("Tóm tắt: FPT tăng.", { tools: [], skills: [], todos: [] }),
  { role: "user", content: "Giá FPT?" },
  { role: "assistant", content: [{ type: "tool-call", toolCallId: "a", toolName: "mcp__ot__quote", input: { s: "FPT" } }] },
  { role: "tool", content: [{ type: "tool-result", toolCallId: "a", toolName: "mcp__ot__quote", output: { type: "text", value: "FPT 120.000 ".repeat(400) } }] },
  { role: "assistant", content: [{ type: "tool-call", toolCallId: "b", toolName: "web_search", input: {} }] },
  { role: "tool", content: [{ type: "tool-result", toolCallId: "b", toolName: "web_search", output: { type: "text", value: PRUNED_TEXT } }] },
  { role: "assistant", content: "FPT đang giá 120.000." },
]

function preview(opts: { anthropic?: boolean; cut?: boolean } = {}): ContextPreview {
  const instructions = [{ server: "opentrading-mcp", text: opts.cut ? "x".repeat(2048) + "… [cut]" : "Dùng symbol_lookup khi chưa chắc mã." }]
  const a = assemble({
    tier: "A",
    tools: ["current_time", "load_skill", "tool_search"],
    skills: [{ name: "devil", description: "phản biện", activation: "auto", body: "B", dir: "/x", source: "bundled" }],
    sticky: [],
    input: "",
    now: new Date("2026-09-28T10:00:00+07:00"),
    calendar,
    investorProfile: "Tôi đầu tư dài hạn.",
    memoryIndex: "- FPT: theo dõi",
    deferredTools: [{ server: "opentrading-mcp", tools: Array.from({ length: 174 }, (_, i) => `tool_${i}`) }],
    mcpInstructions: instructions,
  })
  const toolGroups = groupTools([
    { name: "current_time", ...toolText("current_time", "Giờ hiện tại", { type: "object" }) },
    { name: "mcp__ot__quote", source: "mcp:opentrading-mcp", ...toolText("mcp__ot__quote", "Giá ".repeat(200), { type: "object", properties: { s: { type: "string" } } }) },
  ])
  const report = [...a.report, { id: "tool_schemas", layer: 7, channel: "system" as const, tokens: 0, truncated: false, dropped: false, note: "2 tool · hoãn 174" }]
  return {
    report,
    sections: wireSections({ report, blocks: a.blocks, toolsFirst: !!opts.anthropic, toolGroups, toolNote: "2 tool · hoãn 174", history, pending: ["memory_lien_quan", "goi_y_skill"] }),
    toolsFirst: !!opts.anthropic,
    history: historyBreakdown(history),
    mcp: mcpDetail(instructions),
    deferredByServer: [{ server: "opentrading-mcp", tools: Array.from({ length: 174 }, (_, i) => `tool_${i}`) }],
    hidden: [],
    tier: "A",
    deferred: [],
    loaded: ["mcp__ot__quote"],
    model: "OpenRouter · nvidia/nemotron-3.5-lightning:free",
    unreadable: [],
  }
}

let setup: Awaited<ReturnType<typeof testRender>> | undefined
afterEach(() => {
  setup?.renderer.destroy()
  setup = undefined
  setState({ dialog: undefined, provider: undefined, model: undefined, catalog: {}, ...NO_COMPACTION })
})

async function open(p: ContextPreview, size = { width: 160, height: 44 }) {
  setState({
    catalog: { openrouter: { id: "openrouter", name: "OpenRouter", env: [], npm: "@openrouter/ai-sdk-provider", models: { m: { id: "m", name: "M", limit: { context: 1_000_000, output: 20_000 } } } } } as never,
    provider: "openrouter",
    model: "m",
    contextTokens: 41_036,
    contextEstimated: false,
    lastRequest: { at: 1, input: 41_036, cacheRead: 38_912, cacheWrite: 1_200, noCache: 924 },
    lastTurnCache: { requests: 3, input: 120_300, uncached: 6_410 },
    dialog: "context",
  })
  setup = await testRender(() => <ContextView preview={p} />, size)
  return renderedFrame(setup, "Tổng quan")
}
const show = (f: string) => {
  if (process.env.SHOW_FRAME) console.log(f)
  return f
}
const key = async (name: "right" | "left" | "up" | "down" | "return" | "escape" | "pagedown", times = 1) => {
  for (let i = 0; i < times; i++) {
    if (name === "right") setup!.mockInput.pressArrow("right")
    else if (name === "left") setup!.mockInput.pressArrow("left")
    else if (name === "up") setup!.mockInput.pressArrow("up")
    else if (name === "down") setup!.mockInput.pressArrow("down")
    else if (name === "return") setup!.mockInput.pressEnter()
    else if (name === "escape") setup!.mockInput.pressEscape()
    else setup!.mockInput.pressKey("PAGEDOWN" as never)
    await setup!.renderOnce()
  }
}

test("Tổng quan: the window gauge, what the next request is made of, the provider's cache split", async () => {
  const f = show(await open(preview()))
  expect(f).toContain("Cửa sổ 1.000.000 token")
  expect(f).toContain("đang dùng 41.036 (4%) · provider đếm")
  expect(f).toContain("tự nén ở")
  expect(f).toContain("Lượt tới gồm")
  expect(f).toContain("■ System prompt")
  expect(f).toContain("■ Lịch sử")
  expect(f).toContain("đọc từ cache 38.912 · 95%")
  expect(f).toContain("uncached 924")
  expect(f).toContain("Cả lượt trước: 3 request · 120.300 token vào · uncached 6.410 (5%)")
})

test("Thứ tự gửi: sections in send order, every name whole, MCP servers and deferred tools under their block", async () => {
  await open(preview({ cut: true }))
  await key("right")
  const f = show(await renderedFrame(setup!, "① SYSTEM PROMPT"))
  const order = ["① SYSTEM PROMPT", "Danh tính & bất biến", "Hướng dẫn từ MCP server", "② ĐỊNH NGHĨA TOOL", "Tool có sẵn", "MCP · opentrading-mcp", "③ TIN NHẮN", "Memory (chỉ mục)", "Lịch sử hội thoại", "Đồng hồ phiên", "Memory liên quan", "Gợi ý skill", "Tin nhắn bạn gõ"]
  let at = -1
  for (const text of order) {
    const next = f.indexOf(text, at + 1)
    expect({ text, after: next > at }).toEqual({ text, after: true })
    at = next
  }
  expect(f).not.toContain("serv…")
  expect(f).toContain("· opentrading-mcp: 2.048 ký tự · bị cắt ở 2.048 ký tự lúc kết nối")
  expect(f).toContain("· opentrading-mcp: 174 tool chỉ gửi tên")
  expect(f).toContain("1 lượt + tóm tắt")
  expect(f).toContain("tính lúc gửi")
})

test("Thứ tự gửi with Anthropic: the tool definitions come first", async () => {
  await open(preview({ anthropic: true }))
  await key("right")
  const f = show(await renderedFrame(setup!, "① ĐỊNH NGHĨA TOOL"))
  expect(f.indexOf("① ĐỊNH NGHĨA TOOL")).toBeLessThan(f.indexOf("② SYSTEM PROMPT"))
  expect(f).toContain("Anthropic: đứng trước system trong cache")
})

test("enter opens the exact text of a block; esc goes back to the list", async () => {
  await open(preview())
  await key("right")
  await renderedFrame(setup!, "① SYSTEM PROMPT")
  // Đi xuống tới hàng hướng dẫn MCP.
  const rows = preview().sections[0]!.rows.map((r) => r.id)
  await key("down", rows.indexOf("huong_dan_mcp"))
  await key("return")
  const f = show(await renderedFrame(setup!, "đúng văn bản sẽ gửi"))
  expect(f).toContain("Hướng dẫn từ MCP server")
  expect(f).toContain("Dùng symbol_lookup khi chưa chắc mã.")
  await key("escape")
  await renderedFrame(setup!, "① SYSTEM PROMPT")
})

test("a short terminal: the list scrolls with the cursor instead of being cut off silently", async () => {
  await open(preview(), { width: 80, height: 24 })
  await key("right")
  const first = show(await renderedFrame(setup!, "① SYSTEM PROMPT"))
  expect(first).toContain("↓")
  const count = preview().sections.reduce((n, s) => n + s.rows.length, 0)
  await key("down", count - 1)
  const last = show(await captureIdle(setup!))
  expect(last).toContain("❯")
  expect(last).toContain("Tin nhắn bạn gõ")
  expect(last).toContain("↑")
})

test("Lịch sử: turns, the summary, tool results per tool, pruned results", async () => {
  await open(preview())
  await key("right", 2)
  const f = show(await renderedFrame(setup!, "Kết quả tool (2)"))
  expect(f).toContain("1 lượt + bản tóm tắt · 8 tin nhắn")
  expect(f).toContain("Bản tóm tắt nén")
  expect(f).toContain("· mcp__ot__quote (1)")
  expect(f).toContain("1 kết quả cũ đã cắt bớt")
  expect(f).toContain("Provider đếm cả request trước: 41.036 token.")
})

test("bars: every non-zero part shows; widths add up; a gauge marks the threshold", () => {
  expect(allocate([13_000, 0, 900_000], 50)).toEqual([1, 0, 49])
  expect(allocate([1, 1, 1], 10).reduce((a, b) => a + b, 0)).toBe(10)
  expect(stacked([{ value: 1, fg: "a" }, { value: 3, fg: "b" }], 8).map((s) => s.text.length)).toEqual([2, 6])
  const g = gauge({ total: 100, used: 4, marker: 90, reserve: 2, colors: { used: "u", free: "f", marker: "m", reserve: "r" } }, 50)
  expect(g.map((s) => s.text).join("")).toHaveLength(50)
  expect(g[0]).toEqual({ text: "██", fg: "u" })
  expect(g.find((s) => s.fg === "m")?.text).toBe("│")
  expect(g.at(-1)?.fg).toBe("r")
  expect(mini(50, 100, 4)).toBe("██")
  expect(mini(1, 1000, 4)).toBe("▏")
  expect(wrapText("abcdef\nxy", 4)).toEqual(["abcd", "ef", "xy"])
})

test("a short terminal: Tổng quan and Lịch sử scroll; every row is reachable, none collapses", async () => {
  await open(preview(), { width: 80, height: 24 })
  const top = show(await captureIdle(setup!))
  expect(top).toContain("↓")
  expect(top).toContain("↑↓ cuộn")
  // Đi xuống tới cuối: phần chia cache và tổng của lượt, những thứ lúc đầu không vừa.
  await key("down", 30)
  const end = show(await captureIdle(setup!))
  expect(end).toContain("uncached")
  expect(end).toContain("Cả lượt trước")
  expect(end).toContain("↑")
  await key("right", 2)
  await renderedFrame(setup!, "Kết quả tool (2)")
  await key("down", 30)
  const history = show(await captureIdle(setup!))
  expect(history).toContain("· web_search (1)")
  expect(history).toContain("request trước: 41.036 token.")
})

test("enter on the history row opens the Lịch sử tab", async () => {
  await open(preview())
  await key("right")
  await renderedFrame(setup!, "① SYSTEM PROMPT")
  const ids = preview().sections.flatMap((s) => s.rows.map((r) => r.id))
  await key("down", ids.indexOf("history"))
  await key("return")
  await renderedFrame(setup!, "Kết quả tool (2)")
})

test("the highlighted tab follows ←/→ (one frame stays mounted, so the tab row must update in place)", async () => {
  const { RGBA } = await import("@opentui/core")
  const { color } = await import("../src/tui/theme")
  await open(preview())
  const highlighted = () =>
    setup!
      .captureSpans()
      .lines.flatMap((l) => l.spans)
      .filter((s) => s.bg.equals(RGBA.fromHex(color.tang)))
      .map((s) => s.text.trim())
      .join("")
  expect(highlighted()).toBe("Tổng quan")
  await key("right")
  await renderedFrame(setup!, "① SYSTEM PROMPT")
  expect(highlighted()).toBe("Thứ tự gửi")
  await key("right")
  await renderedFrame(setup!, "Kết quả tool (2)")
  expect(highlighted()).toBe("Lịch sử")
  await key("left", 2)
  await renderedFrame(setup!, "Lượt tới gồm")
  expect(highlighted()).toBe("Tổng quan")
})

test("Tổng quan says why the last request cached its whole prompt again: its tool list changed", async () => {
  await open(preview())
  setState({ lastRequest: { at: 1, input: 47_029, cacheRead: 0, cacheWrite: 47_000, noCache: 29, tools: ["a", "t007"], toolChange: { added: ["mcp__ot__stock_forensic"], removed: [], moved: false } } })
  const f = show(await renderedFrame(setup!, "đổi danh sách tool"))
  expect(f).toContain("thêm mcp__ot__stock_forensic")
})