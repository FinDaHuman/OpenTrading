import { FinancePolicyState, type FinancePolicyOptions } from "./finance-policy"
import path from "node:path"
import { resultExportDir } from "./tools/refs"
import {
  generateText,
  NoSuchToolError,
  InvalidToolInputError,
  ToolChoiceViolationError,
  hasToolCall,
  isStepCount,
  streamText,
  type LanguageModelUsage,
  type ModelMessage,
  type StreamTextResult,
  type SystemModelMessage,
  type ToolCallPart,
  type ToolResultPart,
  type ToolSet,
  wrapLanguageModel,
  type LanguageModelMiddleware,
} from "ai"
import { ChatSetupError, describeError, resolveTarget, type Target } from "./chat"
import { effortOptions, mergeProviderOptions, savedEffort, type Effort } from "./effort"
import type { AgentEvent } from "./events"
import { cacheDetails, groupTools, historyBreakdown, mcpDetail, toolText, wireSections } from "./context-report"
import type { Ablations } from "./ablation"
import { bindLenient, bindTurn, checkFits, type Bound, type Waiver } from "./memory/binding/bind"
import type { ConstraintReader } from "./memory/binding/constraints"
import type { RedactionCheck } from "./memory/redaction/check"
import { REMINDER_CAP_MARK, REMINDER_TAG } from "./reminder-tag"
import { redactHistory } from "./memory/redaction/redact"
import { labelsOnly } from "./memory/notebook/labels-only"
import { acceptCard } from "./memory/cards/check"
import { stripCardMessages } from "./memory/cards/messages"
import { stripCardBlocks } from "./memory/cards/block"
import type { CardOutcome } from "./memory/cards/types"
import { typedText } from "./memory/notebook/topics"
import { assemble, validatePromptDir, type Assembled } from "./prompt/assemble"
import { estimateTokens, tierOf, type Tier } from "./prompt/budget"
import type { ClockSnapshot } from "./prompt/market-clock"
import { isOpenRouter, isOpenRouterHost, languageModel, sdkOf, servedByOpenRouter } from "./providers"
import { compactCarry, isCompactMarker } from "./compact-marker"
import { nativeToolResults, supportsNativeDeferral } from "./tools/native-deferral"
import { carryReasoningSignatures } from "./reasoning-carry"
import type { Skill } from "./skills/schema"
import type { HookBus } from "./hooks"
import { MEMORY_INDEX_MAX_CHARS, MEMORY_RECALL_MAX_CHARS, MEMORY_RECALL_MAX_ITEMS, type MemoryProvider } from "./memory/types"
import { loadConfig, type Config } from "./config"
import { closeDanglingToolCalls } from "./session/store"
import { sanitize, serverPrefix } from "./mcp/naming"
import type { SchemaFlavor } from "./mcp/schema"
import { isContextOverflow, pruneAttachments, pruneToolResults, tokensOf } from "./compact"
import { isAttachmentText } from "./mentions"
import { abortableSleep, backoff, classifyFailure, retryMiddleware, sleptMs, type RetryNotice, type RetryOptions } from "./retry"
import { activationOrder, loadedTools } from "./tools/loaded"
import { RENAMED_TOOLS, renamedInput } from "./tools/renamed"
import { operandNote, pythonComputation, untracedOperands } from "./loop/operands"
import { mathOnlyCommand } from "./tools/shell/math"
import { detectShell } from "./tools/shell/run"
import { modeNote } from "./permission/mode"
import { NOTE as NOTICE_NOTE } from "./subagents/notification"
import { currentTodos, retiredNote, retireLeftTodos, todoMark, TODO_WRITE } from "./tools/todos"
import { FAILURE_STREAK_FINAL, FAILURE_STREAK_NUDGE, FAILURE_STREAK_STOP, failureNudge, gapsAnswer, turnFailures, type FailureThresholds } from "./loop/failures"
import { answerAfterTools } from "./loop/history-shape"
import { markupStreamFilter, stripMarkup, type MarkupFilter } from "./loop/markup"
import type { PromptProfile } from "./prompt/assemble"
import { activeBudget, MIN_REQUEST_BUDGET, RequestBudget, type TurnBudget } from "./request-budget"
import { answeredAndClosedTodos, figureSources, isEmptyAnswer, isUnfetched, GAPS_RESCUE_START, judgeStop, MAX_RECOVERIES, noDataFrom, ranDataTool, stripEchoes, ungroundedInTurn, unfetchedFigures, type RecoveryKind, type Verdict } from "./loop/stop-gate"
import { MAX_TOOLS_PER_REQUEST, modelOutput, stripImages, type BuiltToolSet, type ToolRegistry, type ToolSetOptions } from "./tools/registry"
import { describeTool, LOADED_PREFIX, resolveToolName } from "./tools/search"
import { cleanToolErrors, toolErrorText } from "./tools/errors"
import { TOOL_SEARCH } from "./tools/builtin/tool-search"
import { LOCAL_SOURCE, type ToolResult } from "./tools/types"
import type { ChartData } from "./tools/chart/data"

/** A shell command the math grammar takes, for the shell this machine runs (loop/operands.ts). */
const isArithmetic = (command: string) => mathOnlyCommand(command, detectShell()) || pythonComputation(command)

/** Unlimited: the turn ends when the model stops calling tools. A cap is opt-in via
 *  config `maxSteps` or the caller's `opts.maxSteps`; when capped, the last step forces a summary. */
export const DEFAULT_MAX_STEPS = Number.POSITIVE_INFINITY

const SUMMARY_PROMPT =
  "The tool-call budget for this question is used up. Call no more tools. Write the answer from the data you have, saying which parts are missing."

/**
 * No stream part at all for this long: the request is stalled, not slow. Codex and opencode
 * use 5 minutes too; parts here are counted after the SDK, so provider keep-alives that reset
 * their SSE-level timers do not count, and a model thinking without streaming its thoughts
 * sends nothing meanwhile.
 */
export const LLM_STALL_MS = 300_000

/** OPENTRADING_STALL_MS when it is a positive number (tests), else LLM_STALL_MS. */
function stallWindow(): number {
  const ms = Number(process.env.OPENTRADING_STALL_MS)
  return Number.isFinite(ms) && ms > 0 ? ms : LLM_STALL_MS
}

/** What a stalled request reports; the turn fails instead of hanging. */
const stallMessage = (ms: number) =>
  `Model không gửi dữ liệu trong ${Math.round(ms / 1000)}s (provider hoặc mạng treo); đã dừng lượt để báo lỗi thay vì treo. Gửi lại tin nhắn hoặc đổi model.`

/**
 * Sent after each round of tool results (never stored): weak models drift to one call per
 * step and lose the formatting rules once tool output piles up. It sits at the very end of
 * the request, so the cached prefix is unchanged.
 */
export const TOOL_NUDGE =
  "<nhac_nho>\nIf you still need data, call every independent tool at once. When answering: absolute dates, one unit per column, row counts matching the text, a source for every figure.\n</nhac_nho>"

/** Model steps since the last todo_write call in this request: past this, the list is likely behind. */
export const TODO_BEHIND_STEPS = 2

/**
 * The nudge, plus the open todo items when there are any. The status update rides on the next
 * round of tool calls, and the answering step closes the list itself (one step, no extra
 * request: loop/stop-gate.ts answeredAndClosedTodos). Seen with gemini-3.1-flash-lite (29/10):
 * a list split per ticker while the tickers were fetched in one parallel round could not be
 * kept true, so the model closed it all at the end.
 */
export function toolNudge(messages: readonly ModelMessage[]): string {
  const open = currentTodos(messages).filter((t) => t.status === "pending" || t.status === "in_progress")
  if (open.length === 0) return TOOL_NUDGE
  const items = open.map((t) => `${todoMark(t.status)} ${t.content}`).join("\n")
  const running = open.find((t) => t.status === "in_progress")
  const since = stepsSinceTodoWrite(messages)
  const behind =
    running && since >= TODO_BEHIND_STEPS ? `\nThe list has not been updated for ${since} steps: if the data for "${running.content}" is already above, mark it completed now.` : ""
  return TOOL_NUDGE.replace(
    "\n</nhac_nho>",
    `\nOpen tasks:\n${items}${behind}\nUpdate their status with todo_write in the SAME round as the next tools. When writing the final answer, call todo_write to close the list in that same step.\n</nhac_nho>`,
  )
}

/** What follows a round of tool results, less what an eval switched off. */
function stepNudge(messages: readonly ModelMessage[], off?: Ablations) {
  if (off?.has("tool-nudge")) return undefined
  return off?.has("todo-nudge") ? TOOL_NUDGE : toolNudge(messages)
}

/** Model steps after the last todo_write call in this turn (all of them when there is none). */
function stepsSinceTodoWrite(messages: readonly ModelMessage[]): number {
  let steps = 0
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i]!
    if (m.role === "user") break
    if (m.role !== "assistant") continue
    if (typeof m.content !== "string" && m.content.some((p) => p.type === "tool-call" && p.toolName === TODO_WRITE)) return steps
    steps++
  }
  return steps
}

/**
 * Routes whose request body was checked to keep a user message right after tool results in
 * the same user turn (test/tool-nudge.test.ts). Others (Mistral rejects user-after-tool,
 * OpenAI-compatible gateways vary) get no nudge. OpenRouter itself takes the Chat Completions
 * shape @ai-sdk/openai sends (user after tool); the upstream it routes to may still differ.
 * Gateways that reuse the OpenRouter SDK on their own host are not OpenRouter: no nudge.
 */
const NUDGE_NPM = new Set(["@ai-sdk/anthropic", "@ai-sdk/google", "@ai-sdk/groq", "@ai-sdk/openai"])

export function nudgeAfterTools(target: TargetLike | undefined): boolean {
  if (!target) return false
  const info = target.provider.models[target.model]
  const npm = info?.provider?.npm ?? target.provider.npm ?? ""
  const api = info?.provider?.api ?? target.provider.api
  // @ai-sdk/openai with its own base URL is some third party speaking Chat Completions.
  if (npm === "@openrouter/ai-sdk-provider") return isOpenRouter(api)
  return NUDGE_NPM.has(npm) && !(npm === "@ai-sdk/openai" && api)
}

export { REMINDER_TAG }

export interface RunOptions {
  /** Eval-only override and observer for failure thresholds. */
  failureThresholds?: FailureThresholds
  onFailurePolicy?: (event: { action: "nudge" | "stop"; streak: number; step: number }) => void
  providerRetry?: Pick<RetryOptions, "maxRetries">
  groundedFinancial?: boolean
  financePolicy?: FinancePolicyOptions
  toolAuditContext?: FinancePolicyOptions["auditContext"]
  financeState?: FinancePolicyState
  history: ModelMessage[]
  input: string
  /**
   * Suggestion cards are on (spec 007: the notebook is chosen and its switch is on). The main agent then gets
   * the card guide and a valid card block becomes a `card` event; never on tier C or for a sub-agent. Card
   * blocks are taken out of the answer on every turn either way.
   */
  cards?: boolean
  /** The session's cards and where each stands, passed to memory for its notes (MemoryContext.cards). */
  cardOutcomes?: readonly CardOutcome[]
  /** Images pasted into the prompt, sent after the text (only to models that take image input). */
  images?: { data: string; mediaType: string }[]
  /** Files the user @-mentioned, read for the model (mentions.ts), sent after the text. */
  attachments?: string[]
  /** Every loaded skill (catalog + always-on). */
  skills: Skill[]
  /** Skills the user switched on with /skill <name>. */
  sticky?: string[]
  registry: ToolRegistry
  /** Market-clock snapshot last sent in this conversation; undefined = send it. */
  prevClock?: ClockSnapshot
  now?: Date
  /** Trusted caller configuration; absolute directory with a complete bounded prompt set. */
  promptDir?: string
  /** Default live; snapshot suppresses the live-session reminder without fabricating prevClock. */
  clockPolicy?: "live" | "snapshot"
  signal?: AbortSignal
  /**
   * How long a request may stream nothing before it is cut (default LLM_STALL_MS). A subagent
   * with `subagents.idleMs` set passes it, so a longer idle limit is not undercut by the stall.
   */
  stallMs?: number
  /** Who reads the answer (prompt/assemble.ts PromptProfile); default the terminal. */
  profile?: PromptProfile
  maxSteps?: number
  /**
   * The caller's cap on model requests for this turn (request-budget.ts): never passed; the loop
   * answers while it still can. Counted over every request of the process meanwhile.
   */
  maxRequests?: number
  /**
   * Auto-compaction threshold (contextLimits). Between tool steps, a request that would reach
   * it goes out with old tool results pruned (no extra request, history untouched); the next
   * turn compacts for real. Undefined: never.
   */
  compactAt?: number
  sessionId?: string
  /**
   * The conversation id gateways get (OpenCode `x-opencode-session`): a subagent's own
   * (conversation.ts childConversation). Unset: the process's current conversation.
   */
  conversationId?: string
  hooks?: HookBus
  memory?: MemoryProvider
  /** `instructions` of connected MCP servers (McpManager.instructions). */
  serverInstructions?: () => { server: string; text: string }[]
  /** Provider and model to use instead of the configured ones (a subagent's model). */
  target?: Target
  /** "subagent": a child run — its own system prompt, no investor profile or memory. */
  role?: "main" | "subagent"
  /** A subagent type's own instructions (the body of its definition). */
  agentPrompt?: string
  /** Reasoning effort; undefined = the provider's default. Stepped down to what the model takes. */
  effort?: Effort
  /** Someone reads the reasoning (the chat): ask Claude for its summary, which it leaves out by default. */
  showThoughts?: boolean
  /**
   * A tool that ends the turn (a subagent's structured result): calling it stops the loop,
   * and the last allowed step must call it (with `finalPrompt`) instead of answering in prose.
   */
  finalTool?: string
  finalPrompt?: string
  /** Deferred tools callable this turn without tool_search (desk_run when the request opted in). */
  preload?: string[]
  /** The <ultradesk> reminder (desk/keyword.ts deskReminder). */
  desk?: string
  /**
   * The user's constraints (memory/binding), read at the start of every turn for both roles,
   * whatever `memory` is. Undefined: no constraint is sent and none can hold the turn.
   */
  constraints?: ConstraintReader
  /** The user's choice for this turn: run without the sources that failed to read. Only the UI sets it. */
  waive?: Waiver
  /**
   * Checks the history's memory blocks against memory.db at the start of a main-agent turn: blocks of
   * deleted items are masked (reported in a memory-redaction event), blocks it cannot vouch for are held
   * in what is sent. Undefined (sub-agents, evals): the history goes as it is.
   */
  redaction?: RedactionCheck
  /** What an eval switched off (ablation.ts). */
  disabled?: Ablations
}

