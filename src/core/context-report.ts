import type { LanguageModelUsage, ModelMessage } from "ai"
import { isCompactMarker } from "./compact-marker"
import { PRUNED_ERROR_TEXT, PRUNED_TEXT, splitTurns, tokensOf } from "./compact"
import { INSTRUCTIONS_CUT_MARK, MAX_INSTRUCTIONS } from "./mcp/manager"
import { REMINDER_ORDER, type AssembledBlock, type Channel, type LayerReport } from "./prompt/assemble"
import { estimateTokens } from "./prompt/budget"
import { REMINDER_TAG } from "./reminder-tag"

/**
 * Những gì /context hiển thị: request kế tiếp theo đúng thứ tự nó được gửi đi, cùng thành phần của lịch sử.
 * Chỉ để hiển thị — bản thân request được dựng bởi assemble() và requestFor(), không bao giờ từ đây.
 *
 * Thứ tự trên đường truyền: system prompt (các khối theo thứ tự assemble), các định nghĩa tool (một trường riêng
 * của request; Anthropic đặt chúng trước system prompt trong prefix cache của nó), rồi tới các tin nhắn: khối
 * context trên tin nhắn người dùng đầu tiên (withContext), lịch sử, và tin nhắn mới với khối
 * nhắc nhở ở đầu (userMessage).
 */

export type SectionKind = "system" | "tools" | "messages"

export interface ContextRow {
  /** Một layer id từ assemble, một nhóm tool (`tools:<source>`), hoặc `history` / `input`. */
  id: string
  /** Số token ước tính (chars/4); undefined với phần chỉ biết được khi tin nhắn đã gõ. */
  tokens?: number
  channel?: Channel
  truncated?: boolean
  /** Bị bỏ ra: vượt ngân sách của nó. */
  dropped?: boolean
  note?: string
  /** Nội dung được gửi, cho trình xem khối. */
  text?: string
  /** Được tính khi tin nhắn được gửi (recall, gợi ý skill, những gì người dùng gõ). */
  pending?: boolean
  /** Nhóm tool: số định nghĩa mà dòng này chứa. */
  count?: number
}

export interface ContextSection {
  kind: SectionKind
  tokens: number
  rows: ContextRow[]
}

/** Các định nghĩa của một nhóm tool: tool có sẵn, tool bộ nhớ, hoặc của một MCP server. */
export interface ToolGroup {
  /** "builtin", "memory", "mcp:<server>" hoặc "mcp:resources". */
  source: string
  tools: { name: string; tokens: number; text: string }[]
}

export interface WireInput {
  report: LayerReport[]
  blocks: AssembledBlock[]
  /** Anthropic: các định nghĩa tool đứng đầu trong prefix cache. */
  toolsFirst: boolean
  /** Các định nghĩa tool hiển thị theo nhóm; rỗng khi model không nhận tool. */
  toolGroups: ToolGroup[]
  /** Ghi chú tool_schemas (số lượng, số bị ẩn, tỉ lệ trong cửa sổ context). */
  toolNote?: string
  history: readonly ModelMessage[]
  /** Các dòng mà lượt kế tiếp thêm vào khi đã biết tin nhắn. */
  pending: string[]
}

/** Các dòng báo cáo được ghép với nội dung khối của chúng: cả hai danh sách được nối thêm theo cùng thứ tự, dòng bị bỏ thì không có khối. */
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

