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

/** Một lệnh shell mà ngữ pháp toán học chấp nhận, cho shell mà máy này chạy (loop/operands.ts). */
const isArithmetic = (command: string) => mathOnlyCommand(command, detectShell()) || pythonComputation(command)

/** Không giới hạn: lượt kết thúc khi model ngừng gọi tool. Giới hạn là tùy chọn qua
 *  config `maxSteps` hoặc `opts.maxSteps` của nơi gọi; khi có giới hạn, bước cuối buộc phải tóm tắt. */
export const DEFAULT_MAX_STEPS = Number.POSITIVE_INFINITY

const SUMMARY_PROMPT =
  "The tool-call budget for this question is used up. Call no more tools. Write the answer from the data you have, saying which parts are missing."

/**
 * Không có stream part nào trong khoảng thời gian này: request bị treo, không phải chậm. Codex và opencode
 * cũng dùng 5 phút; part ở đây được đếm sau SDK, nên các keep-alive của provider vốn reset
 * các bộ hẹn giờ ở tầng SSE của chúng không được tính, và một model đang suy nghĩ mà không stream
 * suy nghĩ của nó thì trong lúc đó không gửi gì cả.
 */
export const LLM_STALL_MS = 300_000

/** OPENTRADING_STALL_MS khi nó là một số dương (test), nếu không thì LLM_STALL_MS. */
function stallWindow(): number {
  const ms = Number(process.env.OPENTRADING_STALL_MS)
  return Number.isFinite(ms) && ms > 0 ? ms : LLM_STALL_MS
}

/** Thông báo của một request bị treo; lượt thất bại thay vì treo mãi. */
const stallMessage = (ms: number) =>
  `Model không gửi dữ liệu trong ${Math.round(ms / 1000)}s (provider hoặc mạng treo); đã dừng lượt để báo lỗi thay vì treo. Gửi lại tin nhắn hoặc đổi model.`

/**
 * Gửi sau mỗi vòng tool result (không bao giờ được lưu): các model yếu dễ trôi về một lần gọi mỗi
 * bước và quên các quy tắc định dạng khi output của tool chất đống. Nó nằm ở tận cuối
 * request, nên phần prefix đã cache không thay đổi.
 */
export const TOOL_NUDGE =
  "<nhac_nho>\nIf you still need data, call every independent tool at once. When answering: absolute dates, one unit per column, row counts matching the text, a source for every figure.\n</nhac_nho>"

/** Số bước model kể từ lần gọi todo_write gần nhất trong request này: quá mức này, danh sách có lẽ đã lạc hậu. */
export const TODO_BEHIND_STEPS = 2

/**
 * Lời nhắc (nudge), cộng thêm các mục todo còn mở nếu có. Việc cập nhật trạng thái đi kèm vòng
 * tool call tiếp theo, và bước trả lời tự đóng danh sách (một bước, không thêm
 * request: loop/stop-gate.ts answeredAndClosedTodos). Quan sát với gemini-3.1-flash-lite (29/10):
 * một danh sách chia theo từng mã trong khi các mã được lấy trong một vòng song song thì không thể
 * giữ đúng, nên model đã đóng tất cả ở cuối.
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

/** Những gì theo sau một vòng tool result, trừ đi những gì một eval đã tắt. */
function stepNudge(messages: readonly ModelMessage[], off?: Ablations) {
  if (off?.has("tool-nudge")) return undefined
  return off?.has("todo-nudge") ? TOOL_NUDGE : toolNudge(messages)
}

/** Số bước model sau lần gọi todo_write gần nhất trong lượt này (tất cả các bước nếu không có lần nào). */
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
 * Các route mà request body đã được kiểm tra là giữ được một user message ngay sau tool result trong
 * cùng một lượt user (test/tool-nudge.test.ts). Các route khác (Mistral từ chối user-sau-tool,
 * các gateway tương thích OpenAI thì không đồng nhất) không nhận nudge. Bản thân OpenRouter nhận
 * dạng Chat Completions mà @ai-sdk/openai gửi (user sau tool); upstream mà nó route tới vẫn có thể khác.
 * Các gateway dùng lại SDK của OpenRouter trên host riêng của chúng không phải là OpenRouter: không nudge.
 */
const NUDGE_NPM = new Set(["@ai-sdk/anthropic", "@ai-sdk/google", "@ai-sdk/groq", "@ai-sdk/openai"])

export function nudgeAfterTools(target: TargetLike | undefined): boolean {
  if (!target) return false
  const info = target.provider.models[target.model]
  const npm = info?.provider?.npm ?? target.provider.npm ?? ""
  const api = info?.provider?.api ?? target.provider.api
  // @ai-sdk/openai với base URL riêng là một bên thứ ba nào đó nói giao thức Chat Completions.
  if (npm === "@openrouter/ai-sdk-provider") return isOpenRouter(api)
  return NUDGE_NPM.has(npm) && !(npm === "@ai-sdk/openai" && api)
}

export { REMINDER_TAG }

export interface RunOptions {
  /** Giá trị ghi đè và observer cho các ngưỡng lỗi, chỉ dùng cho eval. */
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
   * Thẻ gợi ý đang bật (spec 007: notebook đã được chọn và công tắc của nó đang bật). Khi đó agent chính nhận
   * hướng dẫn về thẻ và một khối thẻ hợp lệ trở thành sự kiện `card`; không bao giờ ở tier C hay cho sub-agent. Các khối
   * thẻ luôn được tách khỏi câu trả lời ở mọi lượt dù bật hay không.
   */
  cards?: boolean
  /** Các thẻ của session và trạng thái của từng thẻ, truyền cho memory để ghi chú (MemoryContext.cards). */
  cardOutcomes?: readonly CardOutcome[]
  /** Ảnh được dán vào prompt, gửi sau phần văn bản (chỉ tới các model nhận input ảnh). */
  images?: { data: string; mediaType: string }[]
  /** Các file người dùng @-nhắc tới, được đọc cho model (mentions.ts), gửi sau phần văn bản. */
  attachments?: string[]
  /** Mọi skill đã nạp (catalog + luôn bật). */
  skills: Skill[]
  /** Các skill người dùng bật bằng /skill <name>. */
  sticky?: string[]
  registry: ToolRegistry
  /** Snapshot đồng hồ thị trường gửi gần nhất trong cuộc hội thoại này; undefined = gửi nó. */
  prevClock?: ClockSnapshot
  now?: Date
  /** Cấu hình của nơi gọi đáng tin cậy; thư mục tuyệt đối chứa một bộ prompt đầy đủ, có giới hạn. */
  promptDir?: string
  /** Mặc định là live; snapshot tắt lời nhắc live-session mà không bịa ra prevClock. */
  clockPolicy?: "live" | "snapshot"
  signal?: AbortSignal
  /**
   * Một request được phép stream không có gì trong bao lâu trước khi bị cắt (mặc định LLM_STALL_MS). Một subagent
   * có đặt `subagents.idleMs` sẽ truyền giá trị đó, để giới hạn idle dài hơn không bị ngưỡng treo cắt ngắn.
   */
  stallMs?: number
  /** Ai đọc câu trả lời (prompt/assemble.ts PromptProfile); mặc định là terminal. */
  profile?: PromptProfile
  maxSteps?: number
  /**
   * Giới hạn của nơi gọi về số request tới model cho lượt này (request-budget.ts): không bao giờ vượt; vòng lặp
   * trả lời khi vẫn còn có thể. Trong lúc đó được đếm trên mọi request của tiến trình.
   */
  maxRequests?: number
  /**
   * Ngưỡng tự động compaction (contextLimits). Giữa các bước tool, một request sẽ chạm tới
   * ngưỡng này được gửi đi với các tool result cũ bị lược bớt (không thêm request, lịch sử giữ nguyên); lượt
   * tiếp theo mới compact thật sự. Undefined: không bao giờ.
   */
  compactAt?: number
  sessionId?: string
  /**
   * Id cuộc hội thoại mà các gateway nhận (OpenCode `x-opencode-session`): id riêng của một subagent
   * (conversation.ts childConversation). Không đặt: cuộc hội thoại hiện tại của tiến trình.
   */
  conversationId?: string
  hooks?: HookBus
  memory?: MemoryProvider
  /** `instructions` của các MCP server đã kết nối (McpManager.instructions). */
  serverInstructions?: () => { server: string; text: string }[]
  /** Provider và model dùng thay cho các giá trị đã cấu hình (model của một subagent). */
  target?: Target
  /** "subagent": một lần chạy con — có system prompt riêng, không có hồ sơ nhà đầu tư hay memory. */
  role?: "main" | "subagent"
  /** Chỉ dẫn riêng của một loại subagent (phần thân của định nghĩa). */
  agentPrompt?: string
  /** Mức reasoning effort; undefined = mặc định của provider. Được hạ xuống mức mà model chấp nhận. */
  effort?: Effort
  /**
   * Một tool kết thúc lượt (kết quả có cấu trúc của một subagent): gọi nó sẽ dừng vòng lặp,
   * và bước cuối được phép phải gọi nó (với `finalPrompt`) thay vì trả lời bằng văn xuôi.
   */
  finalTool?: string
  finalPrompt?: string
  /** Các tool trì hoãn (deferred) gọi được trong lượt này mà không cần tool_search (desk_run khi request đã chọn bật). */
  preload?: string[]
  /** Lời nhắc <ultradesk> (desk/keyword.ts deskReminder). */
  desk?: string
  /**
   * Các ràng buộc của người dùng (memory/binding), được đọc ở đầu mỗi lượt cho cả hai vai trò,
   * bất kể `memory` là gì. Undefined: không gửi ràng buộc nào và không ràng buộc nào có thể giữ lượt lại.
   */
  constraints?: ConstraintReader
  /** Lựa chọn của người dùng cho lượt này: chạy mà không có các nguồn đọc thất bại. Chỉ UI đặt giá trị này. */
  waive?: Waiver
  /**
   * Kiểm tra các khối memory trong lịch sử với memory.db ở đầu một lượt của agent chính: khối của
   * các mục đã xóa bị che (báo trong sự kiện memory-redaction), khối nào nó không thể bảo đảm thì bị giữ lại
   * trong phần được gửi. Undefined (sub-agent, eval): lịch sử được gửi nguyên trạng.
   */
  redaction?: RedactionCheck
  /** Những gì một eval đã tắt (ablation.ts). */
  disabled?: Ablations
}