/**
 * Longest label kept. Labels hold the call's arguments uncut so ctrl+o can show them all; the
 * collapsed row cuts to the terminal's width. The cap only keeps a heredoc or a huge argument
 * array from filling the screen.
 */
export const LABEL_MAX = 2000

const capLabel = (text: string) => (text.length > LABEL_MAX ? `${text.slice(0, LABEL_MAX - 1)}…` : text)

export function label(registry: ToolRegistry, name: string, input: unknown) {
  const def = registry.get(name)
  if (def?.summarize) {
    try {
      return capLabel(def.summarize(input))
    } catch {
      // fall through to the generic label
    }
  }
  const args = JSON.stringify(input ?? {})
  return capLabel(`${name}(${args === "{}" ? "" : args})`)
}

function stringify(value: unknown) {
  if (typeof value === "string") return value
  // A tool's own result: show its text; images are never dumped as base64 into the UI.
  if (value && typeof value === "object" && "output" in value && typeof (value as ToolResult).output === "string") {
    const r = value as ToolResult
    return r.images?.length ? `${r.output}\n[${r.images.length} images]` : r.output
  }
  try {
    return JSON.stringify(value, null, 2)
  } catch {
    return String(value)
  }
}

/**
 * A tool's result as the model sees it: what the tool set's toModelOutput produces for a
 * ToolResult (registry.ts), plain text for anything else. Used where the SDK's response
 * messages are not available (a turn cut mid-way keeps its finished tool results).
 */
function keptOutput(value: unknown, images: boolean): ToolResultPart["output"] {
  if (value && typeof value === "object" && "output" in value && typeof (value as ToolResult).output === "string") return modelOutput(value as ToolResult, images)
  return { type: "text", value: stringify(value) }
}

/** Structured chart payload a tool carried (TUI paints it coloured); absent for other tools. */
function chartOf(value: unknown): ChartData | undefined {
  if (!value || typeof value !== "object" || !("chart" in value)) return undefined
  return (value as { chart?: ChartData }).chart
}

/**
 * The nudge as the request's last user words: joined onto the user message it ends with (two
 * user messages in a row are rejected or mishandled by some providers), else a new message.
 */
export function withNudge(messages: ModelMessage[], text: string): ModelMessage[] {
  const last = messages.at(-1)
  if (last?.role !== "user") return [...messages, { role: "user", content: text }]
  const parts = typeof last.content === "string" ? [{ type: "text" as const, text: last.content }] : last.content
  return [...messages.slice(0, -1), { ...last, content: [...parts, { type: "text", text }] }]
}

/** The `done` field for a turn's messages, left out when nothing is missing. */
function ungrounded(history: readonly ModelMessage[], user: ModelMessage, messages: readonly ModelMessage[], context?: string) {
  const figures = ungroundedInTurn([...history, user], messages, context)
  return figures?.length ? { ungrounded: figures } : {}
}

function dataGaps(messages: readonly ModelMessage[]) {
  const { gaps } = turnFailures(messages)
  return gaps.length > 0 ? { dataGaps: gaps } : {}
}

/** A recovery run's nudge (never stored) and whether its first step may call tools. */
type Rescue = { nudge: string; toolChoice: "auto" | "none" }

/** What the user is told when the stop gate sends the model back. */
const RESCUE_NOTICE: Record<RecoveryKind, string> = {
  malformed: "Model gọi tool sai định dạng nên lượt dừng khi chưa trả lời.",
  "text-call": "Model viết lời gọi tool thành chữ nên tool chưa chạy.",
  length: "Câu trả lời bị cắt vì chạm giới hạn độ dài output.",
  empty: "Model dừng khi chưa viết câu trả lời.",
  promise: "Model nói sẽ lấy thêm dữ liệu nhưng dừng mà chưa làm.",
  fragment: "Câu trả lời bị cụt đầu (model viết tiếp câu cũ thay vì trả lời tin nhắn mới).",
  unfetched: "Câu trả lời trên ghi số liệu kèm nguồn nhưng chưa gọi tool nào: đừng dùng các số đó.",
  draft: "Model viết bản nháp (dàn ý, việc sẽ làm) thay vì câu trả lời.",
  "question-echo": "Model chỉ lặp lại câu hỏi thay vì trả lời.",
  "nudge-echo": "Model chép lại lời nhắc của harness thay vì trả lời.",
}

type AssistantMessage = Extract<ModelMessage, { role: "assistant" }>
type AssistantPart = Exclude<AssistantMessage["content"], string>[number]

const assistantParts = (message: AssistantMessage): AssistantPart[] =>
  typeof message.content === "string" ? (message.content ? [{ type: "text", text: message.content }] : []) : message.content

/**
 * A recovered run's broken final step leaves history: its text (empty, or only echoed todo
 * lines, a draft, invented figures) is dropped, and the message with it unless it carries tool
 * calls. The step may end on its own tool results (a closing todo_write): they stay. The answer
 * that follows takes its place, so two model turns never sit side by side.
 */
export function dropFinalText(messages: ModelMessage[]): ModelMessage[] {
  const index = messages.findLastIndex((m) => m.role === "assistant")
  if (index < 0 || messages.slice(index + 1).some((m) => m.role !== "tool")) return messages
  const message = messages[index] as AssistantMessage
  const parts = assistantParts(message).filter((part) => part.type !== "text")
  if (!parts.some((part) => part.type === "tool-call")) return [...messages.slice(0, index), ...messages.slice(index + 1)]
  return [...messages.slice(0, index), { ...message, content: parts }, ...messages.slice(index + 1)]
}

/**
 * How many of a run's last model requests lose their text in dropFinalText, so a UI takes as many off
 * the screen: 2 when the last request wrote no message at all (`requests` counts it, the messages do
 * not), so the text dropped is the one written beside the tool calls of the request before it.
 */
/** Runs sent again after the stream broke mid-way, per turn (a provider that keeps dropping fails the turn). */
export const STREAM_RESUMES = 2
/** The result of a call cut by a dropped connection: the model may call it again. */
const STREAM_CUT = "Tool interrupted: the connection to the model dropped before its result came back. Call it again if you still need it."

const callsTools = (m: ModelMessage) => Array.isArray(m.content) && m.content.some((p) => p.type === "tool-call")
const assistantText = (m: ModelMessage) =>
  typeof m.content === "string" ? m.content : Array.isArray(m.content) ? m.content.map((p) => (p.type === "text" ? p.text : "")).join("") : ""

export function droppedRequests(response: ModelMessage[], requests: number): 1 | 2 {
  const index = response.findLastIndex((m) => m.role === "assistant")
  const assistants = response.filter((m) => m.role === "assistant").length
  const tail = response.slice(index + 1)
  return index >= 0 && requests > assistants && tail.length > 0 && tail.every((m) => m.role === "tool") ? 2 : 1
}

/** A cut answer and its continuation become one assistant message (the nudge between is not kept). */
export function continueAnswer(kept: ModelMessage[], more: ModelMessage[]): ModelMessage[] {
  const prev = kept.at(-1)
  const next = more[0]
  if (prev?.role !== "assistant" || next?.role !== "assistant") return [...kept, ...more]
  const parts = [...assistantParts(prev), ...assistantParts(next)]
  const joined: typeof parts = []
  for (const part of parts) {
    const tail = joined.at(-1)
    if (part.type === "text" && tail?.type === "text") joined[joined.length - 1] = { ...tail, text: tail.text + part.text }
    else joined.push(part)
  }
  return [...kept.slice(0, -1), { ...prev, content: joined }, ...more.slice(1)]
}

/** Cards this turn: switched on, the main agent, the notebook present, a model above tier C (design-v5 §6). */
const cardsOn = (opts: { cards?: boolean; role?: string; memory?: unknown }, tier: Tier) =>
  !!opts.cards && opts.role !== "subagent" && !!opts.memory && tier !== "C"

/**
 * Echoed todo status lines and harness markup out of every assistant text (stop-gate.ts
 * stripEchoes). `echoes`/`markup` false keep that kind; `tags` collects the markup removed.
 */
export function stripEchoMessages(
  messages: ModelMessage[],
  { echoes = true, markup = true, tags }: { echoes?: boolean; markup?: boolean; tags?: Set<string> } = {},
): ModelMessage[] {
  const clean = (text: string) => {
    let out = text
    if (markup) {
      const stripped = stripMarkup(out)
      for (const tag of stripped.tags) tags?.add(tag)
      out = stripped.text
    }
    return echoes ? stripEchoes(out, { markup: false }) : out
  }
  return messages.flatMap((message): ModelMessage[] => {
    if (message.role !== "assistant") return [message]
    if (typeof message.content === "string") {
      const text = clean(message.content)
      return text === message.content ? [message] : text ? [{ ...message, content: text }] : []
    }
    const parts: AssistantPart[] = message.content.flatMap((part): AssistantPart[] => {
      if (part.type !== "text") return [part]
      const text = clean(part.text)
      return text === part.text ? [part] : text ? [{ ...part, text }] : []
    })
    if (parts.length === message.content.length && parts.every((p, i) => p === message.content[i])) return [message]
    return parts.some((p) => p.type !== "reasoning") ? [{ ...message, content: parts }] : []
  })
}

/**
 * Put the per-request user context in front of the first user message instead of adding a
 * separate one: two user messages in a row are rejected or mishandled by some providers.
 */
export function withContext(messages: ModelMessage[], context: string | undefined): ModelMessage[] {
  if (!context) return messages
  const index = messages.findIndex((m) => m.role === "user")
  if (index < 0) return messages
  const first = messages[index] as Extract<ModelMessage, { role: "user" }>
  const parts = typeof first.content === "string" ? [{ type: "text" as const, text: first.content }] : first.content
  const copy = [...messages]
  copy[index] = { ...first, content: [{ type: "text", text: context }, ...parts] }
  return copy
}

/**
 * The user message as stored in history: optional reminder block, what the user typed, the
 * @-attached files, then the images (Claude Code's order: text first; the `[Image #N]`
 * labels refer to them).
 */
export function userMessage(input: string, reminders: string[], images: RunOptions["images"] = [], attachments: string[] = []): ModelMessage {
  if (reminders.length === 0 && images.length === 0 && attachments.length === 0) return { role: "user", content: input }
  return {
    role: "user",
    content: [
      ...(reminders.length > 0 ? [{ type: "text" as const, text: `<${REMINDER_TAG}>\n${reminders.join("\n\n")}\n</${REMINDER_TAG}>` }] : []),
      { type: "text" as const, text: input },
      ...attachments.map((text) => ({ type: "text" as const, text })),
      ...images.map((i) => ({ type: "file" as const, data: i.data, mediaType: i.mediaType })),
    ],
  }
}

/**
 * Visible text of a user message, without reminder blocks or attached files (for UIs
 * rebuilding transcripts, and the auto-mode classifier: a file's content is not the user's).
 */
export function visibleUserText(message: ModelMessage) {
  if (message.role !== "user") return ""
  if (typeof message.content === "string") return message.content.startsWith(`<${REMINDER_TAG}>`) ? "" : message.content
  return message.content
    .filter((p) => p.type === "text" && !p.text.startsWith(`<${REMINDER_TAG}>`) && !isAttachmentText(p.text))
    .map((p) => (p as { text: string }).text)
    .join("\n")
}

/**
 * Body of the last `<id>` block sent inside a reminder, or undefined. Reminders that only go
 * out when they change (`<quyen_tep>`) compare against it.
 */