/** Số lượt đếm theo cách tab Lịch sử đếm (bản tóm tắt nén không phải là một lượt). */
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
  // Các nhắc nhở biết được ngay và những cái tính lúc gửi, theo thứ tự assemble() phát ra chúng.
  const rank = (id: string) => {
    const at = (REMINDER_ORDER as readonly string[]).indexOf(id)
    return at < 0 ? REMINDER_ORDER.length : at
  }
  const reminders = [...rowsOf(input.report, input.blocks, "reminder"), ...input.pending.map((id): ContextRow => ({ id, pending: true }))]
    .map((row, i) => ({ row, i }))
    .sort((a, b) => rank(a.row.id) - rank(b.row.id) || a.i - b.i)
    .map((x) => x.row)
  const messages: ContextRow[] = [
    // Lịch sử rỗng: context đi kèm chính tin nhắn mới, vẫn đứng trước các nhắc nhở của nó.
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

/** Nguồn gốc của một tool, dưới dạng key nhóm (TUI đặt tên cho nó). */
export function toolSource(source: string | undefined): string {
  if (!source) return "builtin"
  if (source === "mcp:resources" || source.startsWith("mcp:")) return source
  if (source.startsWith("memory:")) return "memory"
  return "builtin"
}

/** Các nhóm theo thứ tự ổn định: có sẵn, bộ nhớ, MCP server (theo tên), MCP resource. */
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

/** Một định nghĩa tool dạng văn bản, kèm chi phí ước lượng (tên + mô tả + schema, chars/4: registry.estimateTokens). */
export function toolText(name: string, description: string, schema: unknown) {
  const json = JSON.stringify(schema)
  return { tokens: Math.ceil((name.length + description.length + json.length) / 4), text: `${name}\n${description}\n${json}` }
}

export interface HistoryBreakdown {
  turns: number
  messages: number
  /** Số token ước tính của toàn bộ lịch sử (tokensOf). */
  total: number
  /** Marker nén và bản tóm tắt của nó, khi lịch sử bắt đầu bằng một marker như vậy. */
  summary?: number
  /** Những gì người dùng gõ (và đính kèm bằng @). */
  user: number
  /** Các khối nhắc nhở được giữ trong lịch sử (`<nhac_nho>` của mỗi lượt). */
  reminders: number
  /** Văn bản và suy luận của assistant. */
  assistant: number
  toolCalls: { count: number; tokens: number }
  toolResults: { count: number; tokens: number; pruned: number }
  /** Tool result theo từng tool, nặng nhất trước. */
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
  /** Bị cắt lúc kết nối (MAX_INSTRUCTIONS): server đã gửi nhiều hơn mức trần. */
  cut: boolean
}

export function mcpDetail(instructions: { server: string; text: string }[]): McpDetail[] {
  return instructions.map((i) => {
    const cut = i.text.endsWith(INSTRUCTIONS_CUT_MARK)
    // Đếm những gì server gửi tới mức trần, không đếm dấu cắt.
    const chars = cut ? Math.min(MAX_INSTRUCTIONS, i.text.length - INSTRUCTIONS_CUT_MARK.length) : i.text.length
    return { server: i.server, chars, tokens: estimateTokens(i.text), cut }
  })
}

/** Phân tách cache của đầu vào một request, mỗi phần chỉ có khi provider báo về. */
export function cacheDetails(usage: LanguageModelUsage | undefined): { cachedInputTokens?: number; cacheWriteTokens?: number; noCacheTokens?: number } {
  const d = usage?.inputTokenDetails
  if (!d) return {}
  const out: { cachedInputTokens?: number; cacheWriteTokens?: number; noCacheTokens?: number } = {}
  if (d.cacheReadTokens !== undefined) out.cachedInputTokens = d.cacheReadTokens
  if (d.cacheWriteTokens !== undefined) out.cacheWriteTokens = d.cacheWriteTokens
  // Ba phần chia toàn bộ prompt: total = noCache + cacheRead + cacheWrite, như các provider của chính AI SDK
  // tính (anthropic, openai, alibaba, perplexity). OpenRouter SDK tính
  // noCache = prompt − cacheRead, vẫn còn chứa các token được ghi vào cache, nên phần không cache được suy ra
  // từ total mỗi khi biết một phần cache; chỉ dùng noCache của provider khi không biết gì khác.
  const total = usage?.inputTokens
  if (total !== undefined && (d.cacheReadTokens !== undefined || d.cacheWriteTokens !== undefined)) {
    out.noCacheTokens = Math.max(0, total - (d.cacheReadTokens ?? 0) - (d.cacheWriteTokens ?? 0))
  } else if (d.noCacheTokens !== undefined) out.noCacheTokens = Math.max(0, d.noCacheTokens)
  return out
}