/**
 * Độ dài nhãn tối đa được giữ. Nhãn chứa nguyên đối số của lần gọi để ctrl+o có thể hiển thị hết; hàng
 * thu gọn thì cắt theo độ rộng terminal. Giới hạn này chỉ để một heredoc hay một mảng đối số
 * khổng lồ không lấp đầy màn hình.
 */
export const LABEL_MAX = 2000

const capLabel = (text: string) => (text.length > LABEL_MAX ? `${text.slice(0, LABEL_MAX - 1)}…` : text)

export function label(registry: ToolRegistry, name: string, input: unknown) {
  const def = registry.get(name)
  if (def?.summarize) {
    try {
      return capLabel(def.summarize(input))
    } catch {
      // rơi xuống nhãn chung
    }
  }
  const args = JSON.stringify(input ?? {})
  return capLabel(`${name}(${args === "{}" ? "" : args})`)
}

function stringify(value: unknown) {
  if (typeof value === "string") return value
  // Kết quả riêng của một tool: hiển thị văn bản của nó; ảnh không bao giờ bị đổ ra UI dưới dạng base64.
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
 * Kết quả của một tool theo cách model nhìn thấy: những gì toModelOutput của bộ tool tạo ra cho một
 * ToolResult (registry.ts), văn bản thuần cho mọi thứ khác. Dùng ở những nơi không có các response
 * message của SDK (một lượt bị cắt giữa chừng vẫn giữ các tool result đã xong).
 */
function keptOutput(value: unknown, images: boolean): ToolResultPart["output"] {
  if (value && typeof value === "object" && "output" in value && typeof (value as ToolResult).output === "string") return modelOutput(value as ToolResult, images)
  return { type: "text", value: stringify(value) }
}

/** Payload biểu đồ có cấu trúc mà một tool mang theo (TUI tô màu nó); không có với các tool khác. */
function chartOf(value: unknown): ChartData | undefined {
  if (!value || typeof value !== "object" || !("chart" in value)) return undefined
  return (value as { chart?: ChartData }).chart
}

/**
 * Nudge làm lời cuối của người dùng trong request: nối vào user message mà request kết thúc bằng (hai
 * user message liên tiếp bị một số provider từ chối hoặc xử lý sai), nếu không thì tạo message mới.
 */
export function withNudge(messages: ModelMessage[], text: string): ModelMessage[] {
  const last = messages.at(-1)
  if (last?.role !== "user") return [...messages, { role: "user", content: text }]
  const parts = typeof last.content === "string" ? [{ type: "text" as const, text: last.content }] : last.content
  return [...messages.slice(0, -1), { ...last, content: [...parts, { type: "text", text }] }]
}

/** Trường `done` cho các message của một lượt, bỏ đi khi không thiếu gì. */
function ungrounded(history: readonly ModelMessage[], user: ModelMessage, messages: readonly ModelMessage[], context?: string) {
  const figures = ungroundedInTurn([...history, user], messages, context)
  return figures?.length ? { ungrounded: figures } : {}
}

function dataGaps(messages: readonly ModelMessage[]) {
  const { gaps } = turnFailures(messages)
  return gaps.length > 0 ? { dataGaps: gaps } : {}
}

/** Nudge của một lần chạy phục hồi (không bao giờ lưu) và liệu bước đầu tiên của nó có được gọi tool không. */
type Rescue = { nudge: string; toolChoice: "auto" | "none" }

/** Điều người dùng được báo khi stop gate gửi model quay lại. */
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
 * Bước cuối bị hỏng của một lần chạy được phục hồi sẽ rời khỏi lịch sử: văn bản của nó (rỗng, hoặc chỉ là các dòng todo
 * lặp lại, một bản nháp, số liệu bịa) bị bỏ, và cả message chứa nó trừ khi message đó mang tool
 * call. Bước đó có thể kết thúc bằng tool result của chính nó (một todo_write đóng lại): chúng được giữ. Câu trả lời
 * theo sau thế chỗ nó, nên hai lượt model không bao giờ nằm cạnh nhau.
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
 * Bao nhiêu request model cuối của một lần chạy bị mất văn bản trong dropFinalText, để UI gỡ bấy nhiêu khỏi
 * màn hình: 2 khi request cuối không viết message nào (`requests` có đếm nó, các message thì
 * không), nên văn bản bị bỏ là văn bản viết cạnh các tool call của request trước đó.
 */
/** Số lần chạy được gửi lại sau khi stream đứt giữa chừng, mỗi lượt (một provider cứ rớt liên tục sẽ làm lượt thất bại). */
export const STREAM_RESUMES = 2
/** Kết quả của một lần gọi bị cắt do mất kết nối: model có thể gọi lại nó. */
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

/** Một câu trả lời bị cắt và phần tiếp nối của nó trở thành một assistant message (nudge ở giữa không được giữ). */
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

/** Thẻ trong lượt này: đã bật, là agent chính, có notebook, model trên tier C (design-v5 §6). */
const cardsOn = (opts: { cards?: boolean; role?: string; memory?: unknown }, tier: Tier) =>
  !!opts.cards && opts.role !== "subagent" && !!opts.memory && tier !== "C"

/**
 * Loại bỏ các dòng trạng thái todo lặp lại và markup của harness khỏi mọi văn bản của assistant (stop-gate.ts
 * stripEchoes). `echoes`/`markup` là false thì giữ loại đó; `tags` thu thập markup đã bị loại bỏ.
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
 * Đặt user context theo từng request vào trước user message đầu tiên thay vì thêm một
 * message riêng: hai user message liên tiếp bị một số provider từ chối hoặc xử lý sai.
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
 * User message như được lưu trong lịch sử: khối reminder tùy chọn, những gì người dùng gõ, các
 * file @-đính kèm, rồi đến ảnh (thứ tự của Claude Code: văn bản trước; các nhãn `[Image #N]`
 * trỏ tới chúng).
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
 * Văn bản hiển thị của một user message, không có các khối reminder hay file đính kèm (cho các UI
 * dựng lại transcript, và bộ phân loại auto mode: nội dung của một file không phải là của người dùng).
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
 * Phần thân của khối `<id>` cuối cùng được gửi bên trong một reminder, hoặc undefined. Các reminder chỉ được
 * gửi khi chúng thay đổi (`<quyen_tep>`) so sánh với nó.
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
 * Các lần gọi mà SDK không parse được. Một tên ngắn từ <tool_hoan> (`vn_quote_history`,
 * `server/tool`) khớp với đúng một tool đang hoạt động sẽ được viết lại thành tên đầy đủ. Một tool deferred
 * mà model gọi trước khi nạp thì không chạy được ở bước này (AI SDK 7 parse một lần gọi đã sửa
 * theo các tool đang hoạt động của bước), nhưng chính lần gọi đó sẽ nạp nó: lỗi nói rõ điều này,
 * kèm các tham số của nó, và model gọi lại thay vì tốn một bước tool_search.
 * `null` = giữ lỗi riêng của SDK.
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
  // Một tool mà #278 đã gộp vào tool khác (một cuộc hội thoại được tiếp tục, một model chép lại lịch sử của nó): lần gọi
  // chạy như tool mới với action/kind mà tool cũ đại diện. Nếu là deferred, nó được nạp như mọi
  // tool deferred bên dưới, lỗi nêu tên trường cần truyền.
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
    // Đã nạp rồi mà vẫn chưa hoạt động: bị giới hạn theo từng request cắt bỏ. Nói "đã nạp,
    // gọi lại" ở đây sẽ gây vòng lặp.
    if (loaded.includes(name)) {
      throw new Error(
        `Tool ${name} is loaded but could not be sent with this step: the cap of ${MAX_TOOLS_PER_REQUEST} tools per model call is reached. Answer with the tools you have.`,
      )
    }
    const def = registry.get(name)
    // Dòng đầu tiên nạp nó (loadedTools đọc dòng này), kể cả khi model dùng tên ngắn.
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
  /** Số request tới model đã bắt đầu tới giờ trong lượt này (tool call mang theo bước đã tạo ra chúng). */
  steps: number
  /** Số token tính phí cộng dồn qua các bước có báo usage; undefined = không bước nào báo. */
  usage?: { input: number; output: number }
  /** Bước cuối kết thúc thế nào, theo lời provider (STOP, UNEXPECTED_TOOL_CALL…). */
  rawFinish?: string
  /** Ghi chú của provider về cách kết thúc đó (finishMessage của Gemini), đã cắt ngắn. */
  finishMessage?: string
  /** Model đã stream phần reasoning (suy nghĩ) trong lần chạy này. */
  reasoned?: boolean
  /** Văn bản và tool call của bước đang chạy hoặc vừa xong gần nhất (stop gate đọc bước cuối cùng). */
  stepText?: string
  stepTools?: string[]
  /** Lý do kết thúc thống nhất của SDK cho bước cuối (stop, length…). */
  finish?: string
  /** Các bước đã hoàn thành của lượt này (lần gọi của assistant + tool result của chúng), dành cho các lượt bị hủy. */
  bufferText?: boolean
  progress: ModelMessage[]
  /** Vị trí trong `progress` nơi bước bị cắt trước khi kết thúc bắt đầu (một lần chạy thất bại giữa bước). */
  openStepAt?: number
  /** Markup của harness bị lấy ra khỏi văn bản đã stream (loop/markup.ts); undefined = hiển thị đúng như đã viết. */
  markup?: Set<string>
}