export function lastReminder(history: readonly ModelMessage[], id: string): string | undefined {
  const open = `<${id}>\n`
  const close = `\n</${id}>`
  for (let i = history.length - 1; i >= 0; i--) {
    const m = history[i]!
    if (m.role !== "user" || typeof m.content === "string") continue
    for (const part of m.content) {
      if (part.type !== "text" || !part.text.startsWith(`<${REMINDER_TAG}>`)) continue
      const start = part.text.indexOf(open)
      if (start < 0) continue
      const end = part.text.indexOf(close, start)
      if (end > start) return part.text.slice(start + open.length, end)
    }
  }
  return undefined
}

/**
 * Calls the SDK could not parse. A short name from <tool_hoan> (`vn_quote_history`,
 * `server/tool`) that matches one active tool is rewritten to its full name. A deferred tool
 * the model called before loading it cannot run at this step (AI SDK 7 parses a repaired
 * call against the step's active tools), but the call itself loads it: the error says so,
 * with its parameters, and the model calls it again instead of spending a tool_search step.
 * `null` = keep the SDK's own error.
 */
async function repairCall<T extends { toolName: string; input?: string }>(
  registry: ToolRegistry,
  built: BuiltToolSet | undefined,
  active: string[] | undefined,
  loaded: readonly string[],
  toolCall: T,
  error: unknown,
): Promise<T | null> {
  if (!built) return null
  const deferring = built.deferring || built.deferred.length > 0
  if (!NoSuchToolError.isInstance(error)) return null
  // A tool #278 folded into another (a resumed conversation, a model copying its history): the call
  // runs as the new tool with the action/kind the old one stood for. Deferred, it loads like any
  // deferred tool below, the error naming the field to pass.
  const renamed = Object.hasOwn(RENAMED_TOOLS, toolCall.toolName) ? RENAMED_TOOLS[toolCall.toolName] : undefined
  if (renamed && renamed.tool in built.tools && (!active || active.includes(renamed.tool))) {
    let input: Record<string, unknown> = {}
    try {
      const parsed = JSON.parse(toolCall.input || "{}")
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) input = parsed
    } catch {}
    return { ...toolCall, toolName: renamed.tool, input: JSON.stringify(renamedInput(renamed, input)) }
  }
  const names = renamed && renamed.tool in built.tools ? [renamed.tool] : resolveToolName(registry, toolCall.toolName).filter((n) => n in built.tools)
  if (names.length === 1 && (!active || active.includes(names[0]!))) return { ...toolCall, toolName: names[0]! }
  if (names.length === 1 && deferring) {
    const name = names[0]!
    const how = renamed ? ` and ${renamed.field}="${renamed.value}" (${toolCall.toolName} was merged into ${name})` : ""
    // Loaded already yet still not active: cut by the per-request cap. Saying "loaded,
    // call again" here would loop.
    if (loaded.includes(name)) {
      throw new Error(
        `Tool ${name} is loaded but could not be sent with this step: the cap of ${MAX_TOOLS_PER_REQUEST} tools per model call is reached. Answer with the tools you have.`,
      )
    }
    const def = registry.get(name)
    // First line loads it (loadedTools reads it), also when the model used a short name.
    throw new Error(
      [
        `${LOADED_PREFIX}${name}`,
        `Tool ${name} was not in this step, so it did not run; it is loaded now — make the same call again with the name ${name}${how}.`,
        ...(def ? ["", describeTool(registry, def)] : []),
      ].join("\n"),
    )
  }
  if (!deferring) return null
  const many = names.length > 1 ? ` This name matches several tools: ${names.join(", ")}.` : ""
  throw new Error(`No tool "${toolCall.toolName}".${many} Call tool_search (query "select:<name>" or keywords) to load the tool, then call again.`)
}

interface Outcome {
  text: string
  aborted: boolean
  failure?: unknown
  /** Model requests started so far in this turn (tool calls carry the step that made them). */
  steps: number
  /** Billed tokens summed over the steps that reported usage; undefined = none did. */
  usage?: { input: number; output: number }
  /** How the last step ended, as the provider said it (STOP, UNEXPECTED_TOOL_CALL…). */
  rawFinish?: string
  /** The provider's note on that end (Gemini's finishMessage), clipped. */
  finishMessage?: string
  /** The model streamed reasoning (thoughts) in this run. */
  reasoned?: boolean
  /** Text and tool calls of the step running or last finished (the stop gate reads the final step). */
  stepText?: string
  stepTools?: string[]
  /** The SDK's unified finish reason of the last step (stop, length…). */
  finish?: string
  /** Completed steps of this turn (assistant calls + their tool results), for aborted turns. */
  bufferText?: boolean
  progress: ModelMessage[]
  /** Where in `progress` the step cut before its finish starts (a run that failed mid-step). */
  openStepAt?: number
  /** Harness markup taken out of the streamed text (loop/markup.ts); undefined = shown as written. */
  markup?: Set<string>
}

/**
 * Why a run ended without text, from what the provider reported, or undefined when it just
 * stopped. An empty answer was only "(không có câu trả lời)" before: nothing told a
 * Gemini UNEXPECTED_TOOL_CALL from a reply made of thoughts only.
 */
export function emptyReason(outcome: Pick<Outcome, "rawFinish" | "finishMessage" | "reasoned">): string | undefined {
  const raw = outcome.rawFinish && !/^stop$/i.test(outcome.rawFinish) ? outcome.rawFinish : undefined
  const parts = [raw, outcome.finishMessage, !raw && outcome.reasoned ? "chỉ có phần suy luận, không có câu trả lời" : undefined].filter(Boolean)
  return parts.length > 0 ? parts.join(" — ") : undefined
}

/** Relay one streamText run as AgentEvents and report what happened. */
/** Retry notices raised inside the SDK's request, relayed between stream parts. */
class RetryNotices {
  private queue: RetryNotice[] = []
  private wake: (() => void) | undefined
  readonly options: RetryOptions = { onRetry: (notice) => this.push(notice) }
  push(notice: RetryNotice) {
    this.queue.push(notice)
    this.wake?.()
  }
  /** Resolves once a notice is waiting. */
  ready(): Promise<typeof RETRY> {
    if (this.queue.length > 0) return Promise.resolve(RETRY)
    return new Promise((resolve) => (this.wake = () => resolve(RETRY)))
  }
  drain(): RetryNotice[] {
    const out = this.queue
    this.queue = []
    return out
  }
}
const RETRY = Symbol("retry")

async function* relay(
  result: StreamTextResult<ToolSet, Record<string, unknown>, never>,
  registry: ToolRegistry,
  signal: AbortSignal | undefined,
  outcome: Outcome,
  notices?: RetryNotices,
  stall?: { ms: number; onStall: () => void },
  /** Images in tool results reach the model (Prepared.images), as in the tool set. */
  images = false,
  /** The tools the current step's request sent, in order (sendOrder), for step-usage. */
  sentTools?: () => string[] | undefined,
  /** The provider an OpenRouter request was routed to, when the SDK's metadata does not say. */
  servedBy?: () => string | undefined,
): AsyncGenerator<AgentEvent> {
  const started = new Map<string, number>()
  // The turn's completed steps so far, kept so an abort or failure keeps work whose tools
  // already ran (closeDanglingToolCalls patches calls left without a result). They are
  // stored as the SDK's own response messages would be: tool results through the same
  // conversion as the tool set (text, images only for a model that sees them, never the
  // chart payload), errors cleaned, provider metadata (Gemini thought signatures) kept.
  let stepText = ""
  /** A step started and not finished: what a failure flushes is that step's part. */
  let stepOpen = false
  // Markup never reaches the screen: one filter per step, emptied when the step ends.
  let shown: MarkupFilter | undefined
  const stepCalls: Omit<ToolCallPart, "type">[] = []
  const stepResults: Omit<ToolResultPart, "type">[] = []
  const flushProgress = () => {
    if (stepCalls.length === 0 && stepResults.length === 0 && !stepText) return
    const content = [
      ...(stepText ? [{ type: "text" as const, text: stepText }] : []),
      ...stepCalls.map((c) => ({ type: "tool-call" as const, ...c })),
    ]
    if (content.length > 0) outcome.progress.push({ role: "assistant", content })
    if (stepResults.length > 0) outcome.progress.push({ role: "tool", content: stepResults.map((r) => ({ type: "tool-result" as const, ...r })) })
    stepText = ""
    stepCalls.length = 0
    stepResults.length = 0
  }
  // A request is alive while parts arrive OR while a tool call it made still runs: tool
  // execution can take minutes (spawn_subagent, ask_user, MCP) and streams no parts.
  const pendingTools = new Set<string>()
  let stallTimer: ReturnType<typeof setTimeout> | undefined
  const rearm = (ms = stall?.ms ?? 0) => {
    if (!stall) return
    clearTimeout(stallTimer)
    if (pendingTools.size > 0) return
    stallTimer = setTimeout(stall.onStall, ms)
    stallTimer.unref?.()
  }
  try {
    const parts = result.stream[Symbol.asyncIterator]()
    rearm()
    let pending = parts.next()
    for (;;) {
      // While a request waits to be retried no part arrives: show the wait meanwhile.
      const next = notices ? await Promise.race([pending, notices.ready()]) : await pending
      if (next === RETRY) {
        let wait = 0
        for (const notice of notices!.drain()) {
          wait = Math.max(wait, notice.delayMs)
          yield { type: "retry", ...notice }
        }
        // A deliberate retry wait is not a stall: the next attempt gets a full window
        // after the provider's requested delay.
        rearm((stall?.ms ?? 0) + wait)
        continue
      }
      if (next.done) break
      pending = parts.next()
      const part = next.value
      rearm()
      switch (part.type) {
        case "start-step":
          stepOpen = true
          shown = outcome.markup ? markupStreamFilter() : undefined
          outcome.steps++
          outcome.stepText = ""
          outcome.stepTools = []
          break
        case "reasoning-start":
          yield { type: "progress", thought: "start" }
          break
        case "reasoning-delta":
          outcome.reasoned = true
          yield part.text ? { type: "progress", text: part.text } : { type: "progress" }
          break
        case "reasoning-end":
          yield { type: "progress", thought: "end" }
          break
        case "finish-step": {
          {
            const rest = shown?.end()
            if (rest && !outcome.bufferText) yield { type: "text-delta", text: rest }
            for (const tag of shown?.tags ?? []) outcome.markup?.add(tag)
          }
          flushProgress()
          stepOpen = false
          outcome.rawFinish = part.rawFinishReason
          outcome.finish = part.finishReason
          const note = (part.providerMetadata?.google as { finishMessage?: unknown } | undefined)?.finishMessage
          outcome.finishMessage = typeof note === "string" && note.trim() ? note.trim().slice(0, 300) : undefined
          // Every finished step is one model request, usage reported or not (quota counts requests).
          // OpenRouter's Chat Completions SDK names the provider in its metadata; on its Messages API the response header does.
          const served = (part.providerMetadata?.openrouter as { provider?: unknown } | undefined)?.provider ?? servedBy?.()
          yield typeof served === "string" && served ? { type: "step", servedBy: served } : { type: "step" }
          const input = part.usage?.inputTokens
          const output = part.usage?.outputTokens
          if (input === undefined && output === undefined) break
          outcome.usage = { input: (outcome.usage?.input ?? 0) + (input ?? 0), output: (outcome.usage?.output ?? 0) + (output ?? 0) }
          // Input the provider served from its prompt cache, when it says (#278: 74% of B0's input).
          const tools = sentTools?.()
          yield { type: "step-usage", inputTokens: input ?? 0, outputTokens: output ?? 0, ...cacheDetails(part.usage), ...(tools ? { tools } : {}) }
          break
        }
        case "text-delta":
          outcome.text += part.text
          outcome.stepText = (outcome.stepText ?? "") + part.text
          stepText += part.text
          if (!outcome.bufferText) {
            const text = shown ? shown.push(part.text) : part.text
            if (text) yield { type: "text-delta", text }
          }
          break
        case "tool-call":
          outcome.stepTools = [...(outcome.stepTools ?? []), part.toolName]
          started.set(part.toolCallId, Date.now())
          stepCalls.push({
            toolCallId: part.toolCallId,
            toolName: part.toolName,
            input: part.input,
            ...(part.providerMetadata ? { providerOptions: part.providerMetadata } : {}),
          })
          pendingTools.add(part.toolCallId)
          rearm()
          yield {
            type: "tool-start",
            callId: part.toolCallId,
            name: part.toolName,
            label: label(registry, part.toolName, part.input),
            input: part.input,
            step: Math.max(1, outcome.steps),
          }
          break
        case "tool-result":
        case "tool-error": {
          const ok = part.type === "tool-result"
          yield {
            type: "tool-end",
            callId: part.toolCallId,
            ok,
            output: ok ? stringify(part.output) : toolErrorText(describeError(part.error)),
            chart: ok ? chartOf(part.output) : undefined,
            durationMs: Date.now() - (started.get(part.toolCallId) ?? Date.now()),
          }
          pendingTools.delete(part.toolCallId)
          stepResults.push({
            toolCallId: part.toolCallId,
            toolName: part.toolName,
            output: ok ? keptOutput(part.output, images) : { type: "error-text", value: toolErrorText(describeError(part.error)) },
          })
          rearm()
          break
        }
        case "abort":
          outcome.aborted = true
          break
        case "error":
          outcome.failure = part.error
          break
      }
    }
  } catch (error) {
    if (signal?.aborted) outcome.aborted = true
    else outcome.failure = error
  } finally {
    // A turn cut mid-step still keeps what completed: the abort path reads outcome.progress.
    if (stepOpen) outcome.openStepAt = outcome.progress.length
    flushProgress()
    clearTimeout(stallTimer)
  }
  if (signal?.aborted) outcome.aborted = true
}

