import { afterEach, beforeAll, expect, test } from "bun:test"
import path from "node:path"
import { until } from "./helpers/tui"
import { tuiApp, type TuiSetup } from "./helpers/tui-app"

// The model's reasoning in the chat (config ui.thinking): folded, opened, streamed, resumed.
const app = await tuiApp({ connected: true })
const { home, runtime, mock, state, setState, currentSession, show } = app
const { resumeSession } = await import("../src/tui/session")
const { transcriptOfCurrent } = await import("../src/tui/session")
const { transcriptFromMessages } = await import("../src/core/session/transcript")
type Reasoning = Extract<(typeof state.lines)[number], { kind: "reasoning" }>
let setup: TuiSetup
beforeAll(() => {
  setup = app.setup
})
afterEach(() => setState({ expandTools: false, thinking: "collapsed", toolCalls: "full" }))

const thoughts = (from: number) => state.lines.slice(from).filter((l): l is Reasoning => l.kind === "reasoning")
async function ask(text: string) {
  const from = state.lines.length
  await setup.mockInput.typeText(text)
  setup.mockInput.pressEnter()
  await until(() => state.lines.length > from, 15_000, "the message on screen")
  return from
}
const ended = () => until(() => !state.streaming, 15_000, "the turn's end")
const rowOf = (frame: string, text: string) => frame.split("\n").findLastIndex((r) => r.includes(text))

test("reasoning folds to one line; ctrl+o opens it while it streams; a click opens it alone; hidden hides it", async () => {
  let release = () => {}
  mock.thoughtGate = new Promise((r) => (release = r))
  const from = await ask("NGHĨ-CHẬM một")
  let frame = await setup.waitForFrame((f) => f.includes("✻ Đang suy luận…") && f.includes("ctrl+o xem"))
  expect(frame).not.toContain("SUY-LUẬN-MỘT")
  setup.mockInput.pressKey("o", { ctrl: true })
  frame = await setup.waitForFrame((f) => f.includes("SUY-LUẬN-MỘT"))
  expect(frame).not.toContain("SUY-LUẬN-HAI")
  release()
  await ended()
  frame = await setup.waitForFrame((f) => f.includes("SUY-LUẬN-HAI") && f.includes("Đáp án."))
  show(frame)
  // Rendered, not raw markdown.
  expect(frame).toContain("Xem thanh khoản trước.")
  setup.mockInput.pressKey("o", { ctrl: true })
  frame = await setup.waitForFrame((f) => f.includes("✻ Đã suy luận") && !f.includes("SUY-LUẬN-MỘT"))

  const y = rowOf(frame, "✻ Đã suy luận")
  const x = frame.split("\n")[y]!.indexOf("Đã suy luận")
  await setup.mockMouse.click(x + 1, y)
  await setup.waitForFrame((f) => f.includes("SUY-LUẬN-MỘT") && f.includes("SUY-LUẬN-HAI"))
  setState("thinking", "hidden")
  setState("expandTools", true)
  frame = await setup.waitForFrame((f) => !f.includes("suy luận") && !f.includes("SUY-LUẬN"))
  expect(frame).toContain("Đáp án.")
  setState("expandTools", false)
  setState("thinking", "full")
  await setup.waitForFrame((f) => f.includes("SUY-LUẬN-HAI"))

  const kinds = state.lines.slice(from).map((l) => l.kind)
  expect(kinds.slice(0, 3)).toEqual(["user", "reasoning", "assistant"])
  expect(thoughts(from)[0]).toMatchObject({ done: true })
})

test("stopped while reasoning: the block closes and keeps its words", async () => {
  mock.thoughtGate = new Promise(() => {})
  const from = await ask("NGHĨ-CHẬM hai")
  await until(() => thoughts(from)[0]?.text.includes("SUY-LUẬN-MỘT") === true, 15_000, "the first words")
  setup.mockInput.pressEscape()
  await ended()
  mock.thoughtGate = undefined
  expect(thoughts(from)).toHaveLength(1)
  expect(thoughts(from)[0]!.done).toBe(true)
})

test("a request that only reasoned is sent again: its reasoning leaves the screen as it leaves history", async () => {
  mock.thoughtOnly = 0
  const from = await ask("NGHĨ-RỒI-IM")
  await ended()
  expect(mock.thoughtOnly).toBe(2)
  expect(thoughts(from).map((l) => l.text)).toEqual(["NGHĨ-ĐƯỢC-GIỮ"])
})