/**
 * Lý do một lần chạy kết thúc mà không có văn bản, dựa trên những gì provider báo, hoặc undefined khi nó chỉ đơn giản là
 * dừng lại. Trước đây một câu trả lời rỗng chỉ là "(không có câu trả lời)": không có gì phân biệt được một
 * Gemini UNEXPECTED_TOOL_CALL với một phản hồi chỉ toàn suy nghĩ.
 */
export function emptyReason(outcome: Pick<Outcome, "rawFinish" | "finishMessage" | "reasoned">): string | undefined {
  const raw = outcome.rawFinish && !/^stop$/i.test(outcome.rawFinish) ? outcome.rawFinish : undefined
  const parts = [raw, outcome.finishMessage, !raw && outcome.reasoned ? "chỉ có phần suy luận, không có câu trả lời" : undefined].filter(Boolean)
  return parts.length > 0 ? parts.join(" — ") : undefined
}

/** Chuyển tiếp một lần chạy streamText thành các AgentEvent và báo lại những gì đã xảy ra. */
/** Các thông báo retry phát sinh bên trong request của SDK, được chuyển tiếp xen giữa các stream part. */
class RetryNotices {
  private queue: RetryNotice[] = []
  private wake: (() => void) | undefined
  readonly options: RetryOptions = { onRetry: (notice) => this.push(notice) }
  push(notice: RetryNotice) {
    this.queue.push(notice)
    this.wake?.()
  }
  /** Resolve ngay khi có một thông báo đang chờ. */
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
  /** Ảnh trong tool result tới được model (Prepared.images), như trong bộ tool. */
  images = false,
  /** Các tool mà request của bước hiện tại đã gửi, theo thứ tự (sendOrder), dùng cho step-usage. */
  sentTools?: () => string[] | undefined,
  /** Provider mà một request OpenRouter được route tới, khi metadata của SDK không nói rõ. */
  servedBy?: () => string | undefined,
): AsyncGenerator<AgentEvent> {
  const started = new Map<string, number>()
  // Các bước đã hoàn thành của lượt tới thời điểm này, được giữ lại để một lần hủy hay thất bại vẫn giữ được công việc mà tool
  // đã chạy xong (closeDanglingToolCalls vá các lần gọi bị bỏ lại không có kết quả). Chúng được
  // lưu giống như các response message của chính SDK: tool result đi qua cùng
  // quá trình chuyển đổi như bộ tool (văn bản, ảnh chỉ dành cho model nhìn được ảnh, không bao giờ có
  // payload biểu đồ), lỗi được làm sạch, metadata của provider (thought signature của Gemini) được giữ.
  let stepText = ""
  /** Một bước đã bắt đầu mà chưa kết thúc: thứ mà một lần thất bại đẩy ra là phần của bước đó. */
  let stepOpen = false
  // Markup không bao giờ hiện lên màn hình: mỗi bước một bộ lọc, được làm rỗng khi bước kết thúc.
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
  // Một request còn sống khi part còn tới HOẶC khi một tool call nó tạo ra vẫn đang chạy: việc thực thi
  // tool có thể mất vài phút (spawn_subagent, ask_user, MCP) và không stream part nào.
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
      // Trong lúc một request chờ được retry thì không có part nào tới: hiển thị thời gian chờ trong lúc đó.
      const next = notices ? await Promise.race([pending, notices.ready()]) : await pending
      if (next === RETRY) {
        let wait = 0
        for (const notice of notices!.drain()) {
          wait = Math.max(wait, notice.delayMs)
          yield { type: "retry", ...notice }
        }
        // Một lần chờ retry có chủ đích không phải là bị treo: lần thử tiếp theo được một khoảng thời gian đầy đủ
        // sau độ trễ mà provider yêu cầu.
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
        case "reasoning-delta":
          outcome.reasoned = true
          yield { type: "progress" }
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
          // Mỗi bước hoàn thành là một request tới model, dù có báo usage hay không (quota đếm theo request).
          // SDK Chat Completions của OpenRouter nêu tên provider trong metadata; với Messages API của nó thì header của response nêu tên.
          const served = (part.providerMetadata?.openrouter as { provider?: unknown } | undefined)?.provider ?? servedBy?.()
          yield typeof served === "string" && served ? { type: "step", servedBy: served } : { type: "step" }
          const input = part.usage?.inputTokens
          const output = part.usage?.outputTokens
          if (input === undefined && output === undefined) break
          outcome.usage = { input: (outcome.usage?.input ?? 0) + (input ?? 0), output: (outcome.usage?.output ?? 0) + (output ?? 0) }
          // Phần input mà provider phục vụ từ prompt cache của nó, khi nó có báo (#278: 74% input của B0).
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
    // Một lượt bị cắt giữa bước vẫn giữ những gì đã hoàn thành: nhánh hủy đọc outcome.progress.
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
  /** Thứ quyết định các tool mà mỗi request gửi và thứ tự của chúng (sendOrder). */
  plan: ToolPlan | undefined
  /** Ảnh trong tool result tới được model. */
  images: boolean
  /** Ảnh trong user message tới được model. */
  userImages: boolean
  assembled: Assembled
  /** RunOptions.conversationId. */
  conversation?: string
  supportsTools: boolean
  effort?: Effort
}

type TargetLike = {
  provider: { npm?: string; api?: string; models: Record<string, { modalities?: { input?: string[] }; provider?: { npm?: string; api?: string } }> }
  model: string
}

/**
 * Liệu ảnh trong tool result có tới model dưới dạng image part thật hay không. Chỉ các dạng request
 * đã được kiểm tra trong test/image-routing.test.ts (với các SDK đi kèm) mới đạt:
 * - Anthropic: một image block bên trong tool_result.
 * - OpenAI Responses API (endpoint chính thức): input_image trong function_call_output.
 *   Các provider dùng OpenAI-SDK với base URL riêng dùng Chat Completions, vốn đặt
 *   base64 vào tool message dưới dạng văn bản — không bao giờ ở đó.
 * - Gemini 3: inlineData bên trong functionResponse.parts. Gemini 2.x nhận một dạng khác
 *   ("legacy") mà ta không thể kiểm chứng khi không có key thật — dùng placeholder cho tới lúc đó.
 */
function imagesReachModel(npm: string, api: string | undefined, model: string) {
  if (npm === "@ai-sdk/anthropic") return true
  if (npm === "@ai-sdk/openai") return !api
  if (npm === "@ai-sdk/google") return model.startsWith("gemini-3")
  return false
}

/** Cách dựng bộ tool cho model này: phương ngữ schema và liệu nó có nhìn được ảnh không. */
export function toolSetOptions(target: TargetLike | undefined): ToolSetOptions {
  if (!target) return {}
  const info = target.provider.models[target.model]
  const npm = info?.provider?.npm ?? target.provider.npm ?? ""
  const api = info?.provider?.api ?? target.provider.api
  return {
    // Gemini qua OpenRouter hoặc một gateway vẫn theo các quy tắc schema của Gemini.
    flavor: npm.startsWith("@ai-sdk/google") || /gemini/i.test(target.model) ? "gemini" : "default",
    images: imagesReachModel(npm, api, target.model) && (info?.modalities?.input ?? []).includes("image"),
  }
}

/**
 * Liệu model có nhận ảnh người dùng dán vào không. Khác với ảnh bên trong tool result, image part
 * của người dùng được mọi SDK đi kèm hiểu; models.dev cho biết model nào nhìn được chúng.
 */
export function acceptsImageInput(target: TargetLike | undefined): boolean {
  if (!target) return false
  return (target.provider.models[target.model]?.modalities?.input ?? []).includes("image")
}

/** Tool deferred đáng dùng một khi định nghĩa của chúng sẽ chiếm tỷ lệ này của context. */
export const DEFER_CONTEXT_SHARE = 0.1
export const DEFAULT_DEFER_MIN_TOOLS = 40

/**
 * Liệu các tool có thể deferred (MCP và các tool built-in tùy chọn) có được gửi chỉ bằng tên trong
 * request này không (tool search). "auto" defer tất cả khi chúng nhiều (khả năng chọn tool giảm
 * khi vượt ~30–50) hoặc nặng so với context; dưới mức đó nó chỉ defer các tool local `deferByDefault`
 * mà các lượt hiếm khi dùng (grep, sessions, send/stop; glob_files và doctor_local vẫn hiển thị, #317). Tool của
 * một subagent đã được thu hẹp theo loại của nó, nên nó giữ chúng hiển thị.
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

/** Tên các tool deferred nhóm theo MCP server, dùng tên ngắn khi không bị nhập nhằng. */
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
 * Các tool chỉ được đưa ra khi một message nêu tên chúng (issue #309 B2). `read_result` đọc lại một kết quả mà
 * cuộc hội thoại không còn giữ, và mọi tình huống cần nó đều nêu tên nó: dòng của một kết quả đã bị lược, bản tóm tắt
 * compaction, ghi chú của một bảng bị giới hạn. Được khai báo từ đầu (nên nó không bao giờ làm xê dịch tập đã khai báo), nó chỉ tốn
 * ~200 token trong các request có thể dùng nó: trong or16, 10 trên 309 lần thử OpenTrading đã gọi nó.
 */
export const ON_MENTION_TOOLS = ["read_result"]

/**
 * Liệu các tool deferred của request này có được gửi theo cách native không (tools/native-deferral.ts): định dạng
 * Anthropic Messages, trên một model nhận `defer_loading` và `tool_reference`.
 */
export function nativeDeferral(target: { model: string; provider: { npm?: string; models: Record<string, { provider?: { npm?: string } }> } }): boolean {
  // SDK dùng để gửi request: Claude trên OpenRouter đi qua Messages API của nó (providers.ts wireOf).
  const { npm } = sdkOf(target.provider as never, target.model)
  return npm === "@ai-sdk/anthropic" && supportsNativeDeferral(target.model)
}

/** Các tool mà một lần compaction mang sang (marker của nó liệt kê chúng): khai báo đầy đủ, vì không còn gì tham chiếu tới chúng nữa. */
function carriedTools(history: readonly ModelMessage[]): string[] {
  const first = history[0]
  return first && isCompactMarker(first) ? compactCarry(first).tools : []
}

/**
 * Thứ quyết định các tool mà một request gửi, cố định trong một lượt: các tool gửi từ đầu, các tool của
 * permission mode, và những gì lượt này nạp trước (desk_run của ultradesk).
 */
export interface ToolPlan {
  /** Luôn được gửi, theo thứ tự (priority, name) của registry: không có tool deferred, theo yêu cầu hay theo lần nhắc tên. */
  base: string[]
  /** Các tool riêng của mode (▸ ask / ▸▸ auto khai báo đầy đủ write_file và edit_file), theo tên. */
  mode: string[]
  /** Các tool mà lượt này cho phép gọi ngay từ đầu. */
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
 * Các tool mà một request gửi, theo thứ tự nó gửi: các tool cơ sở, các tool của mode, rồi đến mọi tool
 * mà cuộc hội thoại đã cho phép gọi kể từ đó, theo thứ tự lần đầu tiên (nạp bởi tool_search hoặc load_skill,
 * được gọi, được nạp trước, một tool theo lần nhắc tên được nêu tên). Là một hàm của plan và các message, nên một bước hay
 * lượt sau chỉ nối thêm vào nó.
 *
 * Thứ tự này là thứ tự của prompt cache: Anthropic cache tools, rồi system, rồi messages, và một tool được thêm,
 * bỏ hay di chuyển sẽ làm mất hiệu lực cả ba. Gửi một tool đã nạp ở lượt N ở vị trí khác kể từ lượt N+1
 * đã đọc 0 token từ cache ở request đầu tiên của mọi lượt (05/12, Claude Haiku 5.5 qua OpenRouter).
 * `preloadAt`: chỉ số của user message của lượt trong `messages`.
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
  // Native deferral: mọi tool deferred, ngay từ request đầu tiên; một lần nạp sau không thêm gì. Các tool theo lần
  // nhắc tên cũng vậy, khai báo đầy đủ: chỉ được nêu tên bên trong kết quả văn bản của tool khác, chúng không thể được nạp bởi một
  // tool_reference (nó không được nằm cạnh văn bản), và việc nối read_result vào ở lần nhắc đầu tiên đã ghi lại
  // toàn bộ prompt vào cache (06/12: request 3 của mỗi subagent đọc 0 hoặc chỉ tools + system).
  if (built.native) {
    built.deferred.forEach(add)
    ON_MENTION_TOOLS.forEach(add)
  }
  activationOrder(messages, { onMention: ON_MENTION_TOOLS, preload: plan.preload, preloadAt: preloadAt ?? (plan.preload.length > 0 ? messages.length : undefined) }).forEach(add)
  // Giới hạn cắt phần đuôi của một danh sách chỉ dài thêm ở cuối: những gì đã gửi giữ nguyên vị trí. Các tool khai báo
  // với defer_loading không chiếm context, nên giới hạn chỉ áp cho các tool khác (toToolSet đã áp dụng nó).
  return built.native ? order : order.slice(0, MAX_TOOLS_PER_REQUEST)
}

type TurnInput = Omit<RunOptions, "history" | "signal" | "maxSteps"> & {
  /** Cuộc hội thoại tới giờ; quyết định tool deferred nào đã được nạp. */
  history?: ModelMessage[]
}

/** Các phần bổ sung theo từng lượt được thu thập trước khi lắp ráp (recall và hook chỉ chạy cho lượt thật). */
interface TurnExtras {
  recalled?: string
  hookContext?: string[]
}

const cap = (text: string | undefined, max: number) =>
  text && text.length > max ? text.slice(0, max) + "\n" + REMINDER_CAP_MARK : text

/**
 * Gửi bất kỳ tool nào trong số này: lời nhắc `<quyen_tep>` (workspace, thư mục tạm, mode) đi kèm theo.
 * Chỉ shell đầy đủ (effect "shell"): shell chỉ-tính-toán của một agent chỉ đọc không chạm tới file nào.
 */
const FILE_TOOLS = ["read_file", "write_file", "shell"]
const fileTool = (registry: TurnInput["registry"], name: string) => FILE_TOOLS.includes(name) && (name !== "shell" || registry.get(name)?.effect === "shell")

/** `<quyen_tep>`: workspace và dòng mode, chỉ nêu tên các tool file mà registry có. */
export function fileAccessNote(registry: TurnInput["registry"], mode: Parameters<typeof modeNote>[0], profile?: "terminal" | "machine"): string {
  const present = new Set(registry.list().map((d) => d.name))
  const workspace = registry.workspace!
  // Issue #309 A2: kết quả dữ liệu cũng là file mà script đọc được, nên model không bao giờ phải gõ lại các con số.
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
  // ‖ read-only gửi các tool ghi local chỉ bằng tên; ▸ khai báo chúng đầy đủ.
  const mode = opts.registry.gate?.mode ?? "read-only"
  const modeTools = mode === "read-only" ? [] : opts.registry.list().filter((d) => d.effect).map((d) => d.name)
  // Native deferral: mọi tool deferred được khai báo từ đầu; một lần nạp là một tool_reference, không phải thay đổi
  // danh sách (tools/native-deferral.ts). Chỉ những gì phải khai báo đầy đủ mới tính là đã nạp: các tool của mode,
  // các tool nạp trước, và các tool được mang qua một lần compaction (bản tóm tắt không giữ tool_reference nào tới chúng).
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
    // Một subagent làm việc cho agent chính: không có hồ sơ nhà đầu tư (bindTurn không bao giờ đọc nó cho subagent).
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
    // Mọi tool mà policy defer, đã nạp hay chưa: nạp một tool không được làm thay đổi system prompt.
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
    conversation: opts.conversationId,
  }
}

/** Các message mang một cache breakpoint của Anthropic: hai message cuối (cùng với system prompt, là 3 trong 4 cái được phép). */
export const CACHED_TAIL_MESSAGES = 2

type WithOptions = { providerOptions?: Record<string, unknown> }
const CACHE_MARK = { type: "ephemeral" } as const

/** Options không còn dấu cache mà một bước trước để lại. */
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

/** Một message không còn các dấu mà một bước trước để lại trên nó hoặc trên các part của nó. */
function unmarked<M extends WithOptions & { content?: unknown }>(m: M): M {
  const out = withoutMark(m)
  if (!Array.isArray(out.content)) return out
  const parts = (out.content as WithOptions[]).map(withoutMark)
  return parts.every((p, i) => p === (out.content as WithOptions[])[i]) ? out : { ...out, content: parts }
}

/**
 * Một message được đánh dấu là một cache breakpoint. Một tool message chứa mọi kết quả của các lần gọi song song
 * của một bước: SDK OpenRouter gửi mỗi kết quả thành một message riêng và chép dấu ở cấp message
 * lên tất cả chúng, nên 7 lần gọi song song tạo ra 9 breakpoint và Anthropic từ chối request ("A maximum
 * of 4 blocks with cache_control may be provided"). Thay vào đó kết quả cuối cùng của nó mang dấu, đó cũng là
 * chỗ mà SDK Anthropic đặt dấu ở cấp message.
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
 * Các cache breakpoint của Anthropic trên các message cuối của một request (bản sao: lịch sử không bị
 * thay đổi). Dấu trên các message cũ hơn bị gỡ đi, nên một request giữ nhiều nhất `count` dấu
 * ngoài dấu của system prompt (Anthropic cho phép 4), bất kể SDK nào biến chúng thành block.
 */
export function withCacheMarks<M extends { role: string; providerOptions?: Record<string, unknown>; content?: unknown }>(messages: M[], count = CACHED_TAIL_MESSAGES): M[] {
  const from = Math.max(0, messages.length - count)
  return messages.map((m, i) => (m.role === "system" ? m : i < from ? unmarked(m) : marked(m)))
}

/**
 * Các dấu cache trên mọi request mà model gửi, kể cả từng bước của một lượt (#333). Chỉ đánh dấu
 * request đầu tiên của lượt (requestFor) đã để các tool call và tool result của các bước sau nằm ngoài
 * cache: prepareStep dựng lại message của mỗi bước từ message của request đầu tiên. Là một model
 * middleware, các dấu đi theo phần cuối prompt của mỗi bước, nên mỗi bước đọc toàn bộ prompt của bước
 * trước từ cache.
 */
export const anthropicCacheMiddleware = (count = CACHED_TAIL_MESSAGES): LanguageModelMiddleware => ({
  transformParams: async ({ params }) => ({ ...params, prompt: withCacheMarks(params.prompt, count) }),
})

/**
 * Liệu các request có mang cache breakpoint của Anthropic không. Claude chỉ cache ở chỗ request đánh dấu,
 * dù được gọi trực tiếp hay qua OpenRouter: ở đó, không có dấu thì mọi request tới một
 * model Claude bị tính phí đầy đủ (thấy trong /context: 7 request, 0 token đọc từ cache). Provider
 * OpenRouter đọc cùng `providerOptions.anthropic.cacheControl` và gửi `cache_control`.
 */
export function marksCache(target: { model: string; provider: { npm?: string; models: Record<string, { provider?: { npm?: string } }> } }): boolean {
  const { npm } = sdkOf(target.provider as never, target.model)
  if (npm === "@ai-sdk/anthropic") return true
  return npm === "@openrouter/ai-sdk-provider" && target.model.toLowerCase().startsWith("anthropic/")
}

/**
 * Request như được gửi: placeholder cho các ảnh model không nhìn được, user/session
 * context trên user message đầu tiên, dấu cache cho Anthropic, và các tool đang hiển thị
 * lúc này (tool search). Các lượt và bản tóm tắt compaction dùng chung nó, nên cả hai gửi cùng một prefix.
 */
function requestFor(p: Prepared, messages: ModelMessage[], retry: RetryOptions = {}) {
  // Sau khi /model sang một model không có vision, các ảnh chụp màn hình trước đó trở thành placeholder.
  const visible = p.images && p.userImages ? messages : stripImages(messages, { tool: !p.images, user: !p.userImages })
  const anthropic = marksCache(p.target)
  // Anthropic chỉ cache ở chỗ được yêu cầu: system prompt tĩnh được đánh dấu ở đây, phần cuối prompt của
  // mỗi bước do anthropicCacheMiddleware đánh dấu (#333). Các provider khác cache theo prefix.
  // Native deferral: kết quả tool_search được gửi đi dưới dạng các block tool_reference (tools/native-deferral.ts).
  // Phần thinking của Claude được SDK Chat Completions lưu (trước 0.6.0) được tiếp tục gửi qua SDK Anthropic.
  const carried = sdkOf(p.target.provider, p.target.model).npm === "@ai-sdk/anthropic" ? carryReasoningSignatures(visible) : visible
  const shaped = p.built?.native ? nativeToolResults(carried, new Set(p.built.deferred)) : carried
  const request = withContext(shaped, p.assembled.context)
  const system: string | SystemModelMessage = anthropic
    ? { role: "system", content: p.assembled.system, providerOptions: { anthropic: { cacheControl: { type: "ephemeral" } } } }
    : p.assembled.system
  // Request được retry theo loại lỗi (retry.ts); cơ chế retry riêng của SDK vẫn tắt.
  // Các dấu cache được đặt theo từng bước (anthropicCacheMiddleware), bên trong retry: một lần retry gửi lại cùng prompt.
  const model = wrapLanguageModel({
    model: languageModel(p.target.provider, p.target.model, p.target.apiKey, { routing: p.target.routing, conversation: p.conversation }),
    middleware: anthropic ? [retryMiddleware(retry), anthropicCacheMiddleware()] : retryMiddleware(retry),
  })
  const providerOptions = mergeProviderOptions(thoughtOptions(p.target), effortOptions(p.target, p.effort))
  return { system, request, model, active: p.built && p.plan ? sendOrder(p.built, p.plan, request) : undefined, providerOptions }
}

/**
 * Gemini chỉ stream suy nghĩ khi được yêu cầu (`includeThoughts`); nếu không thì một model thinking
 * không gửi gì cho tới khi trả lời, điều mà bộ hẹn giờ treo và watchdog của subagent không thể phân biệt
 * với một request bị treo. opencode cũng yêu cầu chúng trên mọi model reasoning của Google
 * (provider/transform.ts). Suy nghĩ không bao giờ được hiển thị; chúng chỉ được tính là tiến triển.
 */
export function thoughtOptions(target: TargetLike & { provider: { models: Record<string, { reasoning?: boolean }> } }) {
  const info = target.provider.models[target.model]
  const npm = info?.provider?.npm ?? target.provider.npm
  if (npm !== "@ai-sdk/google" || !info?.reasoning) return undefined
  return { google: { thinkingConfig: { includeThoughts: true } } }
}

/** Liệu bộ tool của request có `name` không (một tool kết thúc mà nơi gọi đã đăng ký). */
function registryHas(built: BuiltToolSet | undefined, name: string) {
  return !!built && name in built.tools
}

/** Kích thước context sau một response: prompt của bước cuối cộng câu trả lời của nó, theo cách provider đếm. */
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
 * Những gì request của bước tiếp theo sẽ chứa: request cuối và câu trả lời của nó theo cách provider
 * đếm, cộng những gì đến sau câu trả lời đó (các tool result của nó). Usage undefined: 0.
 */
function stepSize(usage: LanguageModelUsage | undefined, messages: readonly ModelMessage[]) {
  if (usage?.inputTokens === undefined) return 0
  const answeredAt = messages.findLastIndex((m) => m.role === "assistant")
  return usage.inputTokens + (usage.outputTokens ?? 0) + tokensOf(messages.slice(answeredAt + 1))
}

/**
 * Kích thước request tiếp theo khi provider không báo usage. Một ảnh được tính là IMAGE_TOKENS
 * (tokensOf), không phải theo base64 của nó: một ảnh chụp màn hình 1 MB là ~1.6k token, không phải ~350k (#332).
 */
export const estimateRequest = (system: string | SystemModelMessage, messages: ModelMessage[], toolTokens = 0) =>
  estimateTokens(typeof system === "string" ? system : JSON.stringify(system)) + tokensOf(messages) + toolTokens

/**
 * Compaction bước 2: model cô đọng `head` (các lượt cũ hơn) thành một bản tóm tắt có cấu trúc.
 * Cùng system prompt và bộ tool như một lượt, tool bị tắt; chỉ dẫn được đặt cuối cùng. Một
 * lỗi prompt-too-long sẽ bỏ lượt cũ nhất và retry (tối đa hai lần).
 *
 * Memory không bao giờ lọt vào bản tóm tắt (spec 007): mọi khối memory trong `head` bị cắt chỉ còn nhãn của nó,
 * và request không mang hướng dẫn memory, chỉ mục notebook hay khối ràng buộc nào. Bản tóm tắt là văn bản
 * thuần, nên một lần xóa không thể che những gì nó đã chép, và dù sao chỉ mục và các ràng buộc cũng được gửi lại với
 * mọi request.
 */
export async function summarizeConversation(
  opts: Omit<TurnInput, "input"> & { head: ModelMessage[]; prompt: string; signal?: AbortSignal },
): Promise<string> {
  opts = { ...opts, memory: undefined, constraints: undefined }
  let head = labelsOnly(opts.head)
  // Cùng mức effort như các lượt của cuộc hội thoại (mức đã lưu cho model này trừ khi nơi gọi truyền vào một mức).
  const summaryTarget = opts.target ?? (await resolveTarget().catch(() => undefined))
  const effort = opts.effort ?? (summaryTarget ? savedEffort(await loadConfig(), summaryTarget) : undefined)
  // Không phải lượt trả lời, và compaction lúc rảnh chạy khi người dùng vắng mặt: một nguồn lỗi bị bỏ qua,
  // không bao giờ bị giữ lại (hồ sơ; các ràng buộc đã bị bỏ qua ở trên).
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
        // retry.ts retry các lỗi tạm thời; không bao giờ retry lỗi 429 quota theo ngày.
        maxRetries: 0,
      })
      // Một bản tóm tắt bị cắt cụt sẽ mất phần cuối (việc cần làm tiếp theo): không bao giờ dùng nó.
      if (result.finishReason === "length") throw new SummaryTruncated()
      return result.text
    } catch (error) {
      if (error instanceof SummaryTruncated) throw error
      const turns = head.reduce((n, m) => n + (m.role === "user" ? 1 : 0), 0)
      if (attempt >= 2 || turns <= 1 || !isContextOverflow(describeError(error))) throw new Error(describeError(error))
      // Bỏ lượt cũ nhất: mọi thứ cho tới user message thứ hai.
      const next = head.findIndex((m, i) => i > 0 && m.role === "user")
      head = head.slice(next)
    }
  }
}