interface Prepared {
  target: Awaited<ReturnType<typeof resolveTarget>>
  tier: Tier
  tools: ToolSet | undefined
  built: BuiltToolSet | undefined
  /** What decides the tools each request sends and their order (sendOrder). */
  plan: ToolPlan | undefined
  /** Images in tool results reach the model. */
  images: boolean
  /** Images in user messages reach the model. */
  userImages: boolean
  assembled: Assembled
  /** RunOptions.conversationId. */
  conversation?: string
  supportsTools: boolean
  effort?: Effort
  /** RunOptions.showThoughts. */
  showThoughts?: boolean
}

type TargetLike = {
  provider: { npm?: string; api?: string; models: Record<string, { modalities?: { input?: string[] }; provider?: { npm?: string; api?: string } }> }
  model: string
}

/**
 * Whether images in tool results reach the model as real image parts. Only the request
 * shapes checked in test/image-routing.test.ts (against the bundled SDKs) qualify:
 * - Anthropic: an image block inside tool_result.
 * - OpenAI Responses API (the official endpoint): input_image in function_call_output.
 *   OpenAI-SDK providers with their own base URL use Chat Completions, which puts the
 *   base64 into the tool message as text — never there.
 * - Gemini 3: inlineData inside functionResponse.parts. Gemini 2.x takes a different
 *   ("legacy") shape we cannot verify without a live key — placeholders until then.
 */
function imagesReachModel(npm: string, api: string | undefined, model: string) {
  if (npm === "@ai-sdk/anthropic") return true
  if (npm === "@ai-sdk/openai") return !api
  if (npm === "@ai-sdk/google") return model.startsWith("gemini-3")
  return false
}

/** How to build the tool set for this model: schema dialect and whether it can see images. */
export function toolSetOptions(target: TargetLike | undefined): ToolSetOptions {
  if (!target) return {}
  const info = target.provider.models[target.model]
  const npm = info?.provider?.npm ?? target.provider.npm ?? ""
  const api = info?.provider?.api ?? target.provider.api
  return {
    // Gemini through OpenRouter or a gateway still has Gemini's schema rules.
    flavor: npm.startsWith("@ai-sdk/google") || /gemini/i.test(target.model) ? "gemini" : "default",
    images: imagesReachModel(npm, api, target.model) && (info?.modalities?.input ?? []).includes("image"),
  }
}

/**
 * Whether the model takes images the user pasted. Unlike images inside tool results, user
 * image parts are understood by every bundled SDK; models.dev says which models see them.
 */
export function acceptsImageInput(target: TargetLike | undefined): boolean {
  if (!target) return false
  return (target.provider.models[target.model]?.modalities?.input ?? []).includes("image")
}

/** Deferred tools are worth it once their definitions would take this share of the context. */
export const DEFER_CONTEXT_SHARE = 0.1
export const DEFAULT_DEFER_MIN_TOOLS = 40

/**
 * Whether deferrable tools (MCP and the optional built-in ones) go out by name only this
 * request (tool search). "auto" defers all of them once they are many (tool choice degrades
 * past ~30–50) or heavy for the context; below that it defers only the `deferByDefault` local
 * tools that turns rarely use (grep, sessions, send/stop; glob_files and doctor_local stay visible, #317). A subagent's
 * tools are already narrowed by its type, so it keeps them visible.
 */
export function shouldDefer(
  config: Pick<Config, "toolSearch" | "toolSearchMinTools">,
  registry: ToolRegistry,
  context: number | undefined,
  flavor?: SchemaFlavor,
) {
  const mode = config.toolSearch ?? "auto"
  if (mode === "off" || !registry.get(TOOL_SEARCH)) return false
  const deferrable = registry.list().filter((d) => d.deferrable)
  if (deferrable.length === 0) return false
  if (mode === "on") return true
  if (deferrable.length > (config.toolSearchMinTools ?? DEFAULT_DEFER_MIN_TOOLS)) return true
  if (context && registry.estimateTokens(deferrable, flavor) > context * DEFER_CONTEXT_SHARE) return true
  if (registry.origin) return false
  return deferrable.some((d) => d.deferByDefault) ? "default" : false
}

/** Deferred tool names grouped by MCP server, short names where they are unambiguous. */
export function deferredByServer(registry: ToolRegistry, names: string[]) {
  const groups = new Map<string, string[]>()
  for (const name of names) {
    const source = registry.get(name)?.source ?? "?"
    const server = source.replace(/^mcp:/, "")
    const prefix = serverPrefix(server)
    const short = source.startsWith("mcp:") && name.startsWith(prefix) ? name.slice(prefix.length) : name
    const unique = short === name || resolveToolName(registry, short).length === 1
    groups.set(server, [...(groups.get(server) ?? []), unique ? short : `${sanitize(server)}/${short}`])
  }
  return [...groups].map(([server, tools]) => ({ server, tools }))
}

/**
 * Tools offered only once a message names them (issue #309 B2). `read_result` reads back a result the
 * conversation no longer holds, and every way to need it names it: a pruned result's line, the compaction
 * summary, a capped table's note. Declared from the start (so it never shifts the declared set), it costs
 * its ~200 tokens only in requests that can use it: in or16, 10 of 309 OpenTrading trials called it.
 */
export const ON_MENTION_TOOLS = ["read_result"]

/**
 * Whether this request's deferred tools go out the native way (tools/native-deferral.ts): the Anthropic Messages
 * format, on a model that takes `defer_loading` and `tool_reference`.
 */
export function nativeDeferral(target: { model: string; provider: { npm?: string; models: Record<string, { provider?: { npm?: string } }> } }): boolean {
  // The SDK the request is sent with: Claude on OpenRouter goes through its Messages API (providers.ts wireOf).
  const { npm } = sdkOf(target.provider as never, target.model)
  return npm === "@ai-sdk/anthropic" && supportsNativeDeferral(target.model)
}

/** Tools a compaction carried over (its marker lists them): declared in full, as nothing references them any more. */
function carriedTools(history: readonly ModelMessage[]): string[] {
  const first = history[0]
  return first && isCompactMarker(first) ? compactCarry(first).tools : []
}

/**
 * What decides the tools a request sends, fixed for a turn: the tools sent from the start, the permission
 * mode's tools, and what this turn preloads (ultradesk's desk_run).
 */
export interface ToolPlan {
  /** Always sent, in the registry's (priority, name) order: no deferred, on-demand or on-mention tool. */
  base: string[]
  /** The mode's own tools (▸ ask / ▸▸ auto declare write_file and edit_file in full), by name. */
  mode: string[]
  /** Tools this turn makes callable up front. */
  preload: string[]
}

export function toolPlan(built: BuiltToolSet, opts: { mode?: readonly string[]; preload?: readonly string[]; onDemand?: (name: string) => boolean } = {}): ToolPlan {
  const deferrable = new Set(built.deferrable)
  const later = new Set([...ON_MENTION_TOOLS, ...(opts.preload ?? [])])
  return {
    base: built.names.filter((n) => !deferrable.has(n) && !later.has(n) && !opts.onDemand?.(n)),
    mode: [...(opts.mode ?? [])].filter((n) => deferrable.has(n)).sort(),
    preload: [...(opts.preload ?? [])],
  }
}

/**
 * The tools a request sends, in the order it sends them: the base tools, the mode's tools, then every tool
 * the conversation has made callable since, in the order it first did (loaded by tool_search or load_skill,
 * called, preloaded, an on-mention tool named). A function of the plan and the messages, so a later step or
 * turn only appends to it.
 *
 * The order is the prompt cache's: Anthropic caches tools, then system, then messages, and a tool added,
 * removed or moved invalidates all three. Sending a tool loaded in turn N in another place from turn N+1 on
 * read 0 tokens from cache at every turn's first request (05/12, Claude Haiku 5.5 through OpenRouter).
 * `preloadAt`: the index of the turn's user message in `messages`.
 */
export function sendOrder(built: BuiltToolSet, plan: ToolPlan, messages: readonly ModelMessage[], preloadAt?: number): string[] {
  const order: string[] = []
  const has = new Set<string>()
  const add = (name: string) => {
    if (has.has(name) || !(name in built.tools)) return
    has.add(name)
    order.push(name)
  }
  plan.base.forEach(add)
  plan.mode.forEach(add)
  // Native deferral: every deferred tool, from the first request on; a later load adds nothing. The on-mention
  // tools too, declared in full: named only inside another tool's text result, they cannot be loaded by a
  // tool_reference (it may not sit beside text), and appending read_result at its first mention re-wrote the
  // whole prompt to the cache (06/12: request 3 of each subagent read 0 or only the tools + system).
  if (built.native) {
    built.deferred.forEach(add)
    ON_MENTION_TOOLS.forEach(add)
  }
  activationOrder(messages, { onMention: ON_MENTION_TOOLS, preload: plan.preload, preloadAt: preloadAt ?? (plan.preload.length > 0 ? messages.length : undefined) }).forEach(add)
  // The cap cuts the tail of a list that only grows at its end: what is sent keeps its place. Tools declared
  // with defer_loading take no context, so the cap is only for the others (toToolSet already applied it).
  return built.native ? order : order.slice(0, MAX_TOOLS_PER_REQUEST)
}

type TurnInput = Omit<RunOptions, "history" | "signal" | "maxSteps"> & {
  /** Conversation so far; decides which deferred tools are already loaded. */
  history?: ModelMessage[]
}

/** Per-turn extras gathered before assembly (recall and hooks run only for real turns). */
interface TurnExtras {
  recalled?: string
  hookContext?: string[]
}

const cap = (text: string | undefined, max: number) =>
  text && text.length > max ? text.slice(0, max) + "\n" + REMINDER_CAP_MARK : text

/**
 * Any of these sent: the `<quyen_tep>` reminder (workspace, temp folder, mode) rides along.
 * Only the full shell (effect "shell"): a read-only agent's arithmetic-only shell reaches no file.
 */
const FILE_TOOLS = ["read_file", "write_file", "shell"]
const fileTool = (registry: TurnInput["registry"], name: string) => FILE_TOOLS.includes(name) && (name !== "shell" || registry.get(name)?.effect === "shell")

/** `<quyen_tep>`: the workspace and the mode line, naming only the file tools the registry holds. */
export function fileAccessNote(registry: TurnInput["registry"], mode: Parameters<typeof modeNote>[0], profile?: "terminal" | "machine"): string {
  const present = new Set(registry.list().map((d) => d.name))
  const workspace = registry.workspace!
  // Issue #309 A2: data results are also files a script can read, so the model never re-types numbers.
  const files = resultExportDir()
  const shown = files && workspace.contains(files) ? path.relative(workspace.primary, files) || "." : files
  const filesLine = shown
    ? `Data results labelled [ref rN] have the full JSON at ${shown}/rN.json: for calculations on a series, have a script read that file; do not copy numbers by hand.`
    : undefined
  return [workspace.describe(present), filesLine, modeNote(mode, present, profile)].filter(Boolean).join("\n")
}

