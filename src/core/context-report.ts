import type { LanguageModelUsage, ModelMessage } from "ai"
import { isCompactMarker } from "./compact-marker"
import { PRUNED_ERROR_TEXT, PRUNED_TEXT, splitTurns, tokensOf } from "./compact"
import { INSTRUCTIONS_CUT_MARK, MAX_INSTRUCTIONS } from "./mcp/manager"
import { REMINDER_ORDER, type AssembledBlock, type Channel, type LayerReport } from "./prompt/assemble"
import { estimateTokens } from "./prompt/budget"
import { REMINDER_TAG } from "./reminder-tag"

/**
 * What /context shows: the next request in the order it goes out, plus what the history is made of.
 * Display only — the request itself is built by assemble() and requestFor(), never from this.
 *
 * Wire order: the system prompt (its blocks in assemble order), the tool definitions (a request field of
 * their own; Anthropic puts them ahead of the system prompt in its cache prefix), then the messages: the
 * context block on the first user message (withContext), the history, and the new message with its
 * reminder block first (userMessage).
 */

export type SectionKind = "system" | "tools" | "messages"

export interface ContextRow {
  /** A layer id from assemble, a tool group (`tools:<source>`), or `history` / `input`. */
  id: string
  /** Estimated tokens (chars/4); undefined for what is only known once the message is typed. */
  tokens?: number
  channel?: Channel
  truncated?: boolean
  /** Left out: over its budget. */
  dropped?: boolean
  note?: string
  /** The text sent, for the block viewer. */
  text?: string
  /** Computed when the message is sent (recall, skill hints, what the user types). */
  pending?: boolean
  /** Tool groups: how many definitions this row holds. */
  count?: number
}

export interface ContextSection {
  kind: SectionKind
  tokens: number
  rows: ContextRow[]
}

/** One tool group's definitions: built-in tools, memory tools, or one MCP server's. */
export interface ToolGroup {
  /** "builtin", "memory", "mcp:<server>" or "mcp:resources". */
  source: string
  tools: { name: string; tokens: number; text: string }[]
}

export interface WireInput {
  report: LayerReport[]
  blocks: AssembledBlock[]
  /** Anthropic: the tool definitions come first in the cache prefix. */
  toolsFirst: boolean
  /** Visible tool definitions by group; empty when the model takes no tools. */
  toolGroups: ToolGroup[]
  /** The tool_schemas note (counts, hidden, share of the window). */
  toolNote?: string
  history: readonly ModelMessage[]
  /** Rows the next turn adds once the message is known. */
  pending: string[]
}

/** Report rows matched to their block text: both lists are appended in the same order, dropped rows have no block. */
function rowsOf(report: LayerReport[], blocks: AssembledBlock[], channel: Channel): ContextRow[] {
  const queue = blocks.filter((b) => b.channel === channel)
  const rows: ContextRow[] = []
  for (const r of report) {
    if (r.channel !== channel || r.id === "tool_schemas") continue
    const text = r.dropped ? undefined : queue.find((b) => b.id === r.id)
    if (text) queue.splice(queue.indexOf(text), 1)
    rows.push({ id: r.id, tokens: r.tokens, channel, truncated: r.truncated, dropped: r.dropped, note: r.note, text: text?.text })
  }
  return rows
}

/** Turns counted as the Lịch sử tab counts them (a compaction summary is not a turn). */
function historyNote(history: readonly ModelMessage[]) {
  const summary = history.length > 0 && isCompactMarker(history[0]!)
  return `${historyTurns(history)} lượt${summary ? " + tóm tắt" : ""} · ${history.length} tin nhắn`
}

function historyTurns(history: readonly ModelMessage[]) {
  const rest = history.length > 0 && isCompactMarker(history[0]!) ? history.slice(history[1]?.role === "assistant" ? 2 : 1) : history
  return splitTurns(rest).filter((t) => t[0]?.role === "user").length
}

const sum = (rows: ContextRow[]) => rows.reduce((n, r) => n + (r.dropped ? 0 : (r.tokens ?? 0)), 0)

