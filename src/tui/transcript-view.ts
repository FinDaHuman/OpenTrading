import { DESK_RUN } from "../core/desk/tool"
import { SOURCE_FAILED_PREFIX } from "../core/tools/outcome"
import { loadedPrefixOf } from "../core/tools/search"
import { SPAWN_SUBAGENT } from "../core/tools/subagent/spawn"
import type { Line } from "./state"

/** Config `ui.thinking`: how the model's reasoning shows in the chat. Only the screen: effort decides whether it thinks. */
export const THINKING_VIEWS = ["collapsed", "full", "hidden"] as const
export type ThinkingView = (typeof THINKING_VIEWS)[number]

/** The saved setting; anything unknown is the default. */
export const thinkingView = (value: unknown): ThinkingView => THINKING_VIEWS.find((v) => v === value) ?? "collapsed"

/** Config `ui.toolCalls`: a row per tool call, or one line per run of them. */
export type ToolCallsView = "full" | "grouped"
export const toolCallsView = (value: unknown): ToolCallsView => (value === "grouped" ? "grouped" : "full")

export type ReasoningLine = Extract<Line, { kind: "reasoning" }>

/** The words of a reasoning block. OpenRouter puts "[REDACTED]" where a provider encrypted them. */
export const thoughtText = (line: ReasoningLine) => line.text.replaceAll("[REDACTED]", "").trim()

/** A block without words (Claude leaves them out, OpenAI encrypts them) is worth a line only once it took this long. */
const WORDLESS_MS = 1000

/** Whether a line takes a row of its own. The regex stops at the first word: this runs on every streamed frame. */
export function isShown(line: Line, thinking: ThinkingView): boolean {
  if (line.kind === "assistant") return !line.done || /\S/.test(line.text)
  if (line.kind !== "reasoning") return true
  if (thinking === "hidden") return false
  return !/^(?:\s|\[REDACTED\])*$/.test(line.text) || (line.done && (line.ms ?? 0) >= WORDLESS_MS)
}

type ToolLine = Extract<Line, { kind: "tool" }>

/** Rows with something of their own to show: subagents, a desk run's card, what the user answered. */
const OWN_ROW = new Set([SPAWN_SUBAGENT, DESK_RUN, "ask_user"])

/** A call that may go into a group: running or fine. A failure, or one that waits for the user, keeps its row. */
function foldable(line: Line, waiting: (callId: string) => boolean): line is ToolLine {
  if (line.kind !== "tool" || OWN_ROW.has(line.name)) return false
  if (line.status === "running") return !waiting(line.callId)
  const out = line.output ?? ""
  // "Error" there only means the call loaded a deferred tool.
  if (line.status === "error") return Boolean(loadedPrefixOf(out))
  return !out.startsWith(SOURCE_FAILED_PREFIX)
}

/** Tool calls shown as one line, on the row of the first. */
export interface ToolGroup {
  /** Name of the first call: it stands for a group of one. */
  name: string
  tools: number
  running: number
  /** Folded reasoning between the calls, counted instead of splitting the group. */
  thoughts: number
  ms: number
  /** Opened by a click: its line stays as a header above the calls. */
  open: boolean
}

/** What a line of the transcript takes on screen; `prev` is the line shown above it (-1: none). */
export type Slot = { shown: false } | { shown: true; prev: number; group?: ToolGroup }

export function layout(lines: readonly Line[], opts: { thinking: ThinkingView; grouped: boolean; waiting: (callId: string) => boolean; opened?: (first: Line) => boolean }): Slot[] {
  const shown = lines.map((line) => isShown(line, opts.thinking))
  const groups = new Map<number, ToolGroup>()
  let group: ToolGroup | undefined
  /** Reasoning after the group's last call: part of it only if another call follows. */
  let between: number[] = []
  if (opts.grouped) {
    lines.forEach((line, i) => {
      if (!shown[i]) return
      if (foldable(line, opts.waiting)) {
        if (group) {
          if (!group.open) for (const at of between) shown[at] = false
          group.thoughts += between.length
          shown[i] = group.open
        } else groups.set(i, (group = { name: line.name, tools: 0, running: 0, thoughts: 0, ms: 0, open: opts.opened?.(line) ?? false }))
        between = []
        group.tools++
        if (line.status === "running") group.running++
        group.ms += line.durationMs ?? 0
      } else if (group && line.kind === "reasoning" && opts.thinking === "collapsed") between.push(i)
      else {
        group = undefined
        between = []
      }
    })
  }
  let prev = -1
  return lines.map((_, i) => {
    if (!shown[i]) return { shown: false }
    const slot: Slot = { shown: true, prev, group: groups.get(i) }
    prev = i
    return slot
  })
}