async function assembleFor(opts: TurnInput, target: Target | undefined, bound: Bound, extras: TurnExtras = {}) {
  const info = target?.provider.models[target.model]
  const supportsTools = info?.tool_call !== false
  const tier = tierOf(info?.limit?.context)
  const setOptions = toolSetOptions(target)
  const defer = supportsTools && shouldDefer(await loadConfig(), opts.registry, info?.limit?.context, setOptions.flavor)
  // ‖ read-only sends the local write tools by name only; ▸ declares them in full.
  const mode = opts.registry.gate?.mode ?? "read-only"
  const modeTools = mode === "read-only" ? [] : opts.registry.list().filter((d) => d.effect).map((d) => d.name)
  // Native deferral: every deferred tool is declared from the start; a load is a tool_reference, not a change of
  // the list (tools/native-deferral.ts). Only what must be declared in full counts as loaded: the mode's tools,
  // preloads, and tools carried through a compaction (the summary holds no tool_reference to them).
  const native = !!defer && !!target && nativeDeferral(target)
  const fromHistory = native ? carriedTools(opts.history ?? []) : loadedTools(opts.history ?? [])
  const loaded = new Set([...fromHistory, ...modeTools, ...(opts.preload ?? [])])
  const built = supportsTools ? opts.registry.toToolSet({ ...setOptions, defer, loaded, native, financeState: opts.financeState, groundedFinancial: opts.groundedFinancial }) : undefined
  const toolNames = built?.names ?? []
  const assembled = assemble({
    tier,
    tools: toolNames,
    skills: opts.skills,
    sticky: opts.sticky ?? [],
    role: opts.role,
    agentPrompt: opts.agentPrompt,
    ...(opts.profile ? { profile: opts.profile } : {}),
    // A subagent works for the main agent: no investor profile (bindTurn never reads it for one).
    investorProfile: bound.profile,
    constraints: bound.constraints,
    unread: bound.unread,
    memoryInstructions: opts.memory?.instructions?.(),
    memoryCards: cardsOn(opts, tier),
    memoryIndex: cap(await opts.memory?.index?.({ sessionId: opts.sessionId ?? "", tier }).catch(() => undefined), MEMORY_INDEX_MAX_CHARS),
    recalled: extras.recalled,
    hookContext: extras.hookContext,
    desk: opts.desk,
    input: opts.input,
    now: opts.now ?? new Date(),
    clockPolicy: opts.clockPolicy,
    prevClock: opts.prevClock,
    // Every tool the policy defers, loaded or not: loading one must not change the system prompt.
    deferredTools: built && built.deferrable.length > 0 ? deferredByServer(opts.registry, built.deferrable) : undefined,
    nativeDeferral: built?.native,
    declaredTools: built ? Object.keys(built.tools) : undefined,
    mcpInstructions: opts.serverInstructions?.(),
    todos: currentTodos(opts.history ?? []),
    fileAccess: toolNames.some((t) => fileTool(opts.registry, t)) && opts.registry.workspace ? fileAccessNote(opts.registry, mode, opts.profile) : undefined,
    prevFileAccess: lastReminder(opts.history ?? [], "quyen_tep"),
    disabled: opts.disabled,
  }, opts.promptDir === undefined ? undefined : validatePromptDir(opts.promptDir))
  if (built && built.names.length > 0) {
    const share = info?.limit?.context ? built.tokens / info.limit.context : 0
    assembled.report.push({
      id: "tool_schemas",
      layer: 7,
      channel: "system",
      tokens: built.tokens,
      truncated: built.hidden.length > 0,
      dropped: false,
      note:
        `${built.names.length} tool` +
        (built.deferred.length > 0 ? ` · hoãn ${built.deferred.length}${built.native ? " (native, defer_loading)" : ""}` : "") +
        (built.hidden.length > 0 ? ` · ẩn ${built.hidden.reduce((n, h) => n + h.count, 0)} do giới hạn ${built.names.length}` : "") +
        (share > 0.25 ? ` · chiếm ${Math.round(share * 100)}% context, nên lọc bớt tool` : ""),
    })
  }
  const plan = built ? toolPlan(built, { mode: modeTools, preload: opts.preload, onDemand: (n) => !!opts.registry.get(n)?.onDemand }) : undefined
  return { tier, supportsTools, toolNames, built, plan, assembled }
}

async function prepare(opts: TurnInput, bound: Bound, extras: TurnExtras): Promise<Prepared> {
  const target = opts.target ?? (await resolveTarget())
  const { tier, supportsTools, toolNames, built, plan, assembled } = await assembleFor(opts, target, bound, extras)
  return {
    target,
    tier,
    supportsTools,
    built,
    plan,
    images: toolSetOptions(target).images ?? false,
    userImages: acceptsImageInput(target),
    tools: toolNames.length > 0 ? built!.tools : undefined,
    assembled,
    effort: opts.effort,
    showThoughts: opts.showThoughts,
    conversation: opts.conversationId,
  }
}

/** Messages that carry an Anthropic cache breakpoint: the last two (with the system prompt, 3 of the 4 allowed). */
export const CACHED_TAIL_MESSAGES = 2

type WithOptions = { providerOptions?: Record<string, unknown> }
const CACHE_MARK = { type: "ephemeral" } as const

/** Options without a cache mark an earlier step left on them. */
function withoutMark<T extends WithOptions>(x: T): T {
  const anthropic = x.providerOptions?.anthropic as Record<string, unknown> | undefined
  if (!anthropic || !("cacheControl" in anthropic)) return x
  const { cacheControl: _, ...rest } = anthropic
  return { ...x, providerOptions: { ...x.providerOptions, anthropic: rest } }
}

const withMark = <T extends WithOptions>(x: T): T => ({
  ...x,
  providerOptions: { ...x.providerOptions, anthropic: { ...(x.providerOptions?.anthropic as object | undefined), cacheControl: CACHE_MARK } },
})

/** A message without the marks an earlier step left on it or its parts. */
function unmarked<M extends WithOptions & { content?: unknown }>(m: M): M {
  const out = withoutMark(m)
  if (!Array.isArray(out.content)) return out
  const parts = (out.content as WithOptions[]).map(withoutMark)
  return parts.every((p, i) => p === (out.content as WithOptions[])[i]) ? out : { ...out, content: parts }
}

/**
 * A message marked as one cache breakpoint. A tool message holds every result of a step's parallel
 * calls: the OpenRouter SDK sends each result as a message of its own and copies a message-level mark
 * onto all of them, so 7 parallel calls made 9 breakpoints and Anthropic refused the request ("A maximum
 * of 4 blocks with cache_control may be provided"). Its last result carries the mark instead, which is
 * where the Anthropic SDK puts a message-level mark anyway.
 */
function marked<M extends WithOptions & { role: string; content?: unknown }>(m: M): M {
  const clean = unmarked(m)
  if (m.role === "tool" && Array.isArray(clean.content) && clean.content.length > 0) {
    const parts = [...(clean.content as WithOptions[])]
    parts[parts.length - 1] = withMark(parts[parts.length - 1]!)
    return { ...clean, content: parts }
  }
  return withMark(clean)
}

/**
 * Anthropic cache breakpoints on the last messages of a request (copies: the history is not
 * changed). Marks on older messages are taken off, so a request holds at most `count` of them
 * besides the system prompt's (Anthropic allows 4), whatever SDK turns them into blocks.
 */
export function withCacheMarks<M extends { role: string; providerOptions?: Record<string, unknown>; content?: unknown }>(messages: M[], count = CACHED_TAIL_MESSAGES): M[] {
  const from = Math.max(0, messages.length - count)
  return messages.map((m, i) => (m.role === "system" ? m : i < from ? unmarked(m) : marked(m)))
}

/**
 * The cache marks on every request the model sends, each step of a turn included (#333). Marking
 * the turn's first request only (requestFor) left the tool calls and results of later steps out
 * of the cache: prepareStep rebuilds each step's messages from the first request's. As a model
 * middleware the marks follow the end of each step's prompt, so each step reads the previous
 * step's whole prompt from cache.
 */
export const anthropicCacheMiddleware = (count = CACHED_TAIL_MESSAGES): LanguageModelMiddleware => ({
  transformParams: async ({ params }) => ({ ...params, prompt: withCacheMarks(params.prompt, count) }),
})

/**
 * Whether requests carry Anthropic cache breakpoints. Claude caches only where a request marks it,
 * whether it is called directly or through OpenRouter: there, without marks, every request of a
 * Claude model was billed in full (seen in /context: 7 requests, 0 tokens read from cache). The
 * OpenRouter provider reads the same `providerOptions.anthropic.cacheControl` and sends `cache_control`.
 */
export function marksCache(target: { model: string; provider: { npm?: string; models: Record<string, { provider?: { npm?: string } }> } }): boolean {
  const { npm } = sdkOf(target.provider as never, target.model)
  if (npm === "@ai-sdk/anthropic") return true
  return npm === "@openrouter/ai-sdk-provider" && target.model.toLowerCase().startsWith("anthropic/")
}

/**
 * The request as sent: placeholders for images the model cannot see, the user/session
 * context on the first user message, the cache mark for Anthropic, and the tools visible
 * now (tool search). Turns and the compaction summary share it, so both send the same prefix.
 */
function requestFor(p: Prepared, messages: ModelMessage[], retry: RetryOptions = {}) {
  // After /model to a model without vision, earlier screenshots become placeholders.
  const visible = p.images && p.userImages ? messages : stripImages(messages, { tool: !p.images, user: !p.userImages })
  const anthropic = marksCache(p.target)
  // Anthropic caches only where asked: the static system prompt is marked here, the end of each
  // step's prompt by anthropicCacheMiddleware (#333). Others cache by prefix.
  // Native deferral: tool_search results go out as tool_reference blocks (tools/native-deferral.ts).
  // Claude thinking saved by the Chat Completions SDK (before 0.6.0) goes on through the Anthropic SDK.
  const carried = sdkOf(p.target.provider, p.target.model).npm === "@ai-sdk/anthropic" ? carryReasoningSignatures(visible) : visible
  const shaped = p.built?.native ? nativeToolResults(carried, new Set(p.built.deferred)) : carried
  const request = withContext(shaped, p.assembled.context)
  const system: string | SystemModelMessage = anthropic
    ? { role: "system", content: p.assembled.system, providerOptions: { anthropic: { cacheControl: { type: "ephemeral" } } } }
    : p.assembled.system
  // Requests are retried by kind of failure (retry.ts); the SDK's own retry stays off.
  // The cache marks are set per step (anthropicCacheMiddleware), inside the retry: a retry resends the same prompt.
  const model = wrapLanguageModel({
    model: languageModel(p.target.provider, p.target.model, p.target.apiKey, { routing: p.target.routing, conversation: p.conversation }),
    middleware: anthropic ? [retryMiddleware(retry), anthropicCacheMiddleware()] : retryMiddleware(retry),
  })
  const providerOptions = mergeProviderOptions(
    thoughtOptions(p.target),
    p.showThoughts ? claudeSummaryOptions(p.target, p.effort) : undefined,
    effortOptions(p.target, p.effort),
  )
  return { system, request, model, active: p.built && p.plan ? sendOrder(p.built, p.plan, request) : undefined, providerOptions }
}

/**
 * Gemini streams its thoughts only when asked (`includeThoughts`); otherwise a thinking model
 * sends nothing until it answers, which the stall timer and the subagent watchdog cannot tell
 * from a hung request. opencode asks for them on every Google reasoning model too
 * (provider/transform.ts). The chat shows them (config `ui.thinking`); elsewhere they only count as progress.
 */
export function thoughtOptions(target: TargetLike & { provider: { models: Record<string, { reasoning?: boolean }> } }) {
  const info = target.provider.models[target.model]
  const npm = info?.provider?.npm ?? target.provider.npm
  if (npm !== "@ai-sdk/google" || !info?.reasoning) return undefined
  return { google: { thinkingConfig: { includeThoughts: true } } }
}

/** Claude models that think unless told not to: naming adaptive thinking changes nothing for them. */
const THINKS_BY_DEFAULT = /claude-(fable|mythos|opus|sonnet|haiku)-5(?!\d)/

/**
 * Claude 5 returns its thinking blocks empty unless asked for the summary (`display`). The request must then
 * name the thinking type too, and adaptive is what these models already do; `display` changes neither the
 * cost nor the prompt cache (platform.claude.com, thinking configuration). Not for Claude 4.x, where naming
 * adaptive would turn thinking on; not with effort off, which cannot be sent with `display`; and only to
 * Anthropic itself and OpenRouter, since another gateway may reject the field.
 */
export function claudeSummaryOptions(target: TargetLike & Parameters<typeof effortOptions>[0], effort: Effort | undefined) {
  const { npm, baseURL } = sdkOf(target.provider, target.model)
  if (npm !== "@ai-sdk/anthropic" || effort === "off") return undefined
  if (baseURL && !isOpenRouterHost(baseURL) && !/^https:\/\/api\.anthropic\.com(\/|$)/.test(baseURL)) return undefined
  if (!THINKS_BY_DEFAULT.test(target.model.replaceAll(".", "-"))) return undefined
  return { anthropic: { thinking: { type: "adaptive", display: "summarized" } } }
}

/** Whether the request's tool set has `name` (a final tool the caller registered). */
function registryHas(built: BuiltToolSet | undefined, name: string) {
  return !!built && name in built.tools
}

/** Context size after a response: the last step's prompt plus its answer, as the provider counted it. */
async function lastStepTokens(result: { steps: PromiseLike<{ usage: LanguageModelUsage }[]> }): Promise<number | undefined> {
  try {
    const usage = (await result.steps).at(-1)?.usage
    if (usage?.inputTokens === undefined) return undefined
    return usage.inputTokens + (usage.outputTokens ?? 0)
  } catch {
    return undefined
  }
}

/**
 * What the next step's request will hold: the last request and its answer as the provider
 * counted them, plus what came after that answer (its tool results). Undefined usage: 0.
 */
function stepSize(usage: LanguageModelUsage | undefined, messages: readonly ModelMessage[]) {
  if (usage?.inputTokens === undefined) return 0
  const answeredAt = messages.findLastIndex((m) => m.role === "assistant")
  return usage.inputTokens + (usage.outputTokens ?? 0) + tokensOf(messages.slice(answeredAt + 1))
}

/**
 * The next request's size when the provider reported no usage. An image counts as IMAGE_TOKENS
 * (tokensOf), not as its base64: a 1 MB screenshot is ~1.6k tokens, not ~350k (#332).
 */
export const estimateRequest = (system: string | SystemModelMessage, messages: ModelMessage[], toolTokens = 0) =>
  estimateTokens(typeof system === "string" ? system : JSON.stringify(system)) + tokensOf(messages) + toolTokens

/**
 * Compaction step 2: the model condenses `head` (older turns) into a structured summary.
 * Same system prompt and tool set as a turn, tools disabled; the instruction comes last. A
 * prompt-too-long error drops the oldest turn and retries (at most twice).
 *
 * Memory never reaches the summary (spec 007): every memory block in `head` is cut down to its label,
 * and the request carries no memory guide, no notebook index and no constraint block. A summary is plain
 * text, so a delete could not mask what it copied, and the index and constraints are sent again with
 * every request anyway.
 */
