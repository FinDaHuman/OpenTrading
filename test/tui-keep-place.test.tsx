import { afterEach, beforeAll, expect, test } from "bun:test"
import type { Line } from "../src/tui/state"
import { tuiApp, type TuiSetup } from "./helpers/tui-app"

// ctrl+o and clicks open rows without moving what the user looks at.
const app = await tuiApp({ connected: true })
const { state, setState, show } = app
const { followEnd, keepPlace, scrollTranscript } = await import("../src/tui/scroll")
let setup: TuiSetup
beforeAll(async () => {
  setup = app.setup
  // The status bar under the chat stops changing.
  await setup.waitForFrame((f) => f.includes("MCP 1/1"))
})
afterEach(() => setState({ expandTools: false, thinking: "collapsed", toolCalls: "full", lines: [] }))

const long = (id: string, n = 40) => Array.from({ length: n }, (_, i) => `${id}-dòng-${i + 1}`).join("\n")
const tool = (id: string, output = long(id), over = {}): Line => ({ kind: "tool", callId: id, name: `mcp__x__${id}`, label: `gọi-${id}()`, status: "ok", output, durationMs: 100, ...over })
const info = (text: string): Line => ({ kind: "info", text })
const thought = (text: string): Line => ({ kind: "reasoning", text, done: true, ms: 3000 })
const ids = (prefix: string, n: number) => Array.from({ length: n }, (_, i) => `${prefix}${i + 1}`)

