import type { ModelMessage } from "ai"
import { loadedPrefixOf } from "./search"

/**
 * Native tool deferral (Anthropic `defer_loading` + `tool_reference`), where the model takes it.
 *
 * Loading a deferred tool used to add it to the request's tool list. Claude caches tools first, so every load
 * re-wrote the whole prompt to the cache, and the thinking already in the conversation, bound to the tool
 * list above it, was dropped from then on (05–06/12, Claude Haiku 5.5 through OpenRouter: 3 of 3 prompts
 * shrank by the earlier turns' thinking right after a load; none without one).
 *
 * Here every deferred tool is declared from the first request with `defer_loading: true` (registry.ts,
 * ToolSetOptions.native) and stays so; tool_search loads one by returning a `tool_reference` to it, which the
 * API expands where it stands. The tool list never changes, and neither does anything before the result.
 *
 * History keeps the text result (`Tools loaded: a, b` + descriptions): resume, compaction, the transcript and
 * the non-native path read it. The references are rebuilt from that line on every request, the same bytes
 * each time, so the cached prefix holds.
 */

/** Models whose API takes `defer_loading` and `tool_reference` (Anthropic's tool search table). */
const SUPPORTED = /claude-(opus|sonnet)-4-[5-9]|claude-(opus|sonnet|haiku)-5|claude-(fable|mythos)/

/** A model id as Anthropic names it: `anthropic/claude-haiku-5.5` (OpenRouter) → `claude-haiku-5-5`. */
export const anthropicId = (model: string) => model.toLowerCase().replace(/^~?anthropic\//, "").replace(/\./g, "-")

export const supportsNativeDeferral = (model: string) => SUPPORTED.test(anthropicId(model))

/** Tools whose result announces loads on its first line (tools/loaded.ts LOADERS). */
const SEARCH = "tool_search"
const SKILL = "load_skill"

type Part = { type: string; toolName?: string; output?: { type?: string; value?: unknown } }

const firstLineOf = (value: string) => {
  const end = value.indexOf("\n")
  return end < 0 ? value : value.slice(0, end)
}

function loadedNames(line: string): string[] {
  const prefix = loadedPrefixOf(line)
  return prefix ? line.slice(prefix.length).split(",").map((n) => n.trim()).filter(Boolean) : []
}

/** What the model reads in place of a skill's `Tools loaded:` line: under native deferral load_skill loads nothing. */
export const skillToolsNote = (names: string[]) =>
  `Deferred tools this skill uses: ${names.join(", ")}. Load them with tool_search "select:${names.join(",")}" before calling them.`

/**
 * The request's messages with tool_search results as `tool_reference` blocks, and load_skill's loaded line as a
 * note to load them: a tool_result holding references must hold nothing else (the API answers 400 "Tool
 * definitions/code execution functions cannot be mixed with other content", 06/12). `deferred`: the tools
 * declared with `defer_loading`; names outside it are not referenced (the model already has them). Copies only
 * where something changes; a result already converted (content output) is left alone.
 */
export function nativeToolResults(messages: readonly ModelMessage[], deferred: ReadonlySet<string>): ModelMessage[] {
  return messages.map((message) => {
    if (message.role !== "tool") return message
    let changed = false
    const content = message.content.map((part) => {
      const p = part as Part
      if (p.type !== "tool-result" || (p.toolName !== SEARCH && p.toolName !== SKILL) || p.output?.type !== "text" || typeof p.output.value !== "string") return part
      const text = p.output.value
      const names = loadedNames(firstLineOf(text)).filter((n) => deferred.has(n))
      if (p.toolName === SEARCH) {
        if (names.length === 0) return part
        changed = true
        return {
          ...part,
          output: { type: "content", value: names.map((name) => ({ type: "custom", providerOptions: { anthropic: { type: "tool-reference", toolName: name } } })) },
        } as typeof part
      }
      if (!loadedPrefixOf(firstLineOf(text))) return part
      changed = true
      const rest = text.indexOf("\n") < 0 ? "" : text.slice(text.indexOf("\n") + 1)
      const value = names.length > 0 ? `${skillToolsNote(names)}\n${rest}` : rest
      return { ...part, output: { type: "text", value } } as typeof part
    })
    return changed ? ({ ...message, content } as ModelMessage) : message
  })
}