export async function summarizeConversation(
  opts: Omit<TurnInput, "input"> & { head: ModelMessage[]; prompt: string; signal?: AbortSignal },
): Promise<string> {
  opts = { ...opts, memory: undefined, constraints: undefined }
  let head = labelsOnly(opts.head)
  // The same effort as the conversation's turns (the level saved for this model unless the caller passes one).
  const summaryTarget = opts.target ?? (await resolveTarget().catch(() => undefined))
  const effort = opts.effort ?? (summaryTarget ? savedEffort(await loadConfig(), summaryTarget) : undefined)
  // Not an answer turn, and idle compaction runs while the user is away: a failed source is left out,
  // never held (the profile; constraints are left out above).
  const bound = await bindLenient({ role: opts.role ?? "main", constraints: opts.constraints })
  for (let attempt = 0; ; attempt++) {
    const prepared = await prepare({ ...opts, effort, history: head, input: "" }, bound, {})
    const { system, request, model, active, providerOptions } = requestFor(prepared, [...answerAfterTools(head), { role: "user", content: opts.prompt }])
    try {
      const result = await generateText({
        model,
        instructions: system,
        messages: request,
        tools: prepared.tools,
        activeTools: active,
        toolOrder: active,
        toolChoice: prepared.tools ? "none" : undefined,
        maxOutputTokens: compactOutputTokens(prepared.target),
        abortSignal: opts.signal,
        providerOptions,
        // retry.ts retries transient failures; never a daily-quota 429.
        maxRetries: 0,
      })
      // A cut-off summary loses its last section (what to do next): never use it.
      if (result.finishReason === "length") throw new SummaryTruncated()
      return result.text
    } catch (error) {
      if (error instanceof SummaryTruncated) throw error
      const turns = head.reduce((n, m) => n + (m.role === "user" ? 1 : 0), 0)
      if (attempt >= 2 || turns <= 1 || !isContextOverflow(describeError(error))) throw new Error(describeError(error))
      // Drop the oldest turn: everything up to the second user message.
      const next = head.findIndex((m, i) => i > 0 && m.role === "user")
      head = head.slice(next)
    }
  }
}

/** The summary plus its <analysis> scratchpad; never above what the model can write. */
const COMPACT_MAX_OUTPUT_TOKENS = 12_000
const compactOutputTokens = (target: Target) =>
  Math.min(COMPACT_MAX_OUTPUT_TOKENS, target.provider.models[target.model]?.limit?.output ?? COMPACT_MAX_OUTPUT_TOKENS)

class SummaryTruncated extends Error {
  constructor() {
    super(`Bản tóm tắt dài quá ${COMPACT_MAX_OUTPUT_TOKENS} token và bị cắt; đã giữ nguyên hội thoại.`)
  }
}

/**
 * What the next turn would send, per layer — for /context. Works without a configured model
 * (assumes tier B), so prompt writers can check their layers before connecting a provider.
 */
export async function previewContext(opts: TurnInput) {
  let target: Target | undefined
  try {
    target = await resolveTarget()
  } catch (error) {
    if (!(error instanceof ChatSetupError)) throw error
  }
  const bound = await bindLenient({ role: opts.role ?? "main", constraints: opts.constraints })
  const { assembled, tier, built, plan, toolNames } = await assembleFor(opts, target, bound)
  const loaded = new Set(loadedTools(opts.history ?? []))
  const history = opts.history ?? []
  const flavor = toolSetOptions(target).flavor
  // The tools the next request offers, as requestFor picks them: on-mention tools wait to be named. Under native
  // deferral the deferred ones are sent too but take no context until a tool_reference names them.
  const nativeDeferred = new Set(built?.native ? built.deferred : [])
  const offered = built && plan ? sendOrder(built, plan, history).filter((n) => !nativeDeferred.has(n)) : []
  const toolGroups = groupTools(
    offered.flatMap((name) => {
      const def = opts.registry.get(name)
      if (!def) return []
      const description = (built!.tools[name] as { description?: string } | undefined)?.description ?? def.description
      return [{ name, source: def.source, ...toolText(name, description, opts.registry.jsonSchemaFor(def, flavor)) }]
    }),
  )
  // What the next turn adds once the message is typed: recall from memory, skill hints.
  const pending = [
    ...(opts.memory?.recall ? ["memory_lien_quan"] : []),
    ...(toolNames.includes("load_skill") && !opts.disabled?.has("skill-hints") ? ["goi_y_skill"] : []),
  ]
  // Claude, direct or through OpenRouter: its cache prefix is tools, then system, then messages.
  const anthropic = target ? marksCache(target) : false
  return {
    report: assembled.report,
    /** The request in send order (context-report.ts). */
    sections: wireSections({
      report: assembled.report,
      blocks: assembled.blocks,
      toolsFirst: anthropic,
      toolGroups,
      toolNote: assembled.report.find((r) => r.id === "tool_schemas")?.note,
      history,
      pending,
    }),
    /** Tools travel in a request field of their own; Anthropic caches them ahead of the system prompt. */
    toolsFirst: anthropic,
    history: historyBreakdown(history),
    mcp: mcpDetail(opts.serverInstructions?.() ?? []),
    /** Deferred tools (names only in <tool_hoan>), per server. */
    deferredByServer: built && built.deferred.length > 0 ? deferredByServer(opts.registry, built.deferred) : [],
    hidden: built?.hidden ?? [],
    tier,
    /** Tool search state: tools sent by name only, and deferred tools already loaded. */
    // Native deferral declares every deferred tool, loaded or not: loaded is what history referenced.
    deferred: built ? (built.native ? built.deferred.filter((n) => !loaded.has(n)) : built.deferred) : [],
    loaded: built
      ? Object.keys(built.tools).filter((n) => loaded.has(n) && opts.registry.get(n)?.deferrable && (built.native || !built.deferred.includes(n)))
      : [],
    model: target ? `${target.provider.name} · ${target.model}` : "chưa chọn model (giả định hạng B)",
    /** Sources the next turn could not read: it would be held (the preview just leaves them out). */
    unreadable: bound.unreadable ?? [],
  }
}

/**
 * One user turn: stream the model, run whatever tools it calls, feed results back, repeat
 * until it stops calling tools or hits `maxSteps` (the last step is forced to answer).
 *
 * Setup problems (no provider/model/key) throw before anything is yielded. Everything after
 * that — provider errors, aborts, tool failures, empty answers — is reported as events,
 * always ending in `done` with history that is safe to send back next turn.
 */
export async function* runAgent(opts: RunOptions): AsyncGenerator<AgentEvent> {
  // A subagent spends its parent's budget (the parent's counter sees its requests), less the reserve
  // kept for the parent's answer: its view closes early enough for its own summary (#328).
  if (opts.role === "subagent") return yield* runTurn(opts, activeBudget()?.forChild())
  if (opts.maxRequests === undefined) return yield* runTurn(opts)
  // The caller's number as it is: raising a cap of 1 or 2 would pass it. Anything else is a setup
  // error, thrown before any request: NaN (`Number(process.env.X)` unset) would silently mean no cap.
  if (!Number.isInteger(opts.maxRequests) || opts.maxRequests < MIN_REQUEST_BUDGET) throw new Error(`maxRequests phải là số nguyên từ ${MIN_REQUEST_BUDGET} trở lên (nhận ${opts.maxRequests}).`)
  const budget = new RequestBudget(opts.maxRequests)
  try {
    yield* runTurn(opts, budget)
  } finally {
    budget.dispose()
  }
}

