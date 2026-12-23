import { expect, test } from "bun:test"
import { SOURCE_FAILED_PREFIX } from "../src/core/tools/outcome"
import type { Line } from "../src/tui/state"
import { layout, thinkingView, toolCallsView, type ThinkingView } from "../src/tui/transcript-view"

let n = 0
const tool = (over: Partial<Extract<Line, { kind: "tool" }>> = {}): Line => ({ kind: "tool", callId: `c${n++}`, name: "price", label: "price()", status: "ok", output: "1", durationMs: 100, ...over })
const thought = (text = "nghĩ", over = {}): Line => ({ kind: "reasoning", text, done: true, ms: 2000, ...over })
const answer = (text = "đáp"): Line => ({ kind: "assistant", text, done: true })

/** One word per line: "-" hidden, "row", or "tools/thoughts" of a group. */
const view = (lines: Line[], opts: { thinking?: ThinkingView; grouped?: boolean; waiting?: string } = {}) =>
  layout(lines, { thinking: opts.thinking ?? "collapsed", grouped: opts.grouped ?? true, waiting: (id) => id === opts.waiting })
    .map((s) => (!s.shown ? "-" : s.group ? `${s.group.tools}/${s.group.thoughts}` : "row"))
    .join(" ")

test("consecutive calls are one line; folded reasoning between them is counted, before and after it keeps its row", () => {
  expect(view([thought(), tool(), thought(), tool(), tool(), thought(), answer()])).toBe("row 3/1 - - - row row")
  expect(view([tool(), answer(), tool()])).toBe("1/0 row 1/0")
})

test("full: a row per call; reasoning always open splits groups, hidden reasoning does not count", () => {
  expect(view([tool(), thought(), tool()], { grouped: false })).toBe("row row row")
  expect(view([tool(), thought(), tool()], { thinking: "full" })).toBe("1/0 row 1/0")
  expect(view([tool(), thought(), tool()], { thinking: "hidden" })).toBe("2/0 - -")
})

test("what needs the user's eye is never folded", () => {
  const own: [string, Line][] = [
    ["error", tool({ status: "error", output: "hỏng" })],
    ["source failed", tool({ output: `${SOURCE_FAILED_PREFIX} x` })],
    ["ask_user", tool({ name: "ask_user" })],
    ["subagent", tool({ name: "spawn_subagent" })],
    ["desk run", tool({ name: "desk_run" })],
    ["waiting", tool({ callId: "wait", status: "running" })],
    ["warning", { kind: "warning", text: "x" }],
  ]
  for (const [what, line] of own) expect([what, view([tool(), line, tool()], { waiting: "wait" })]).toEqual([what, "1/0 row 1/0"])
})

test("a running call counts in its group; durations add up; prev is the row above on screen", () => {
  const slots = layout([answer(), tool(), answer("  "), tool({ status: "running", durationMs: undefined }), thought("", { ms: 10 }), answer()], {
    thinking: "collapsed",
    grouped: true,
    waiting: () => false,
  })
  expect(slots[1]).toEqual({ shown: true, prev: 0, group: { name: "price", tools: 2, running: 1, thoughts: 0, ms: 100, open: false } })
  expect(slots[5]).toMatchObject({ shown: true, prev: 1 })
})

test("reasoning without words shows once it took a second; unknown settings are the defaults", () => {
  expect(view([thought("[REDACTED]", { ms: 999 }), thought(" [REDACTED]\n", { ms: 1000 }), thought("", { done: false, ms: undefined })])).toBe("- row -")
  expect([thinkingView("x"), thinkingView("full"), toolCallsView(1), toolCallsView("grouped")]).toEqual(["collapsed", "full", "full", "grouped"])
})