/** Bản tóm tắt cộng phần nháp <analysis> của nó; không bao giờ vượt quá những gì model có thể viết. */
const COMPACT_MAX_OUTPUT_TOKENS = 12_000
const compactOutputTokens = (target: Target) =>
  Math.min(COMPACT_MAX_OUTPUT_TOKENS, target.provider.models[target.model]?.limit?.output ?? COMPACT_MAX_OUTPUT_TOKENS)

class SummaryTruncated extends Error {
  constructor() {
    super(`Bản tóm tắt dài quá ${COMPACT_MAX_OUTPUT_TOKENS} token và bị cắt; đã giữ nguyên hội thoại.`)
  }
}

/**
 * Những gì lượt tiếp theo sẽ gửi, theo từng lớp — cho /context. Hoạt động mà không cần model đã cấu hình
 * (giả định tier B), để người viết prompt có thể kiểm tra các lớp của mình trước khi kết nối provider.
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
  // Các tool mà request tiếp theo cung cấp, theo cách requestFor chọn chúng: tool theo lần nhắc tên chờ được nêu tên. Với native
  // deferral, các tool deferred cũng được gửi nhưng không chiếm context cho tới khi một tool_reference nêu tên chúng.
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
  // Những gì lượt tiếp theo thêm vào khi message được gõ: recall từ memory, gợi ý skill.
  const pending = [
    ...(opts.memory?.recall ? ["memory_lien_quan"] : []),
    ...(toolNames.includes("load_skill") && !opts.disabled?.has("skill-hints") ? ["goi_y_skill"] : []),
  ]
  // Claude, trực tiếp hay qua OpenRouter: cache prefix của nó là tools, rồi system, rồi messages.
  const anthropic = target ? marksCache(target) : false
  return {
    report: assembled.report,
    /** Request theo thứ tự gửi (context-report.ts). */
    sections: wireSections({
      report: assembled.report,
      blocks: assembled.blocks,
      toolsFirst: anthropic,
      toolGroups,
      toolNote: assembled.report.find((r) => r.id === "tool_schemas")?.note,
      history,
      pending,
    }),
    /** Tool đi trong một trường riêng của request; Anthropic cache chúng trước system prompt. */
    toolsFirst: anthropic,
    history: historyBreakdown(history),
    mcp: mcpDetail(opts.serverInstructions?.() ?? []),
    /** Các tool deferred (chỉ có tên trong <tool_hoan>), theo từng server. */
    deferredByServer: built && built.deferred.length > 0 ? deferredByServer(opts.registry, built.deferred) : [],
    hidden: built?.hidden ?? [],
    tier,
    /** State của tool search: các tool chỉ gửi bằng tên, và các tool deferred đã được nạp. */
    // Native deferral khai báo mọi tool deferred, đã nạp hay chưa: đã nạp là những gì lịch sử đã tham chiếu.
    deferred: built ? (built.native ? built.deferred.filter((n) => !loaded.has(n)) : built.deferred) : [],
    loaded: built
      ? Object.keys(built.tools).filter((n) => loaded.has(n) && opts.registry.get(n)?.deferrable && (built.native || !built.deferred.includes(n)))
      : [],
    model: target ? `${target.provider.name} · ${target.model}` : "chưa chọn model (giả định hạng B)",
    /** Các nguồn mà lượt tiếp theo không đọc được: lượt sẽ bị giữ lại (bản xem trước chỉ bỏ qua chúng). */
    unreadable: bound.unreadable ?? [],
  }
}