async function* runTurn(opts: RunOptions, budget?: TurnBudget): AsyncGenerator<AgentEvent> {
  const sessionId = opts.sessionId ?? ""
  const role = opts.role ?? "main"
  // Subagents started during this turn run with its prompt profile (#328): the manager reads it here.
  if (role !== "subagent") opts.registry.turnProfile = opts.profile
  // The profile and the constraints first: a source that failed to read holds the turn (TurnHeldError)
  // before the model is resolved and before any hook runs, so a retry after the user chooses does not
  // run the hooks twice. Read once per turn: the stop gate's reruns reuse this turn's system part.
  const bound = await bindTurn({ role, constraints: opts.constraints, waive: opts.waive })
  // Fail fast on setup problems before any hook side effects run.
  const target0 = opts.target ?? (await resolveTarget())
  opts = { ...opts, target: target0 }
  // Never cut the constraints to fit: a model too small for them whole gets no request.
  checkFits(bound, role, target0)
  // After the binding, so a held turn masks and says nothing. The turn already running when an item is
  // deleted is left as it is: every request of this turn (stop gate reruns included) uses this one view.
  if (opts.redaction) {
    const masked = await redactHistory(opts.history ?? [], opts.redaction)
    if (masked.record.length > 0 || masked.temporary) {
      yield { type: "memory-redaction", kept: masked.kept, record: masked.record, temporary: masked.temporary }
    }
    opts = { ...opts, history: masked.sent }
  }
  // The auto-mode classifier reads the user's words (or, for a subagent, its task as the main
  // agent's words), never the answers.
  opts.registry.gate?.auto?.log.turn(opts.input, { agent: opts.role === "subagent" ? opts.registry.origin : undefined, note: NOTICE_NOTE })

  // user-prompt hooks: may block the turn or add context for it.
  const extras: TurnExtras = {}
  if (opts.hooks) {
    const hooked = await opts.hooks.emit({ type: "user-prompt", sessionId, prompt: opts.input })
    for (const error of hooked.errors) yield { type: "notice", text: error }
    if (hooked.block) {
      yield { type: "notice", text: `Lượt này bị chặn: ${hooked.block}` }
      yield { type: "done", messages: [], outcome: "completed" }
      return
    }
    extras.hookContext = hooked.context
  }
  // Memory relevant to this message (active items only; the provider filters pending ones).
  const recalled = (await opts.memory?.recall?.(opts.input, { sessionId, history: opts.history ?? [], tier: tierOf(target0.provider.models[target0.model]?.limit?.context), cards: opts.cardOutcomes }).catch(() => []))?.slice(0, MEMORY_RECALL_MAX_ITEMS) ?? []
  if (recalled.length > 0) {
    extras.recalled = cap(recalled.map((m) => `- ${m.text}`).join("\n"), MEMORY_RECALL_MAX_CHARS)
    // Never invisible (the lesson from Cursor's memories): say what was used.
    yield { type: "notice", text: `Dùng ${recalled.length} memory: ${recalled.map((m) => m.title ?? m.text.slice(0, 40)).join(", ")}` }
  }

  const config = await loadConfig()
  // The main agent's effort is the level saved for its model; a subagent's is resolved by its manager.
  if (opts.role !== "subagent" && opts.effort === undefined) {
    const saved = savedEffort(config, target0)
    if (saved) opts = { ...opts, effort: saved }
  }
  const finance = opts.financePolicy?.enabled ? new FinancePolicyState({...opts.financePolicy,auditContext:opts.financePolicy.auditContext ?? opts.toolAuditContext}, opts.input) : undefined
  const commonLocalRejections: Record<string,unknown>[] = []
  opts = {...opts, financeState: finance}
  const prepared = await prepare(opts, bound, extras)
  const { target, tools, built, plan, assembled, supportsTools } = prepared
  const configured = config.maxSteps
  const maxSteps = opts.maxSteps ?? (Number.isInteger(configured) && configured! >= 2 ? configured! : DEFAULT_MAX_STEPS)
  if (!supportsTools && opts.registry.list().length > 0) {
    yield { type: "notice", text: "Model này không hỗ trợ tool; trả lời không dùng tool." }
  }
  // Tell the user once whenever deferral or the hidden tools change. Keyed on every
  // deferrable tool, not on those still unloaded: loading tools must not repeat the notice.
  // Deferring only the default local tools is the normal state and stays silent (/tools shows it).
  const deferrable = built?.deferring === true ? opts.registry.list().filter((d) => d.deferrable).map((d) => d.name) : []
  const hiddenKey = JSON.stringify([built?.hidden ?? [], deferrable.length])
  if (hiddenKey !== opts.registry.lastHiddenNotice) {
    opts.registry.lastHiddenNotice = hiddenKey
    if (deferrable.length > 0) {
      // Built-in tools (charts, web, watchlist…) are deferrable too, but they are not MCP.
      const groups = deferredByServer(opts.registry, deferrable)
      const parts = [
        ...groups.filter((g) => g.server !== LOCAL_SOURCE).map((g) => `${g.tools.length} MCP của ${g.server}`),
        ...groups.filter((g) => g.server === LOCAL_SOURCE).map((g) => `${g.tools.length} tool có sẵn`),
      ]
      yield {
        type: "notice",
        text: `Đang hoãn ${deferrable.length} tool (${parts.join(", ")}); model tự nạp bằng tool_search khi cần. Đổi trong /config.`,
      }
    }
    if (built && built.hidden.length > 0) {
      const parts = built.hidden.map((h) => `${h.count} tool của ${h.source.replace(/^mcp:/, "")}`).join(", ")
      yield {
        type: "notice",
        text: `Model chỉ nhận tối đa ${built.names.length} tool mỗi lần; đang ẩn ${parts}. Lọc bằng "enabledTools"/"disabledTools" trong cấu hình MCP hoặc tắt bớt server (/mcp).`,
      }
    }
  }

  const user = userMessage(opts.input, assembled.reminders, opts.images, opts.attachments)
  // A vision model's screenshots stay in history; a model without vision gets placeholders.
  const notices = new RetryNotices()
  // A request that streams nothing for a long time is stalled, not slow: cut it (LLM_STALL_MS).
  const stall = new AbortController()
  let stalled = false
  const stallMs = opts.stallMs ?? stallWindow()
  const abortSignal = opts.signal ? AbortSignal.any([opts.signal, stall.signal]) : stall.signal
  const onStall = () => {
    stalled = true
    stall.abort()
  }
  // Past turns are sent with answers after their tool results (loop/history-shape.ts).
  const { system, request, model, providerOptions } = requestFor(prepared, [...answerAfterTools(opts.history), user], {...notices.options, ...opts.providerRetry})
  let summarized = false
  /** The summary was forced by the request budget, not the step cap. */
  let budgetClosed = false
  /** Tool results pruned mid-turn (undefined: not near the threshold). */
  let midTurnPruned: number | undefined
  /** Tokens the mid-turn prune keeps out of the last request; the history still holds them. */
  let midTurnSaved = 0
  const nudge = nudgeAfterTools(target)
  // Visible tools at the current step; deferred tools join once loaded (tool search).
  // The turn's user message: what this turn preloads takes its place in the tool order there.
  const turnStart = request.length - 1
  /** Requests go to OpenRouter's Messages API: the step's served-by comes from the response header. */
  const onOpenRouter = isOpenRouterHost(sdkOf(target.provider, target.model).baseURL) && sdkOf(target.provider, target.model).npm === "@ai-sdk/anthropic"
  /** Under native deferral, the tools declared with defer_loading (what a tool_reference may name). */
  const nativeSet = new Set(built?.native ? built.deferred : [])
  let active = built && plan ? sendOrder(built, plan, request, turnStart) : undefined
  /** What the step being sent declares to the model (step-usage reports it). */
  let sent: string[] | undefined
  let loaded = loadedTools(request)
  // Steps used by earlier runs of this turn: a recovery run counts from 0 again, but the step
  // cap (and its forced summary) is for the whole turn.
  let stepsUsed = 0

  /** One streamText run over `base`; `rescue` is a nudge (never stored) on its first step. */
  const run = (base: ModelMessage[], rescue?: Rescue) =>
    streamText({
      model,
      instructions: system,
      messages: base,
      tools,
      // OpenRouter's dotted Claude ids are unknown to the Anthropic SDK: without a limit it warns and assumes 128k.
      ...(onOpenRouter ? { maxOutputTokens: target.provider.models[target.model]?.limit?.output ?? 32_000 } : {}),
      // A step that answers and closes the todo list ends the turn: no request after it.
      stopWhen: [isStepCount(Math.max(1, maxSteps - stepsUsed)), answeredAndClosedTodos, () => budgetClosed, ...(opts.finalTool ? [hasToolCall(opts.finalTool)] : [])],
      // Every step exposes what the conversation has loaded so far, so a tool found by
      // tool_search is callable at the very next step.
      // Last allowed step: keep tools declared (some providers reject tool history otherwise)
      // but forbid calling them, so the turn always ends with an answer.
      // Message overrides carry forward to later steps, so every step rebuilds its messages from
      // the request plus what the model and tools produced: a nudge stays a one-step addition.
      prepareStep: ({ stepNumber, steps, initialMessages, responseMessages }) => {
        const rescueNow = stepNumber === 0 ? rescue : undefined
        if (!tools) {
          sent = []
          return rescueNow ? { messages: withNudge([...initialMessages, ...responseMessages], rescueNow.nudge) } : undefined
        }
        // Clean before sendOrder reads them: the model never sees the SDK's raw error strings.
        let messages = cleanToolErrors([...initialMessages, ...responseMessages])
        // Near the threshold mid-turn: prune old tool results, and keep doing so for the rest of
        // the turn (switching back would grow past it again and break the provider's cache).
        if (midTurnPruned === undefined && opts.compactAt !== undefined && stepSize(steps.at(-1)?.usage, messages) >= opts.compactAt) midTurnPruned = 0
        if (midTurnPruned !== undefined) {
          const tools = pruneToolResults(messages)
          const files = pruneAttachments(tools.messages, 0)
          midTurnPruned = Math.max(midTurnPruned, tools.pruned + files.pruned)
          midTurnSaved = Math.max(0, tokensOf(messages) - tokensOf(files.messages))
          messages = files.messages
        }
        // This step's new tool results as tool_reference blocks too; the earlier ones already are (requestFor).
        if (built?.native) messages = nativeToolResults(messages, nativeSet)
        active = built && plan ? sendOrder(built, plan, messages, turnStart) : undefined
        sent = active ?? Object.keys(tools)
        loaded = loadedTools(messages)
        const failures = turnFailures(messages)
        const stopped = failures.streak >= (opts.failureThresholds?.stop ?? FAILURE_STREAK_STOP)
        // A run that must end in its final tool ends there: with tools off it could not.
        const finalNow = stopped && !!opts.finalTool && registryHas(built, opts.finalTool)
        if (stepsUsed + stepNumber < maxSteps - 1 && !finalNow && !budget?.closing) {
          const afterTool = messages.at(-1)?.role === "tool"
          // A route that rejects user words after tool results (nudgeAfterTools) gets the
          // rescue without its text: tools off still makes the model answer.
          const base = rescueNow ? (afterTool && !nudge ? undefined : rescueNow.nudge) : nudge && afterTool ? stepNudge(messages, opts.disabled) : undefined
          // One tail: the rescue or tool nudge, then what the failures add (same routes only).
          // The gap rescue already names the failed sources: their reminder would say it twice.
          const gapRescue = !!rescueNow?.nudge.startsWith(GAPS_RESCUE_START)
          const added =
            nudge && afterTool
              ? stopped
                ? FAILURE_STREAK_FINAL
                : opts.disabled?.has("failure-nudge")
                  ? undefined
                  : failureNudge(gapRescue ? { gaps: [], streak: failures.streak } : failures, opts.failureThresholds?.nudge)
              : undefined
          // Numbers typed into an arithmetic command that nothing read holds (loop/operands.ts): a
          // one-step note, on the same routes as the other nudges. The command already ran.
          // `messages` holds no nudge of an earlier step (rebuilt above), so the note's own numbers never count as read.
          const operands = nudge && afterTool && !opts.disabled?.has("operand-note") ? untracedOperands(messages, isArithmetic, [bound.profile, bound.constraints, assembled.context].filter(Boolean).join("\n")) : []
          const tail = [base, added, operands.length > 0 ? operandNote(operands) : undefined].filter(Boolean).join("\n") || undefined
          if (stopped) opts.onFailurePolicy?.({ action: "stop", streak: failures.streak, step: stepsUsed + stepNumber })
          else if (added && failures.streak === (opts.failureThresholds?.nudge ?? FAILURE_STREAK_NUDGE)) opts.onFailurePolicy?.({ action: "nudge", streak: failures.streak, step: stepsUsed + stepNumber })
          const choice = stopped || rescueNow?.toolChoice === "none" || (rescueNow && !tail) ? { toolChoice: "none" as const } : {}
          return { ...(active ? { activeTools: active, toolOrder: active } : {}), ...choice, messages: tail ? withNudge(messages, tail) : messages }
        }
        if (opts.finalTool && registryHas(built, opts.finalTool)) {
          const prompt = opts.finalPrompt ?? SUMMARY_PROMPT
          sent = [opts.finalTool]
          return { toolChoice: { type: "tool", toolName: opts.finalTool }, activeTools: [opts.finalTool], messages: withNudge(messages, prompt) }
        }
        summarized = true
        if (budget?.closing) budgetClosed = true
        return { toolChoice: "none", ...(active ? { activeTools: active, toolOrder: active } : {}), messages: withNudge(messages, SUMMARY_PROMPT) }
      },
      experimental_repairToolCall: async ({ toolCall, error }) => {
        if(!finance && opts.groundedFinancial && InvalidToolInputError.isInstance(error)) {
          const context=opts.toolAuditContext?.() ?? {}
          commonLocalRejections.push({event:"financial_local_rejection",sdk_call_id:toolCall.toolCallId,code:"invalid_tool_input",tool:error.toolName,rawInput:error.toolInput,reason:error.message,origin_sdk_call_id:toolCall.toolCallId,origin_provider_request_index:context.provider_request_index,origin_memory_session:context.memory_session,origin_memory_turn:context.memory_turn,origin_native_session_id:context.native_session_id})
        }
        if(finance && InvalidToolInputError.isInstance(error)) {
          finance.noteLocalRejection(toolCall.toolCallId,{code:"invalid_tool_input",tool:error.toolName,rawInput:error.toolInput})
          const def=opts.registry.get(error.toolName)
          if(def){let args:unknown=error.toolInput;try{args=JSON.parse(error.toolInput)}catch{};finance.failed(def,args,Object.assign(new Error(error.message),{code:"invalid_argument",retryable_with_corrected_arguments:true}),toolCall.toolCallId)}
        }
        return repairCall(opts.registry,built,active,loaded,toolCall,error)
      },
      abortSignal,
      providerOptions,
      // The model is wrapped with retry.ts (by kind of failure, shown to the user, Esc
      // cancels the wait); the SDK's blind retry would repeat a daily-quota 429.
      maxRetries: 0,
      onError: () => {}, // errors are read from the stream
    })

  /** The whole turn: text and usage summed over its runs. */
  const outcome: Outcome = { text: "", aborted: false, steps: 0, progress: [] }
  /** Response messages kept so far (a recovered run's broken final step is dropped). */
  let kept: ModelMessage[] = []
  const recoveries: RecoveryKind[] = []
  /** Runs sent again after the connection dropped mid-stream. */
  let resumes = 0
  let rescue: Rescue | undefined
  // The request whose usage measures the context (the last run).
  let measured: { steps: PromiseLike<{ usage: LanguageModelUsage }[]> } | undefined
  let messages: ModelMessage[] | undefined
  /** The stop gate gave up: the turn ends without an answer. */
  let unanswered = false
  let financialCorrectionUsed = false
  /** The answer is the harness's own, naming the missing data (loop/failures.ts gapsAnswer). */
  let fallback = false
  /** Markup taken out this turn, streamed or stored (loop/markup.ts). */
  const markupTags = opts.disabled?.has("strip-markup") ? undefined : new Set<string>()

  const emittedFinanceOrigins = new Set<string>()
  for (;;) {
    const base = [...request, ...kept]
    const result = run(base, rescue)
    const last: Outcome = { text: "", aborted: false, steps: 0, progress: [], bufferText: !!finance?.options.machineResponse, ...(markupTags ? { markup: markupTags } : {}) }
    yield* relay(result, opts.registry, opts.signal, last, notices, { ms: stallMs, onStall }, prepared.images, () => sent, onOpenRouter ? () => servedByOpenRouter(prepared.conversation) : undefined)
    for(const rejection of commonLocalRejections.splice(0)) yield {type:"notice",text:JSON.stringify(rejection)}
    if(finance) {
      for(const [event,rows] of [["financial_call_audit",finance.callAudit],["financial_local_rejection",finance.localRejections]] as const) {
        for(const row of rows.values()) {
          const sdk_call_id=row.origin_sdk_call_id
          const origin={origin_provider_request_index:row.origin_provider_request_index,origin_sdk_call_id:row.origin_sdk_call_id,origin_memory_session:row.origin_memory_session,origin_memory_turn:row.origin_memory_turn,origin_native_session_id:row.origin_native_session_id}
          const identity=JSON.stringify([event,origin])
          const replay=emittedFinanceOrigins.has(identity)
          yield {type:"notice",text:JSON.stringify({event,sdk_call_id,...row,...(replay?{replay_of:origin}:{})})}
          emittedFinanceOrigins.add(identity)
        }
      }
    }
    stepsUsed += last.steps
    outcome.text += last.text
    outcome.steps += last.steps
    outcome.reasoned ||= last.reasoned
    outcome.rawFinish = last.rawFinish
    outcome.finishMessage = last.finishMessage
    if (last.usage) outcome.usage = { input: (outcome.usage?.input ?? 0) + last.usage.input, output: (outcome.usage?.output ?? 0) + last.usage.output }
    outcome.aborted = last.aborted
    outcome.failure = last.failure
    if (stalled) {
      outcome.aborted = false
      outcome.failure = new Error(stallMessage(stallMs))
    }
    outcome.progress = [...kept, ...last.progress]
    // The connection dropped mid-stream (retry.ts: network; the request itself is retried by
    // retryMiddleware, but a stream that broke after it began is not): what completed stays, so a
    // tool that ran is not run again, and the run goes on from there. Before, the turn failed
    // with "Lỗi 200" after ten tool calls (18/12, gpt-6-luna; 03/12, a subagent).
    // Not past the turn's caps: run() always sends at least one request.
    const room = stepsUsed < maxSteps && !(budget && budget.remaining() <= 0)
    if (outcome.failure && !outcome.aborted && !stalled && room && resumes < STREAM_RESUMES && classifyFailure(outcome.failure).kind === "network") {
      resumes++
      const open = last.openStepAt === undefined ? [] : last.progress.slice(last.openStepAt)
      // A step cut while it wrote its answer is dropped, on screen too, and written again; a step
      // that called tools keeps its calls (one left without a result is closed as interrupted).
      const answerOnly = open.length > 0 && open.every((m) => m.role === "assistant" && !callsTools(m))
      const done = answerOnly ? last.progress.slice(0, last.openStepAt) : last.progress
      kept = closeDanglingToolCalls([...kept, ...done], STREAM_CUT).messages
      if (answerOnly) {
        yield { type: "retract", steps: 0 }
        const cut = open.map(assistantText).join("")
        if (outcome.text.endsWith(cut)) outcome.text = outcome.text.slice(0, outcome.text.length - cut.length)
      }
      const delayMs = backoff(resumes)
      yield { type: "retry", attempt: resumes, max: STREAM_RESUMES, delayMs, until: Date.now() + sleptMs(delayMs), label: classifyFailure(outcome.failure).label }
      try {
        await abortableSleep(delayMs, opts.signal)
      } catch {
        outcome.aborted = true
        outcome.progress = kept
        break
      }
      outcome.failure = undefined
      continue
    }
    if (outcome.aborted || outcome.failure) break
    let response: ModelMessage[]
    try {
      response = cleanToolErrors(await result.responseMessages)
    } catch (error) {
      outcome.failure = error
      break
    }
    measured = result

    if (finance) {
      const candidate=last.stepText ?? ""
      const issues=finance.issues(candidate, opts.registry.list())
      const corrections=finance.correctionTools()
      if ((issues.length || corrections.length) && !financialCorrectionUsed && stepsUsed < maxSteps - 1) {
        financialCorrectionUsed=true
        kept=[...kept,...dropFinalText(response)]
        // No acquisition keyed on benchmark tokens. Only actual failed intent or caller contract.
        if(corrections.length) finance.beginCorrection(); else finance.beginOutputCorrection()
        rescue={nudge:["Correct the actual failed arguments without changing source/entity/period/metric, or correct the caller's output contract. Do not replay successful tools.",...issues].join("\n"),toolChoice:corrections.length ? "auto" : "none"}
        yield {type:"notice",text:JSON.stringify({event:"financial_rejected_final",raw_final:candidate,issues,correction_tools:corrections})}
        continue
      }
      if(issues.length) {
        yield {type:"notice",text:JSON.stringify({event:"financial_contract_invalid",raw_final:candidate,issues})}
        // The bounded correction is exhausted. Retain the rejected candidate only
        // in diagnostic telemetry, never in accepted text/history or as a claim.
        unanswered=true
        messages=[...kept,...dropFinalText(response),{role:"assistant",content:"(không có câu trả lời đáp ứng hợp đồng đã yêu cầu)"}]
        break
      }
    }

    // Only a turn where no data tool ran is checked: the sources are the conversation itself.
    const dataInTurn = ranDataTool([...kept, ...response])
    const failures = turnFailures([user, ...kept, ...response])
    const sources = dataInTurn || opts.disabled?.has("gate-unfetched") ? undefined : figureSources([...opts.history, user])
    const unfetched = sources === undefined ? 0 : unfetchedFigures(last.stepText ?? "", `${assembled.context ?? ""}\n${sources}`).length
    // A run with a final tool is judged by its caller (the subagent manager forces the tool).
    const verdict: Verdict = opts.finalTool
      ? { action: "accept" }
      : judgeStop(
          {
            text: last.stepText ?? "",
            userText: visibleUserText(user),
            toolNames: last.stepTools ?? [],
            finish: last.finish,
            rawFinish: last.rawFinish,
            reasoned: last.reasoned,
            afterTools: [...base, ...response].findLast((m) => m.role !== "assistant")?.role === "tool",
            toolsInTurn: [...kept, ...response].some((m) => m.role === "tool"),
            dataInTurn,
            gaps: failures.gaps,
            usableData: failures.usable,
            fetchedData: failures.fetched,
            errored: failures.errored,
            unfetched,
          },
          recoveries,
          opts.disabled,
        )
    // No step left for another run: the cap's summary step had the last word.
    const capped = stepsUsed >= maxSteps || (!!budget && budget.remaining() <= 0)
    const continuing = recoveries.at(-1) === "length"
    // Capped, a step with text is the turn's last word (the summary may well say what is missing).
    // An echo is never the answer, capped or not.
    const echo = verdict.action === "continue" && (verdict.kind === "question-echo" || verdict.kind === "nudge-echo")
    if (verdict.action === "accept" || (verdict.action === "continue" && !echo && capped && !isEmptyAnswer(last.stepText ?? ""))) {
      messages = continuing ? continueAnswer(kept, response) : [...kept, ...response]
      // Out of recoveries, the answer stands: the user still hears that nothing backs its figures.
      if (!opts.finalTool && !continuing && isUnfetched({ unfetched })) yield { type: "notice", text: "Câu trả lời ghi số liệu kèm nguồn nhưng lượt này không có tool nào chạy: các số đó chưa được kiểm chứng." }
      break
    }
    if (verdict.action === "continue" && !capped) {
      recoveries.push(verdict.kind)
      // A cut answer stays and the rest is joined onto it; any other broken step is dropped.
      kept = verdict.kind === "length" ? (continuing ? continueAnswer(kept, response) : [...kept, ...response]) : [...kept, ...dropFinalText(response)]
      rescue = { nudge: verdict.nudge, toolChoice: verdict.toolChoice }
      // 13/11 eval m3: the screen showed the dropped answer and then the new one.
      if (verdict.kind !== "length") yield { type: "retract", steps: droppedRequests(response, last.steps) }
      yield { type: "notice", text: `${RESCUE_NOTICE[verdict.kind]} Đã nhắc model trả lời tiếp (${recoveries.length}/${Math.max(MAX_RECOVERIES, recoveries.length)}).` }
      continue
    }
    // Gave up: say why, and keep a placeholder so the session file shows what happened.
    unanswered = true
    if (verdict.kind === "question-echo" || verdict.kind === "nudge-echo") yield { type: "retract", steps: droppedRequests(response, last.steps) }
    // Every data call failed or errored and the model wrote nothing, or only an echoed instruction
    // (#414): the harness says what is missing, no figure.
    // Not on a machine-response run (finance): its answer has a contract of its own.
    const failed = noDataFrom({ gaps: failures.gaps, errored: failures.errored, fetchedData: failures.fetched, usableData: failures.usable })
    if ((verdict.kind === "empty" || verdict.kind === "nudge-echo") && !finance && failed) {
      const text = gapsAnswer(failed.gaps, failed.errored)
      yield { type: "text-delta", text }
      const what = verdict.kind === "nudge-echo" ? "Model chỉ chép lại lời nhắc của harness" : "Model không viết được câu trả lời"
      yield { type: "notice", text: `${what} khi không lấy được dữ liệu; câu trên do OpenTrading tự ghi phần còn thiếu.` }
      fallback = true
      messages = [...kept, ...dropFinalText(response), { role: "assistant", content: text }]
      break
    }
    const why = emptyReason(outcome)
    const reason = why ? ` Lý do từ provider: ${why}.` : ""
    const usedTools = [...kept, ...response].some((m) => m.role === "tool")
    yield {
      type: "notice",
      text: verdict.kind === "question-echo"
        ? "Model chỉ lặp lại câu hỏi và chưa trả lời. Kết quả tool ở phía trên; thử hỏi lại hoặc đổi model."
        : verdict.kind === "nudge-echo"
        ? `Model chỉ chép lại lời nhắc của harness và chưa trả lời.${usedTools ? " Kết quả tool ở phía trên; thử" : " Thử"} hỏi lại hoặc đổi model.`
        : usedTools
        ? `Model không trả lời sau khi gọi tool (câu trả lời rỗng).${reason} Kết quả tool ở phía trên; thử hỏi lại hoặc đổi model.`
        : `Model trả về câu trả lời rỗng.${reason} Thử hỏi lại hoặc đổi model.`,
    }
    messages = [...kept, ...dropFinalText(response), { role: "assistant", content: `(không có câu trả lời${why ? ` — ${why}` : ""})` }]
    break
  }

  if (midTurnPruned) {
    yield {
      type: "notice",
      text: `Context gần ngưỡng tự nén giữa lượt: các bước sau gửi kèm ${midTurnPruned} kết quả tool cũ đã dọn. Lượt sau sẽ nén hội thoại.`,
    }
  }

  if (messages && !outcome.aborted && !outcome.failure) {
    // Echoed todo lines and harness markup never reach history, so a later turn has nothing to
    // imitate (29/10, 13/11).
    messages = stripEchoMessages(messages, { echoes: !opts.disabled?.has("strip-echoes"), markup: !!markupTags, tags: markupTags })
    // Card blocks never reach history (spec 007); a valid one at the end of the final answer is a card.
    const carded = stripCardMessages(messages)
    messages = carded.messages
    if (carded.last && !unanswered && cardsOn(opts, tierOf(target0.provider.models[target0.model]?.limit?.context))) {
      const card = acceptCard(carded.last, { typed: typedText(opts.input).text })
      if (card) yield { type: "card", card }
    }
    // Answered with items of this turn's list still open: retire the list (never mark them done
    // for the model) and say which ones stay unconfirmed. No request is spent on it.
    let retiredTodos = 0
    if (!unanswered) {
      const retired = retireLeftTodos([...opts.history, user], messages)
      retiredTodos = retired.left.length
      messages = retired.messages
      if (retired.left.length > 0) yield { type: "notice", text: retiredNote(retired.left) }
    }
    if (budgetClosed) yield { type: "notice", text: `Gần chạm trần ${budget!.max} request của lượt; câu trả lời là bản tổng kết.` }
    else if (summarized) yield { type: "notice", text: `Đã dùng hết ${maxSteps} bước gọi tool; câu trả lời là bản tổng kết.` }
    const tokens = measured ? await lastStepTokens(measured) : undefined
    // Measured on the pruned request: add back what the history still holds, so the next
    // turn sees the real size and compacts.
    const usage =
      tokens !== undefined
        ? { contextTokens: tokens + midTurnSaved, estimated: false, total: outcome.usage }
        : { contextTokens: estimateRequest(system, [...request, ...messages], built?.tokens), estimated: true, total: outcome.usage }
    yield {
      type: "done",
      messages: [user, ...messages],
      clock: assembled.clock,
      usage,
      outcome: "completed",
      ...(recoveries.length > 0 ? { recoveries: recoveries.map((kind, i) => ({ kind, attempt: i + 1 })) } : {}),
      ...(unanswered ? { unanswered } : {}),
      ...(fallback ? { fallback } : {}),
      ...(retiredTodos > 0 ? { retiredTodos } : {}),
      ...dataGaps([user, ...messages]),
      ...ungrounded(opts.history, user, messages, assembled.context),
      ...(markupTags?.size ? { markup: [...markupTags] } : {}),
    }
    if (opts.hooks) void opts.hooks.emit({ type: "turn-end", sessionId, messages: [user, ...messages] })
    return
  }

  if (outcome.failure && !outcome.aborted) {
    // A model that answered in prose where the final tool was required: the caller decides.
    const kind = stalled ? "stall" : ToolChoiceViolationError.isInstance(outcome.failure) ? "tool-choice" : classifyFailure(outcome.failure).kind
    yield { type: "error", message: describeError(outcome.failure), kind }
  }
  // Aborted or failed mid-turn: keep the steps whose tools already ran (closeDanglingToolCalls
  // closes any call left without a result, so providers still accept the history), then the
  // partial text. The user message keeps its reminders, so the clock it carried still counts
  // as sent.
  const text = outcome.text && stripCardBlocks(markupTags ? stripMarkup(outcome.text).text : outcome.text).text
  // A stopped or failed turn has no card, and its card blocks never reach history either (spec 007).
  const cut = closeDanglingToolCalls(outcome.progress, "Tool interrupted because the turn was stopped midway.").messages
  const progress = stripCardMessages(markupTags ? stripEchoMessages(cut, { echoes: false }) : cut).messages
  // No square brackets: the markdown renderer read "[Đã dừng]" as a link. The closed steps
  // already carry their text, so the trailing note appears only when nothing else closes the
  // turn — a resumed session must not show a step's text twice.
  const marker = outcome.aborted ? "(đã dừng)" : "(lỗi)"
  const closing: ModelMessage[] =
    progress.length === 0 ? [{ role: "assistant", content: text || marker }] : progress.at(-1)!.role === "tool" ? [{ role: "assistant", content: marker }] : []
  yield {
    type: "done",
    messages: [user, ...progress, ...closing],
    clock: assembled.clock,
    usage: {
      contextTokens: estimateRequest(system, [...request, ...progress, ...closing], built?.tokens),
      estimated: true,
      total: outcome.usage,
    },
    outcome: outcome.aborted ? "aborted" : "failed",
    ...dataGaps([user, ...progress, ...closing]),
  }
}
