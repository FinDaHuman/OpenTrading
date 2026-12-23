import type { Line } from "./state"

/** Config `ui.thinking`: how the model's reasoning shows in the chat. Only the screen: effort decides whether it thinks. */
export const THINKING_VIEWS = ["collapsed", "full", "hidden"] as const
export type ThinkingView = (typeof THINKING_VIEWS)[number]

/** The saved setting; anything unknown is the default. */
export const thinkingView = (value: unknown): ThinkingView => THINKING_VIEWS.find((v) => v === value) ?? "collapsed"

export type ReasoningLine = Extract<Line, { kind: "reasoning" }>

/** The words of a reasoning block. OpenRouter puts "[REDACTED]" where a provider encrypted them. */
export const thoughtText = (line: ReasoningLine) => line.text.replaceAll("[REDACTED]", "").trim()

/** A block without words (Claude leaves them out, OpenAI encrypts them) is worth a line only once it took this long. */
const WORDLESS_MS = 1000

/** Whether a line takes a row of its own. */
export function isShown(line: Line, thinking: ThinkingView): boolean {
  if (line.kind !== "reasoning") return true
  if (thinking === "hidden") return false
  return thoughtText(line) !== "" || (line.done && (line.ms ?? 0) >= WORDLESS_MS)
}

/** The nearest line above `index` that is on screen: what decides the blank line between rows. */
export function shownBefore(lines: readonly Line[], index: number, thinking: ThinkingView): Line | undefined {
  for (let i = index - 1; i >= 0; i--) if (isShown(lines[i]!, thinking)) return lines[i]
  return undefined
}