test("an answer cut by its length goes on in the same line, though the model reasons again between", async () => {
  mock.thoughtCut = 0
  const from = await ask("NGHĨ-CẮT")
  await ended()
  expect(mock.thoughtCut).toBe(2)
  const answers = state.lines.slice(from).filter((l) => l.kind === "assistant")
  expect(answers.map((l) => (l as { text: string }).text)).toEqual(["Câu trả lời dài bị cắt giữa từ. HẾT-CÂU-TRẢ-LỜI"])
  expect(thoughts(from).map((l) => l.text)).toEqual(["nghĩ phần đầu", "nghĩ phần sau"])
})

test("a resumed session shows its reasoning, without a time; an export leaves it out", async () => {
  const id = currentSession().id
  const exported = await transcriptOfCurrent(runtime)
  expect(exported!.text).toContain("Đáp án.")
  expect(exported!.text).not.toContain("NGHĨ-ĐƯỢC-GIỮ")
  await resumeSession(runtime, id)
  expect(thoughts(0).map((l) => l.text)).toContain("NGHĨ-ĐƯỢC-GIỮ")
  const frame = await setup.waitForFrame((f) => f.includes("✻ Đã suy luận · ctrl+o xem"))
  show(frame)
})

test("stored reasoning: blocks side by side are one, blocks without words none", () => {
  expect(
    transcriptFromMessages([
      { role: "assistant", content: [{ type: "reasoning", text: "a" }, { type: "reasoning", text: "b" }, { type: "text", text: "đáp" }] },
      { role: "assistant", content: [{ type: "reasoning", text: "" }, { type: "text", text: "nữa" }] },
    ]),
  ).toEqual([{ kind: "reasoning", text: "a\n\nb" }, { kind: "assistant", text: "đáp" }, { kind: "assistant", text: "nữa" }])
})

test("a block without words shows only once it took a second", async () => {
  const before = state.lines.length
  try {
    setState("lines", (l) => [...l, { kind: "reasoning", text: "", done: true, ms: 400 }, { kind: "info", text: "MỐC-A" }])
    await setup.waitForFrame((f) => f.includes("MỐC-A"))
    setState("lines", (l) => [...l.slice(0, before), { kind: "reasoning", text: "[REDACTED]", done: true, ms: 4200 }, { kind: "info", text: "MỐC-B" }])
    const frame = await setup.waitForFrame((f) => f.includes("MỐC-B"))
    const rows = frame.split("\n")
    expect(rows[rowOf(frame, "MỐC-B") - 2]).toContain("✻ Đã suy luận 4s")
    expect(rows[rowOf(frame, "MỐC-B") - 2]).not.toContain("ctrl+o")
  } finally {
    setState("lines", (l) => l.slice(0, before))
  }
})

test("/config cycles how reasoning shows, applied live and saved", async () => {
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cài đặt"))
  await setup.mockInput.typeText("hien suy luan")
  await setup.waitForFrame((f) => f.includes("Hiện suy luận") && f.includes("Thu gọn"))
  for (const next of ["full", "hidden", "collapsed"] as const) {
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.thinking === next)
    expect((await Bun.file(path.join(home, "config.json")).json()).ui?.thinking).toBe(next)
  }
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("grouped tool calls: one line for the run, ctrl+o shows each call, a failure keeps its row", async () => {
  const before = state.lines.length
  const call = (callId: string, over = {}) => ({ kind: "tool" as const, callId, name: "mcp__x__gia", label: `gia(${callId})`, status: "ok" as const, output: "KẾT-QUẢ", durationMs: 1500, ...over })
  try {
    setState("toolCalls", "grouped")
    setState("lines", (l) => [...l, call("a"), { kind: "reasoning", text: "nghĩ", done: true, ms: 3000 }, call("b"), call("c", { status: "error", output: "HỎNG" }), call("d")])
    let frame = await setup.waitForFrame((f) => f.includes("● Đã gọi 2 tool · 1 lần suy luận · 3.0s · ctrl+o xem"))
    show(frame)
    expect(frame).toContain("● gia(c)")
    expect(frame).toContain("HỎNG")
    expect(frame).toContain("● Đã gọi gia · 1.5s")
    expect(frame).not.toContain("KẾT-QUẢ")
    setState("expandTools", true)
    frame = await setup.waitForFrame((f) => f.includes("gia(a)") && f.includes("gia(b)") && f.includes("KẾT-QUẢ"))
    expect(frame).not.toContain("Đã gọi")
  } finally {
    setState("lines", (l) => l.slice(0, before))
  }
})

test("/config groups tool calls and back, applied live and saved", async () => {
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cài đặt"))
  await setup.mockInput.typeText("hien tool calls")
  await setup.waitForFrame((f) => f.includes("Hiện tool calls") && f.includes("Từng tool một dòng"))
  for (const next of ["grouped", "full"] as const) {
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.toolCalls === next)
    expect((await Bun.file(path.join(home, "config.json")).json()).ui?.toolCalls).toBe(next)
  }
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})