export function wireSections(input: WireInput): ContextSection[] {
  const system = rowsOf(input.report, input.blocks, "system")
  const toolRows: ContextRow[] = input.toolGroups.map((g) => ({
    id: `tools:${g.source}`,
    tokens: g.tools.reduce((n, t) => n + t.tokens, 0),
    count: g.tools.length,
    text: g.tools.map((t) => t.text).join("\n\n"),
  }))
  if (toolRows.length > 0 && input.toolNote) toolRows[0]!.note = input.toolNote

  const context = rowsOf(input.report, input.blocks, "context")
  // Reminders known now and those computed at send time, in the order assemble() emits them.
  const rank = (id: string) => {
    const at = (REMINDER_ORDER as readonly string[]).indexOf(id)
    return at < 0 ? REMINDER_ORDER.length : at
  }
  const reminders = [...rowsOf(input.report, input.blocks, "reminder"), ...input.pending.map((id): ContextRow => ({ id, pending: true }))]
    .map((row, i) => ({ row, i }))
    .sort((a, b) => rank(a.row.id) - rank(b.row.id) || a.i - b.i)
    .map((x) => x.row)
  const messages: ContextRow[] = [
    // Empty history: the context rides the new message itself, still ahead of its reminders.
    ...context.map((r) => ({ ...r, note: r.note ?? (input.history.length > 0 ? "đầu tin nhắn đầu tiên" : "đầu tin nhắn mới") })),
    ...(input.history.length > 0 ? [{ id: "history", tokens: tokensOf(input.history), note: historyNote(input.history) }] : []),
    ...reminders,
    { id: "input", pending: true },
  ]

  const sections: ContextSection[] = [
    { kind: "system", tokens: sum(system), rows: system },
    ...(toolRows.length > 0 ? [{ kind: "tools" as const, tokens: sum(toolRows), rows: toolRows }] : []),
    { kind: "messages", tokens: sum(messages), rows: messages },
  ]
  if (input.toolsFirst && toolRows.length > 0) sections.unshift(sections.splice(1, 1)[0]!)
  return sections
}

/** Where a tool comes from, as a group key (the TUI names it). */
export function toolSource(source: string | undefined): string {
  if (!source) return "builtin"
  if (source === "mcp:resources" || source.startsWith("mcp:")) return source
  if (source.startsWith("memory:")) return "memory"
  return "builtin"
}

/** Groups in a stable order: built-in, memory, MCP servers (by name), MCP resources. */
export function groupTools(tools: { name: string; source?: string; tokens: number; text: string }[]): ToolGroup[] {
  const groups = new Map<string, ToolGroup["tools"]>()
  for (const t of tools) {
    const key = toolSource(t.source)
    groups.set(key, [...(groups.get(key) ?? []), { name: t.name, tokens: t.tokens, text: t.text }])
  }
  const rank = (s: string) => (s === "builtin" ? 0 : s === "memory" ? 1 : s === "mcp:resources" ? 3 : 2)
  return [...groups]
    .sort(([a], [b]) => rank(a) - rank(b) || a.localeCompare(b))
    .map(([source, list]) => ({ source, tools: list }))
}

/** One tool definition as text, with its rough cost (name + description + schema, chars/4: registry.estimateTokens). */
export function toolText(name: string, description: string, schema: unknown) {
  const json = JSON.stringify(schema)
  return { tokens: Math.ceil((name.length + description.length + json.length) / 4), text: `${name}\n${description}\n${json}` }
}

export interface HistoryBreakdown {
  turns: number
  messages: number
  /** Estimated tokens of the whole history (tokensOf). */
  total: number
  /** The compaction marker and its summary, when the history starts with one. */
  summary?: number
  /** What the user typed (and @-attached). */
  user: number
  /** Reminder blocks kept in history (each turn's `<nhac_nho>`). */
  reminders: number
  /** Assistant text and reasoning. */
  assistant: number
  toolCalls: { count: number; tokens: number }
  toolResults: { count: number; tokens: number; pruned: number }
  /** Tool results per tool, heaviest first. */
  byTool: { name: string; count: number; tokens: number }[]
  images: number
}

const partTokens = (part: unknown) => tokensOf([part as ModelMessage])
const isImagePart = (p: { type?: string; mediaType?: string }) => p.type === "image" || (p.type === "file" && !!p.mediaType?.startsWith("image/"))

function resultIsPruned(output: unknown) {
  const value = (output as { value?: unknown } | undefined)?.value
  return typeof value === "string" && (value.endsWith(PRUNED_TEXT) || value.endsWith(PRUNED_ERROR_TEXT) || value.startsWith(PRUNED_TEXT))
}

function countImages(value: unknown): number {
  if (!value || typeof value !== "object") return 0
  if (Array.isArray(value)) return value.reduce((n: number, v) => n + countImages(v), 0)
  const obj = value as Record<string, unknown>
  if (isImagePart(obj as { type?: string; mediaType?: string })) return 1
  return Object.values(obj).reduce((n: number, v) => n + countImages(v), 0)
}

