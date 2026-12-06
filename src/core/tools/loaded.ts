import type { ModelMessage } from "ai"
import { compactCarry, isCompactMarker } from "../compact-marker"
import { toolErrorText } from "./errors"
import { loadedPrefixOf } from "./search"

/** A call that makes other deferred tools callable: a spawned subagent can be messaged or stopped. */
const IMPLIES: Record<string, string[]> = { spawn_subagent: ["send_message", "stop_agent"] }

/** Tools whose results may announce loaded tools on their first line. */
const LOADERS = new Set(["tool_search", "load_skill"])

function firstText(output: unknown): string | undefined {
  if (!output || typeof output !== "object") return undefined
  const o = output as { type?: string; value?: unknown }
  if (o.type === "text" && typeof o.value === "string") return o.value
  if (o.type === "content" && Array.isArray(o.value)) {
    const part = o.value.find((p: { type?: string }) => p?.type === "text") as { text?: string } | undefined
    return part?.text
  }
  return undefined
}

function errorText(output: unknown): string | undefined {
  const o = output as { type?: string; value?: unknown } | undefined
  return o?.type === "error-text" && typeof o.value === "string" ? toolErrorText(o.value) : undefined
}

/**
 * Deferred tools the conversation has made callable, in order of first appearance: tools
 * named in a `Tools loaded:` line (`Đã nạp tool:` before 20/11/2026) of a tool_search / load_skill result, plus every tool the
 * model called. Derived from history alone, so resumed sessions recover it and the set only
 * grows — a tool that appears in history is always declared again.
 */
export function loadedTools(messages: readonly ModelMessage[]): string[] {
  return activationOrder(messages)
}

const textOf = (message: ModelMessage) => (typeof message.content === "string" ? message.content : JSON.stringify(message.content))

export interface ActivationOptions {
  /** Tools that become callable once any message names them (agent.ts ON_MENTION_TOOLS). */
  onMention?: readonly string[]
  /** Tools this turn makes callable up front (ultradesk's desk_run), counted from message `preloadAt`: the turn's user message. */
  preload?: readonly string[]
  preloadAt?: number
}

/**
 * Every tool the conversation has made callable, in the order it first became so: loads and calls
 * (loadedTools), a turn's preloaded tools at its user message, and on-mention tools at the first message
 * that names them. A function of the messages alone: a later step or turn only adds messages, so it only
 * appends — the order the tools are sent in (agent.ts sendOrder), and with it the provider's prompt cache,
 * never moves.
 */
export function activationOrder(messages: readonly ModelMessage[], opts: ActivationOptions = {}): string[] {
  const seen = new Set<string>()
  const preload = () => {
    for (const name of opts.preload ?? []) seen.add(name)
  }
  messages.forEach((message, index) => {
    if (index === opts.preloadAt) preload()
    // A compacted history starts with a marker listing what the summarized head had loaded.
    if (isCompactMarker(message)) for (const name of compactCarry(message).tools) seen.add(name)
    if (typeof message.content !== "string") readParts(message, seen)
    for (const name of opts.onMention ?? []) if (!seen.has(name) && textOf(message).includes(name)) seen.add(name)
  })
  if (opts.preloadAt !== undefined && opts.preloadAt >= messages.length) preload()
  return [...seen]
}

/** Tools a message's parts make callable: its tool calls, and the names a loader's result announces. */
function readParts(message: ModelMessage, seen: Set<string>) {
  for (const part of message.content as { type: string; toolName?: string; output?: unknown }[]) {
    if (part.type === "tool-call" && part.toolName) {
      seen.add(part.toolName)
      for (const name of IMPLIES[part.toolName] ?? []) seen.add(name)
    }
    // A loader's result, or the error for a deferred tool called before it was loaded
    // (agent.ts repairCall), which loads it — read through the SDK's prefixes, which
    // sessions saved before errors were cleaned still carry.
    const loads = part.type === "tool-result" && part.toolName && (LOADERS.has(part.toolName) || errorText(part.output) !== undefined)
    if (loads) {
      const text = firstText(part.output) ?? errorText(part.output)
      const line = text?.split("\n", 1)[0]
      const prefix = loadedPrefixOf(line)
      if (line && prefix) {
        for (const name of line.slice(prefix.length).split(",")) if (name.trim()) seen.add(name.trim())
      }
    }
  }
}