const rowOf = (frame: string, text: string) => frame.split("\n").findIndex((r) => r.includes(text))
/** Frames until two in a row are the same. */
async function settled() {
  let last = ""
  for (let i = 0; i < 40; i++) {
    await setup.renderOnce()
    await Bun.sleep(5)
    // Not captureCharFrame alone: it throws while a frame is being drawn.
    const frame = await setup.waitForFrame(() => true)
    if (frame === last && i > 3) return frame
    last = frame
  }
  throw new Error("the screen never came to rest")
}
async function put(lines: Line[]) {
  setState("lines", lines)
  await settled()
  scrollTranscript("bottom")
  return settled()
}
async function ctrlO() {
  setup.mockInput.pressKey("o", { ctrl: true })
  return settled()
}
async function click(text: string) {
  const frame = setup.captureCharFrame()
  const y = rowOf(frame, text)
  expect([text, y >= 0]).toEqual([text, true])
  await setup.mockMouse.click(frame.split("\n")[y]!.indexOf(text) + 1, y)
  return settled()
}
/** The first line with text on the screen's chat, and its row. */
const top = (frame: string) => {
  const y = frame.split("\n").findIndex((r) => /gọi-|dòng-|dòng \(/.test(r))
  return { y, text: frame.split("\n")[y]!.trim().replace(/^⎿\s*/, "") }
}

test("scrolled up: the line at the top of the screen keeps its row, there and back", async () => {
  await put(ids("t", 20).map((id) => tool(id)))
  scrollTranscript("page-up")
  scrollTranscript("page-up")
  const before = await settled()
  const mark = top(before)
  const open = await ctrlO()
  show(open)
  expect(state.expandTools).toBe(true)
  expect(open).not.toBe(before)
  if (!mark.text.startsWith("…")) expect(top(open).text).toContain(mark.text.split(" ")[0]!)
  expect(await ctrlO()).toBe(before)
})

test("at the bottom: the view holds instead of following the end; ctrl+end follows again", async () => {
  const before = await put(ids("t", 20).map((id) => tool(id)))
  const mark = top(before)
  const open = await ctrlO()
  expect(top(open).y).toBe(mark.y)
  expect(open).not.toContain("t20-dòng-40")
  expect(open).toContain("ctrl+end")
  // New text below does not move it.
  setState("lines", (l) => [...l, info("MỚI-1")])
  const held = await settled()
  expect(top(held)).toEqual(top(open))
  expect(held).not.toContain("MỚI-1")

  setup.mockInput.pressKey("END", { ctrl: true })
  expect(await settled()).toContain("MỚI-1")
  setState("lines", (l) => [...l, ...ids("sau", 30).map(info)])
  expect(await settled()).toContain("sau30")
})

test("a look at the end between the key and the next frame does not let go", async () => {
  const mark = top(await put(ids("t", 20).map((id) => tool(id))))
  keepPlace(() => setState("expandTools", true))
  followEnd()
  const open = await settled()
  expect(top(open).y).toBe(mark.y)
  expect(open).not.toContain("t20-dòng-40")
})

test("nothing to open: at the bottom the chat still follows the answer", async () => {
  await put(ids("tin", 40).map(info))
  await ctrlO()
  await ctrlO()
  setState("lines", (l) => [...l, info("MỚI-2")])
  expect(await settled()).toContain("MỚI-2")
})

test("held rows let go once the chat is back at its end", async () => {
  await put([...ids("tin", 12).map(info), thought(long("nghĩ")), info("sau")])
  const frame = setup.captureCharFrame()
  const y = rowOf(frame, "✻ Đã suy luận")
  const open = await click("✻ Đã suy luận")
  expect(rowOf(open, "✻ Đã suy luận")).toBe(y)
  expect(open).toContain("nghĩ-dòng-1")
  expect(open).not.toContain("sau")
  setState("thinking", "hidden")
  await settled()
  setState("lines", (l) => [...l, ...ids("tiếp", 30).map(info)])
  expect(await settled()).toContain("tiếp30")
})

test("sending a message goes back to the end", async () => {
  await put(ids("t", 20).map((id) => tool(id)))
  await ctrlO()
  await setup.mockInput.typeText("câu hỏi mới")
  setup.mockInput.pressEnter()
  await setup.waitFor(() => state.lines.some((l) => l.kind === "user") && !state.streaming, { timeout: 15_000 } as never)
  const frame = await settled()
  expect(frame).toContain("câu hỏi mới")
  expect(frame).not.toContain("ctrl+end")
})

test("opening is not new content", async () => {
  await put(ids("t", 20).map((id) => tool(id)))
  scrollTranscript("page-up")
  await settled()
  expect(await ctrlO()).not.toContain("có nội dung mới")
})

test("closed from the middle of a long result: the tool's own line comes to the top", async () => {
  await put([...ids("a", 8).map((id) => tool(id)), tool("dài", long("dài", 200)), ...ids("z", 15).map((id) => tool(id))])
  setState("expandTools", true)
  await settled()
  scrollTranscript("top")
  await settled()
  for (let i = 0; i < 100 && !/dài-dòng-1\d\d/.test(top(setup.captureCharFrame()).text); i++) {
    scrollTranscript("page-down")
    await settled()
  }
  const first = top(setup.captureCharFrame())
  expect(first.text).toMatch(/dài-dòng-1\d\d/)
  const closed = await ctrlO()
  show(closed)
  expect(top(closed).text).toContain("gọi-dài()")
  expect(top(closed).y).toBeLessThanOrEqual(first.y)
})

test("rows folded into a group: the group's line takes the place", async () => {
  await put([...ids("tin", 40).map(info), ...ids("g", 30).map((id) => tool(id, "ngắn")), ...ids("cuối", 40).map(info)])
  setState({ toolCalls: "grouped", expandTools: true })
  await settled()
  scrollTranscript("top")
  await settled()
  for (let i = 0; i < 100 && !/gọi-g1\d/.test(top(`${setup.captureCharFrame()}\ngọi-`).text); i++) {
    scrollTranscript("page-down")
    await settled()
  }
  const y = top(setup.captureCharFrame()).y
  const closed = await ctrlO()
  show(closed)
  expect(Math.abs(rowOf(closed, "Đã gọi 30 tool") - y)).toBeLessThanOrEqual(1)
})

test("a click opens one tool where it is, a second one closes it; the prompt keeps the keyboard", async () => {
  const before = await put(ids("t", 20).map((id) => tool(id)))
  const y = rowOf(before, "gọi-t18()")
  const open = await click("gọi-t18()")
  show(open)
  expect(rowOf(open, "gọi-t18()")).toBe(y)
  expect(open).toContain("t18-dòng-6")
  expect(open.split("\n").slice(0, y)).toEqual(before.split("\n").slice(0, y))
  await setup.mockInput.typeText("gõ")
  expect(await settled()).toContain("gõ")
  setup.mockInput.pressBackspace()
  setup.mockInput.pressBackspace()
  await settled()
  expect(await click("gọi-t18()")).toBe(before)
  // The result opens it too, and so does a click while other text is still selected.
  await setup.mockMouse.drag(6, rowOf(before, "t17-dòng-1"), 12, rowOf(before, "t17-dòng-1"))
  expect(await settled()).not.toContain("t17-dòng-6")
  expect(await click("t18-dòng-2")).toContain("t18-dòng-6")
})

test("a click on a group opens that group only, under its line; a click there folds it again", async () => {
  setState("toolCalls", "grouped")
  const before = await put([...ids("a", 3).map((id) => tool(id, "ra-a")), info("giữa"), tool("b1", "ra-b"), thought("NGHĨ"), tool("b2", "ra-b")])
  expect(before).toContain("Đã gọi 3 tool")
  const open = await click("Đã gọi 2 tool")
  show(open)
  expect(open).toContain("Đã gọi 3 tool")
  expect(open).not.toContain("gọi-a1()")
  expect(open).toContain("bấm để gộp lại")
  expect(rowOf(open, "gọi-b1()")).toBe(rowOf(open, "Đã gọi 2 tool") + 1)
  expect(rowOf(open, "gọi-b2()")).toBeGreaterThan(rowOf(open, "✻ Đã suy luận"))
  expect(await click("Đã gọi 2 tool")).toBe(before)
})

test("a click opens one block of subagents", async () => {
  const spawn = (id: string): Line => tool(id, "BÁO-CÁO", { name: "spawn_subagent", label: `spawn(${id})` })
  const before = await put([spawn("s1"), info("giữa"), spawn("s2")])
  const y = before.split("\n").findIndex((r) => r.includes("● "))
  await setup.mockMouse.click(before.split("\n")[y]!.indexOf("● ") + 3, y)
  const open = await settled()
  show(open)
  expect(open).not.toBe(before)
  await setup.mockMouse.click(before.split("\n")[y]!.indexOf("● ") + 3, y)
  expect(await settled()).toBe(before)
})