export function historyBreakdown(history: readonly ModelMessage[]): HistoryBreakdown {
  const out: HistoryBreakdown = {
    turns: 0,
    messages: history.length,
    total: tokensOf(history),
    user: 0,
    reminders: 0,
    assistant: 0,
    toolCalls: { count: 0, tokens: 0 },
    toolResults: { count: 0, tokens: 0, pruned: 0 },
    byTool: [],
    images: 0,
  }
  let rest = history
  if (history.length > 0 && isCompactMarker(history[0]!)) {
    const pair = history[1]?.role === "assistant" ? 2 : 1
    out.summary = tokensOf(history.slice(0, pair))
    rest = history.slice(pair)
  }
  out.turns = historyTurns(history)
  const byTool = new Map<string, { count: number; tokens: number }>()
  for (const m of rest) {
    out.images += countImages(m.content)
    if (typeof m.content === "string") {
      const n = estimateTokens(m.content)
      if (m.role === "user") m.content.startsWith(`<${REMINDER_TAG}>`) ? (out.reminders += n) : (out.user += n)
      else if (m.role === "assistant") out.assistant += n
      continue
    }
    for (const part of m.content as { type: string; text?: string; toolName?: string; output?: unknown }[]) {
      const n = partTokens(part)
      if (m.role === "user") {
        if (part.type === "text" && part.text?.startsWith(`<${REMINDER_TAG}>`)) out.reminders += n
        else out.user += n
      } else if (m.role === "assistant") {
        if (part.type === "tool-call") {
          out.toolCalls.count++
          out.toolCalls.tokens += n
        } else out.assistant += n
      } else if (m.role === "tool" && part.type === "tool-result") {
        out.toolResults.count++
        out.toolResults.tokens += n
        if (resultIsPruned(part.output)) out.toolResults.pruned++
        const name = part.toolName ?? "?"
        const entry = byTool.get(name) ?? { count: 0, tokens: 0 }
        byTool.set(name, { count: entry.count + 1, tokens: entry.tokens + n })
      }
    }
  }
  out.byTool = [...byTool].map(([name, v]) => ({ name, ...v })).sort((a, b) => b.tokens - a.tokens || a.name.localeCompare(b.name))
  return out
}

export interface McpDetail {
  server: string
  chars: number
  tokens: number
  /** Cut at connect time (MAX_INSTRUCTIONS): the server sent more than the cap. */
  cut: boolean
}

export function mcpDetail(instructions: { server: string; text: string }[]): McpDetail[] {
  return instructions.map((i) => {
    const cut = i.text.endsWith(INSTRUCTIONS_CUT_MARK)
    // Count what the server sent up to the cap, not the cut mark.
    const chars = cut ? Math.min(MAX_INSTRUCTIONS, i.text.length - INSTRUCTIONS_CUT_MARK.length) : i.text.length
    return { server: i.server, chars, tokens: estimateTokens(i.text), cut }
  })
}

/** The cache split of one request's input, each part only when the provider reports it. */
export function cacheDetails(usage: LanguageModelUsage | undefined): { cachedInputTokens?: number; cacheWriteTokens?: number; noCacheTokens?: number } {
  const d = usage?.inputTokenDetails
  if (!d) return {}
  const out: { cachedInputTokens?: number; cacheWriteTokens?: number; noCacheTokens?: number } = {}
  if (d.cacheReadTokens !== undefined) out.cachedInputTokens = d.cacheReadTokens
  if (d.cacheWriteTokens !== undefined) out.cacheWriteTokens = d.cacheWriteTokens
  // The three parts split the whole prompt: total = noCache + cacheRead + cacheWrite, as the AI SDK's own
  // providers compute it (anthropic, openai, alibaba, perplexity). The OpenRouter SDK computes
  // noCache = prompt − cacheRead, which still holds the tokens written to the cache, so uncached is derived
  // from the total whenever a cache part is known; the provider's noCache only when nothing else is.
  const total = usage?.inputTokens
  if (total !== undefined && (d.cacheReadTokens !== undefined || d.cacheWriteTokens !== undefined)) {
    out.noCacheTokens = Math.max(0, total - (d.cacheReadTokens ?? 0) - (d.cacheWriteTokens ?? 0))
  } else if (d.noCacheTokens !== undefined) out.noCacheTokens = Math.max(0, d.noCacheTokens)
  return out
}