/**
 * Một lượt của người dùng: stream model, chạy mọi tool nó gọi, đưa kết quả trở lại, lặp lại
 * cho tới khi nó ngừng gọi tool hoặc chạm `maxSteps` (bước cuối bị buộc phải trả lời).
 *
 * Các lỗi thiết lập (không có provider/model/key) được throw trước khi yield bất cứ thứ gì. Mọi thứ sau
 * đó — lỗi provider, hủy, tool thất bại, câu trả lời rỗng — được báo dưới dạng sự kiện,
 * luôn kết thúc bằng `done` với lịch sử an toàn để gửi lại ở lượt sau.
 */
export async function* runAgent(opts: RunOptions): AsyncGenerator<AgentEvent> {
  // Một subagent tiêu ngân sách của cha nó (bộ đếm của cha thấy các request của nó), trừ phần dự trữ
  // giữ lại cho câu trả lời của cha: góc nhìn của nó đóng lại đủ sớm cho bản tóm tắt của chính nó (#328).
  if (opts.role === "subagent") return yield* runTurn(opts, activeBudget()?.forChild())
  if (opts.maxRequests === undefined) return yield* runTurn(opts)
  // Con số của nơi gọi giữ nguyên: nâng giới hạn 1 hoặc 2 lên sẽ vượt qua nó. Mọi giá trị khác là lỗi
  // thiết lập, throw trước mọi request: NaN (`Number(process.env.X)` khi chưa đặt) sẽ âm thầm có nghĩa là không giới hạn.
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
  // Các subagent khởi động trong lượt này chạy với prompt profile của lượt (#328): manager đọc nó ở đây.
  if (role !== "subagent") opts.registry.turnProfile = opts.profile
  // Hồ sơ và các ràng buộc trước tiên: một nguồn đọc thất bại sẽ giữ lượt lại (TurnHeldError)
  // trước khi model được resolve và trước khi bất kỳ hook nào chạy, nên một lần thử lại sau khi người dùng chọn sẽ không
  // chạy hook hai lần. Đọc một lần mỗi lượt: các lần chạy lại của stop gate dùng lại phần system của lượt này.
  const bound = await bindTurn({ role, constraints: opts.constraints, waive: opts.waive })
  // Thất bại sớm với các lỗi thiết lập trước khi bất kỳ tác dụng phụ nào của hook chạy.
  const target0 = opts.target ?? (await resolveTarget())
  opts = { ...opts, target: target0 }
  // Không bao giờ cắt các ràng buộc cho vừa: một model quá nhỏ để chứa trọn chúng thì không nhận request nào.
  checkFits(bound, role, target0)
  // Sau phần binding, nên một lượt bị giữ lại thì che và không nói gì. Lượt đang chạy khi một mục bị
  // xóa được để nguyên: mọi request của lượt này (kể cả các lần chạy lại của stop gate) dùng chung góc nhìn này.
  if (opts.redaction) {
    const masked = await redactHistory(opts.history ?? [], opts.redaction)
    if (masked.record.length > 0 || masked.temporary) {
      yield { type: "memory-redaction", kept: masked.kept, record: masked.record, temporary: masked.temporary }
    }
    opts = { ...opts, history: masked.sent }
  }
  // Bộ phân loại auto mode đọc lời của người dùng (hoặc, với một subagent, nhiệm vụ của nó như là lời của
  // agent chính), không bao giờ đọc các câu trả lời.
  opts.registry.gate?.auto?.log.turn(opts.input, { agent: opts.role === "subagent" ? opts.registry.origin : undefined, note: NOTICE_NOTE })

  // Các hook user-prompt: có thể chặn lượt hoặc thêm context cho nó.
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
  // Memory liên quan tới message này (chỉ các mục đang hoạt động; provider lọc bỏ các mục đang chờ).
  const recalled = (await opts.memory?.recall?.(opts.input, { sessionId, history: opts.history ?? [], tier: tierOf(target0.provider.models[target0.model]?.limit?.context), cards: opts.cardOutcomes }).catch(() => []))?.slice(0, MEMORY_RECALL_MAX_ITEMS) ?? []
  if (recalled.length > 0) {
    extras.recalled = cap(recalled.map((m) => `- ${m.text}`).join("\n"), MEMORY_RECALL_MAX_CHARS)
    // Không bao giờ vô hình (bài học từ memories của Cursor): nói rõ những gì đã được dùng.
    yield { type: "notice", text: `Dùng ${recalled.length} memory: ${recalled.map((m) => m.title ?? m.text.slice(0, 40)).join(", ")}` }
  }

  const config = await loadConfig()
  // Effort của agent chính là mức đã lưu cho model của nó; effort của một subagent do manager của nó resolve.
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
  // Báo cho người dùng một lần mỗi khi việc defer hoặc các tool bị ẩn thay đổi. Khóa theo mọi
  // tool có thể defer, không phải theo những tool còn chưa nạp: việc nạp tool không được lặp lại thông báo.
  // Chỉ defer các tool local mặc định là trạng thái bình thường và giữ im lặng (/tools hiển thị nó).
  const deferrable = built?.deferring === true ? opts.registry.list().filter((d) => d.deferrable).map((d) => d.name) : []
  const hiddenKey = JSON.stringify([built?.hidden ?? [], deferrable.length])
  if (hiddenKey !== opts.registry.lastHiddenNotice) {
    opts.registry.lastHiddenNotice = hiddenKey
    if (deferrable.length > 0) {
      // Các tool built-in (biểu đồ, web, watchlist…) cũng có thể defer, nhưng chúng không phải MCP.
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
  // Ảnh chụp màn hình của một model có vision được giữ trong lịch sử; một model không có vision nhận placeholder.
  const notices = new RetryNotices()
  // Một request không stream gì trong thời gian dài là bị treo, không phải chậm: cắt nó (LLM_STALL_MS).
  const stall = new AbortController()
  let stalled = false
  const stallMs = opts.stallMs ?? stallWindow()
  const abortSignal = opts.signal ? AbortSignal.any([opts.signal, stall.signal]) : stall.signal
  const onStall = () => {
    stalled = true
    stall.abort()
  }
  // Các lượt trước được gửi với câu trả lời đặt sau tool result của chúng (loop/history-shape.ts).
  const { system, request, model, providerOptions } = requestFor(prepared, [...answerAfterTools(opts.history), user], {...notices.options, ...opts.providerRetry})
  let summarized = false
  /** Bản tóm tắt bị buộc bởi ngân sách request, không phải bởi giới hạn bước. */
  let budgetClosed = false
  /** Các tool result bị lược giữa lượt (undefined: chưa gần ngưỡng). */
  let midTurnPruned: number | undefined
  /** Số token mà việc lược giữa lượt giữ ngoài request cuối; lịch sử vẫn giữ chúng. */
  let midTurnSaved = 0
  const nudge = nudgeAfterTools(target)
  // Các tool hiển thị ở bước hiện tại; tool deferred tham gia khi đã được nạp (tool search).
  // User message của lượt: những gì lượt này nạp trước chiếm chỗ của nó trong thứ tự tool tại đó.
  const turnStart = request.length - 1
  /** Request đi tới Messages API của OpenRouter: thông tin served-by của bước lấy từ header của response. */
  const onOpenRouter = isOpenRouterHost(sdkOf(target.provider, target.model).baseURL) && sdkOf(target.provider, target.model).npm === "@ai-sdk/anthropic"
  /** Với native deferral, các tool được khai báo với defer_loading (những gì một tool_reference có thể nêu tên). */
  const nativeSet = new Set(built?.native ? built.deferred : [])
  let active = built && plan ? sendOrder(built, plan, request, turnStart) : undefined
  /** Những gì bước đang được gửi khai báo với model (step-usage báo lại nó). */
  let sent: string[] | undefined
  let loaded = loadedTools(request)
  // Số bước mà các lần chạy trước của lượt này đã dùng: một lần chạy phục hồi đếm lại từ 0, nhưng giới hạn
  // bước (và bản tóm tắt bắt buộc của nó) áp cho cả lượt.
  let stepsUsed = 0

  /** Một lần chạy streamText trên `base`; `rescue` là một nudge (không bao giờ lưu) ở bước đầu tiên của nó. */
  const run = (base: ModelMessage[], rescue?: Rescue) =>
    streamText({
      model,
      instructions: system,
      messages: base,
      tools,
      // Các id Claude có dấu chấm của OpenRouter không được SDK Anthropic biết: không có giới hạn thì nó cảnh báo và giả định 128k.
      ...(onOpenRouter ? { maxOutputTokens: target.provider.models[target.model]?.limit?.output ?? 32_000 } : {}),
      // Một bước trả lời và đóng danh sách todo sẽ kết thúc lượt: không có request nào sau nó.
      stopWhen: [isStepCount(Math.max(1, maxSteps - stepsUsed)), answeredAndClosedTodos, () => budgetClosed, ...(opts.finalTool ? [hasToolCall(opts.finalTool)] : [])],
      // Mỗi bước để lộ những gì cuộc hội thoại đã nạp tới giờ, nên một tool tìm thấy bởi
      // tool_search gọi được ngay ở bước kế tiếp.
      // Bước cuối được phép: giữ các tool đã khai báo (nếu không một số provider từ chối lịch sử tool)
      // nhưng cấm gọi chúng, để lượt luôn kết thúc bằng một câu trả lời.
      // Các message ghi đè được mang sang các bước sau, nên mỗi bước dựng lại message của nó từ
      // request cộng với những gì model và tool đã tạo ra: một nudge chỉ là phần thêm cho một bước.
      prepareStep: ({ stepNumber, steps, initialMessages, responseMessages }) => {
        const rescueNow = stepNumber === 0 ? rescue : undefined
        if (!tools) {
          sent = []
          return rescueNow ? { messages: withNudge([...initialMessages, ...responseMessages], rescueNow.nudge) } : undefined
        }
        // Làm sạch trước khi sendOrder đọc chúng: model không bao giờ thấy chuỗi lỗi thô của SDK.
        let messages = cleanToolErrors([...initialMessages, ...responseMessages])
        // Gần ngưỡng giữa lượt: lược các tool result cũ, và tiếp tục làm vậy cho phần còn lại của
        // lượt (chuyển ngược lại sẽ lại vượt ngưỡng và phá cache của provider).
        if (midTurnPruned === undefined && opts.compactAt !== undefined && stepSize(steps.at(-1)?.usage, messages) >= opts.compactAt) midTurnPruned = 0
        if (midTurnPruned !== undefined) {
          const tools = pruneToolResults(messages)
          const files = pruneAttachments(tools.messages, 0)
          midTurnPruned = Math.max(midTurnPruned, tools.pruned + files.pruned)
          midTurnSaved = Math.max(0, tokensOf(messages) - tokensOf(files.messages))
          messages = files.messages
        }
        // Các tool result mới của bước này cũng thành các block tool_reference; các kết quả trước đó đã như vậy rồi (requestFor).
        if (built?.native) messages = nativeToolResults(messages, nativeSet)
        active = built && plan ? sendOrder(built, plan, messages, turnStart) : undefined
        sent = active ?? Object.keys(tools)
        loaded = loadedTools(messages)
        const failures = turnFailures(messages)
        const stopped = failures.streak >= (opts.failureThresholds?.stop ?? FAILURE_STREAK_STOP)
        // Một lần chạy phải kết thúc bằng tool kết thúc của nó thì kết thúc ở đó: khi tool bị tắt thì nó không thể làm vậy.
        const finalNow = stopped && !!opts.finalTool && registryHas(built, opts.finalTool)
        if (stepsUsed + stepNumber < maxSteps - 1 && !finalNow && !budget?.closing) {
          const afterTool = messages.at(-1)?.role === "tool"
          // Một route từ chối lời người dùng sau tool result (nudgeAfterTools) nhận
          // rescue mà không có văn bản: tắt tool vẫn khiến model trả lời.
          const base = rescueNow ? (afterTool && !nudge ? undefined : rescueNow.nudge) : nudge && afterTool ? stepNudge(messages, opts.disabled) : undefined
          // Một phần đuôi: rescue hoặc tool nudge, rồi những gì các lỗi bổ sung (chỉ trên cùng các route).
          // Rescue cho chỗ thiếu đã nêu tên các nguồn lỗi: reminder của chúng sẽ nói lặp lại hai lần.
          const gapRescue = !!rescueNow?.nudge.startsWith(GAPS_RESCUE_START)
          const added =
            nudge && afterTool
              ? stopped
                ? FAILURE_STREAK_FINAL
                : opts.disabled?.has("failure-nudge")
                  ? undefined
                  : failureNudge(gapRescue ? { gaps: [], streak: failures.streak } : failures, opts.failureThresholds?.nudge)
              : undefined
          // Các con số được gõ vào một lệnh số học mà không kết quả đã đọc nào chứa (loop/operands.ts): một
          // ghi chú cho một bước, trên cùng các route như các nudge khác. Lệnh đã chạy rồi.
          // `messages` không chứa nudge nào của bước trước (đã dựng lại ở trên), nên các con số trong chính ghi chú không bao giờ được tính là đã đọc.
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
      // Model được bọc bởi retry.ts (theo loại lỗi, hiển thị cho người dùng, Esc
      // hủy việc chờ); retry mù của SDK sẽ lặp lại một lỗi 429 quota theo ngày.
      maxRetries: 0,
      onError: () => {}, // lỗi được đọc từ stream
    })

  /** Toàn bộ lượt: văn bản và usage cộng dồn qua các lần chạy của nó. */
  const outcome: Outcome = { text: "", aborted: false, steps: 0, progress: [] }
  /** Các response message được giữ tới giờ (bước cuối bị hỏng của một lần chạy được phục hồi bị bỏ). */
  let kept: ModelMessage[] = []
  const recoveries: RecoveryKind[] = []
  /** Số lần chạy được gửi lại sau khi kết nối bị rớt giữa stream. */
  let resumes = 0
  let rescue: Rescue | undefined
  // Request có usage dùng để đo context (lần chạy cuối).
  let measured: { steps: PromiseLike<{ usage: LanguageModelUsage }[]> } | undefined
  let messages: ModelMessage[] | undefined
  /** Stop gate đã bỏ cuộc: lượt kết thúc mà không có câu trả lời. */
  let unanswered = false
  let financialCorrectionUsed = false
  /** Câu trả lời là của chính harness, nêu tên dữ liệu bị thiếu (loop/failures.ts gapsAnswer). */
  let fallback = false
  /** Markup bị lấy ra trong lượt này, ở phần stream hoặc phần lưu (loop/markup.ts). */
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
    // Kết nối rớt giữa stream (retry.ts: network; bản thân request được retry bởi
    // retryMiddleware, nhưng một stream bị đứt sau khi đã bắt đầu thì không): những gì đã hoàn thành được giữ, nên một
    // tool đã chạy sẽ không bị chạy lại, và lần chạy tiếp tục từ đó. Trước đây, lượt thất bại
    // với "Lỗi 200" sau mười tool call (18/12, gpt-6-luna; 03/12, một subagent).
    // Không vượt quá các giới hạn của lượt: run() luôn gửi ít nhất một request.
    const room = stepsUsed < maxSteps && !(budget && budget.remaining() <= 0)
    if (outcome.failure && !outcome.aborted && !stalled && room && resumes < STREAM_RESUMES && classifyFailure(outcome.failure).kind === "network") {
      resumes++
      const open = last.openStepAt === undefined ? [] : last.progress.slice(last.openStepAt)
      // Một bước bị cắt khi đang viết câu trả lời sẽ bị bỏ, cả trên màn hình, và được viết lại; một bước
      // đã gọi tool thì giữ các lần gọi của nó (lần gọi nào bị bỏ lại không có kết quả được đóng là bị gián đoạn).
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
        // Không có việc thu thập nào khóa theo token của benchmark. Chỉ theo ý định thất bại thực sự hoặc hợp đồng của nơi gọi.
        if(corrections.length) finance.beginCorrection(); else finance.beginOutputCorrection()
        rescue={nudge:["Correct the actual failed arguments without changing source/entity/period/metric, or correct the caller's output contract. Do not replay successful tools.",...issues].join("\n"),toolChoice:corrections.length ? "auto" : "none"}
        yield {type:"notice",text:JSON.stringify({event:"financial_rejected_final",raw_final:candidate,issues,correction_tools:corrections})}
        continue
      }
      if(issues.length) {
        yield {type:"notice",text:JSON.stringify({event:"financial_contract_invalid",raw_final:candidate,issues})}
        // Việc sửa có giới hạn đã cạn. Chỉ giữ lại ứng viên bị từ chối
        // trong telemetry chẩn đoán, không bao giờ trong văn bản/lịch sử được chấp nhận hay dưới dạng một khẳng định.
        unanswered=true
        messages=[...kept,...dropFinalText(response),{role:"assistant",content:"(không có câu trả lời đáp ứng hợp đồng đã yêu cầu)"}]
        break
      }
    }

    // Chỉ một lượt không có tool dữ liệu nào chạy mới được kiểm tra: nguồn chính là bản thân cuộc hội thoại.
    const dataInTurn = ranDataTool([...kept, ...response])
    const failures = turnFailures([user, ...kept, ...response])
    const sources = dataInTurn || opts.disabled?.has("gate-unfetched") ? undefined : figureSources([...opts.history, user])
    const unfetched = sources === undefined ? 0 : unfetchedFigures(last.stepText ?? "", `${assembled.context ?? ""}\n${sources}`).length
    // Một lần chạy có tool kết thúc do nơi gọi đánh giá (subagent manager buộc gọi tool đó).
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
    // Không còn bước nào cho một lần chạy khác: bước tóm tắt của giới hạn đã có lời cuối cùng.
    const capped = stepsUsed >= maxSteps || (!!budget && budget.remaining() <= 0)
    const continuing = recoveries.at(-1) === "length"
    // Khi bị giới hạn, một bước có văn bản là lời cuối của lượt (bản tóm tắt rất có thể nói rõ cái gì bị thiếu).
    // Một echo không bao giờ là câu trả lời, dù bị giới hạn hay không.
    const echo = verdict.action === "continue" && (verdict.kind === "question-echo" || verdict.kind === "nudge-echo")
    if (verdict.action === "accept" || (verdict.action === "continue" && !echo && capped && !isEmptyAnswer(last.stepText ?? ""))) {
      messages = continuing ? continueAnswer(kept, response) : [...kept, ...response]
      // Hết lượt phục hồi, câu trả lời được giữ nguyên: người dùng vẫn được báo rằng không có gì chống lưng cho các con số của nó.
      if (!opts.finalTool && !continuing && isUnfetched({ unfetched })) yield { type: "notice", text: "Câu trả lời ghi số liệu kèm nguồn nhưng lượt này không có tool nào chạy: các số đó chưa được kiểm chứng." }
      break
    }
    if (verdict.action === "continue" && !capped) {
      recoveries.push(verdict.kind)
      // Một câu trả lời bị cắt được giữ và phần còn lại được nối vào nó; mọi bước hỏng khác bị bỏ.
      kept = verdict.kind === "length" ? (continuing ? continueAnswer(kept, response) : [...kept, ...response]) : [...kept, ...dropFinalText(response)]
      rescue = { nudge: verdict.nudge, toolChoice: verdict.toolChoice }
      // Eval m3 ngày 13/11: màn hình hiển thị câu trả lời bị bỏ rồi đến câu trả lời mới.
      if (verdict.kind !== "length") yield { type: "retract", steps: droppedRequests(response, last.steps) }
      yield { type: "notice", text: `${RESCUE_NOTICE[verdict.kind]} Đã nhắc model trả lời tiếp (${recoveries.length}/${Math.max(MAX_RECOVERIES, recoveries.length)}).` }
      continue
    }
    // Đã bỏ cuộc: nói lý do, và giữ một placeholder để file session cho thấy chuyện gì đã xảy ra.
    unanswered = true
    if (verdict.kind === "question-echo" || verdict.kind === "nudge-echo") yield { type: "retract", steps: droppedRequests(response, last.steps) }
    // Mọi lần gọi dữ liệu đều thất bại hoặc lỗi và model không viết gì, hoặc chỉ là một chỉ dẫn bị lặp lại
    // (#414): harness nói rõ cái gì bị thiếu, không có con số nào.
    // Không áp dụng cho lần chạy machine-response (finance): câu trả lời của nó có hợp đồng riêng.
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
    // Các dòng todo lặp lại và markup của harness không bao giờ lọt vào lịch sử, nên lượt sau không có gì để
    // bắt chước (29/10, 13/11).
    messages = stripEchoMessages(messages, { echoes: !opts.disabled?.has("strip-echoes"), markup: !!markupTags, tags: markupTags })
    // Các khối thẻ không bao giờ lọt vào lịch sử (spec 007); một khối hợp lệ ở cuối câu trả lời cuối cùng là một thẻ.
    const carded = stripCardMessages(messages)
    messages = carded.messages
    if (carded.last && !unanswered && cardsOn(opts, tierOf(target0.provider.models[target0.model]?.limit?.context))) {
      const card = acceptCard(carded.last, { typed: typedText(opts.input).text })
      if (card) yield { type: "card", card }
    }
    // Đã trả lời mà các mục trong danh sách của lượt này vẫn còn mở: cho danh sách nghỉ hưu (không bao giờ đánh dấu chúng xong
    // thay cho model) và nói rõ những mục nào vẫn chưa được xác nhận. Không tốn request nào cho việc này.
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
    // Đo trên request đã lược: cộng lại những gì lịch sử vẫn giữ, để lượt
    // tiếp theo thấy kích thước thật và thực hiện compact.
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
    // Một model đã trả lời bằng văn xuôi trong khi tool kết thúc là bắt buộc: nơi gọi quyết định.
    const kind = stalled ? "stall" : ToolChoiceViolationError.isInstance(outcome.failure) ? "tool-choice" : classifyFailure(outcome.failure).kind
    yield { type: "error", message: describeError(outcome.failure), kind }
  }
  // Bị hủy hoặc thất bại giữa lượt: giữ các bước có tool đã chạy (closeDanglingToolCalls
  // đóng mọi lần gọi bị bỏ lại không có kết quả, để provider vẫn chấp nhận lịch sử), rồi đến
  // phần văn bản dở dang. User message giữ các reminder của nó, nên đồng hồ mà nó mang theo vẫn được tính
  // là đã gửi.
  const text = outcome.text && stripCardBlocks(markupTags ? stripMarkup(outcome.text).text : outcome.text).text
  // Một lượt bị dừng hoặc thất bại không có thẻ, và các khối thẻ của nó cũng không bao giờ lọt vào lịch sử (spec 007).
  const cut = closeDanglingToolCalls(outcome.progress, "Tool interrupted because the turn was stopped midway.").messages
  const progress = stripCardMessages(markupTags ? stripEchoMessages(cut, { echoes: false }) : cut).messages
  // Không dùng ngoặc vuông: trình render markdown đã đọc "[Đã dừng]" thành một liên kết. Các bước đã đóng
  // đã mang văn bản của chúng, nên ghi chú ở cuối chỉ xuất hiện khi không có gì khác đóng
  // lượt — một session được tiếp tục không được hiển thị văn bản của một bước hai lần.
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
