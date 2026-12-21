import type { ModelMessage } from "ai"
import { estimateTokens } from "./prompt/budget"
import { loadedTools } from "./tools/loaded"
import { compactCarry, compactPair, isCompactMarker } from "./compact-marker"
import { SOURCE_FAILED_PREFIX } from "./tools/outcome"
import { loadedPrefixOf } from "./tools/search"
import { currentTodos } from "./tools/todos"
import { attachmentAttrs, attachmentKey, attachmentsOf, clearedAttachment, withoutOrphanStubs } from "./mentions"

/**
 * Nén cuộc hội thoại (Claude Code /compact, opencode compaction, Codex compact):
 *
 * 1. Cắt tỉa: các tool result cũ (ngoài những lượt cuối) thành một dòng giữ chỗ. Miễn phí —
 *    không tốn request — và thường là phần lớn lịch sử (bảng giá, báo cáo tài chính).
 * 2. Tóm tắt: nếu vẫn quá lớn (hoặc người dùng yêu cầu), model cô đọng mọi thứ trừ
 *    những lượt cuối thành một bản tóm tắt có cấu trúc, giữ nguyên văn mọi số liệu có nguồn.
 *
 * Kết quả thay thế lịch sử: [compact marker (user), bản tóm tắt (assistant), …các lượt cuối].
 * Marker mang theo những gì harness suy ra từ lịch sử (tool đã nạp, skill đã nạp, danh sách
 * todo đang mở), để chúng còn tồn tại khi phần đầu bị bỏ.
 */

/**
 * Khoảng trống giữ lại dưới cửa sổ context cho câu trả lời và request tóm tắt (opencode
 * cũng dự trữ min(output, 20k)).
 */
export const SUMMARY_RESERVE = 20_000
/** `autoCompactPercent` mặc định: nén khi đạt tỉ lệ này của (window − reserve). */
export const DEFAULT_COMPACT_PERCENT = 95
export const MIN_COMPACT_PERCENT = 50
/** Vượt mức này thì không còn chỗ cho thêm một lượt tool result nữa trước giới hạn cứng. */
export const MAX_COMPACT_PERCENT = 95
/** Mức trần `compactWindow` nhỏ nhất được chấp nhận: riêng system prompt và tool đã chiếm ~15k. */
export const MIN_COMPACT_WINDOW = 20_000

export interface ContextLimits {
  /** Số token một request có thể chứa: models.dev `limit.input` (nếu không thì `limit.context`), bị giới hạn bởi `compactWindow`. */
  window: number
  /** Giữ trống cho câu trả lời / bản tóm tắt. */
  reserve: number
  /** Kích thước context mà tại đó lượt kế tiếp sẽ nén trước. */
  threshold: number
  /** `compactWindow` đã hạ cửa sổ context của model. */
  capped: boolean
}

export const clampPercent = (percent: number | undefined) =>
  percent === undefined || !Number.isFinite(percent)
    ? DEFAULT_COMPACT_PERCENT
    : Math.min(MAX_COMPACT_PERCENT, Math.max(MIN_COMPACT_PERCENT, Math.round(percent)))

/**
 * Mặc định là toàn bộ cửa sổ context của model, như Claude Code, opencode và Codex làm. Một số
 * model nhận đầu vào ít hơn context của chúng (GPT-5: context 400k, đầu vào 272k): giới hạn
 * đầu vào là thứ một request phải vừa. Config `compactWindow` giới hạn nó (gói miễn phí của Gemini
 * cho phép 250k token đầu vào mỗi phút, nên request lớn hơn không bao giờ qua được), và
 * `autoCompactPercent` dịch chuyển ngưỡng. Undefined khi không biết cửa sổ context của model.
 */
export function contextLimits(
  limit: { context?: number; input?: number; output?: number } | undefined,
  opts: { cap?: number; percent?: number } = {},
): ContextLimits | undefined {
  const raw = limit?.input || limit?.context
  if (!raw) return undefined
  const capped = opts.cap !== undefined && opts.cap > 0 && opts.cap < raw
  const window = capped ? opts.cap! : raw
  const reserve = Math.min(limit?.output || SUMMARY_RESERVE, SUMMARY_RESERVE, Math.floor(window / 4))
  const threshold = Math.floor(((window - reserve) * clampPercent(opts.percent)) / 100)
  return { window, reserve, threshold, capped }
}

/**
 * Cách các provider diễn đạt "request không vừa cửa sổ context": của ta, cộng danh sách của opencode
 * (packages/llm/src/provider-error.ts) — Gemini nói "The input token count (…) exceeds
 * the maximum number of tokens allowed (…)", câu mà không mẫu nào của ta khớp.
 */
const CONTEXT_OVERFLOW = [
  /context (length|window)|too long|maximum context|token limit|too many tokens|prompt is too long/i,
  /request_too_large|request entity too large/i,
  /input token count.*exceeds the maximum/i,
  /tokens in request more than max tokens allowed/i,
  /maximum prompt length is \d+/i,
  /reduce the length of the messages/i,
  /exceeds (?:the )?maximum allowed input length of [\d,]+ tokens?/i,
  /input \(\d+ tokens\) is longer than the model'?s context length/i,
  /exceeds the limit of \d+/i,
  /exceeds the available context size/i,
  /greater than the context length/i,
  /exceeded model token limit/i,
  /prompt has [\d,]+ tokens?, but the configured context size is/i,
]
/** Lỗi quota và xác thực cũng có thể nhắc tới token; chúng không bao giờ là lý do để retry. */
const NOT_OVERFLOW = /\b(429|401|403)\b|quota|rate.?limit|resource.?exhausted|too many requests/i

export const isContextOverflow = (message: string) => CONTEXT_OVERFLOW.some((p) => p.test(message)) && !NOT_OVERFLOW.test(message)
/** Sau một lần nén mà vẫn ở trên ngưỡng, chờ tăng thêm chừng này. */
export const RECOMPACT_GROWTH_SHARE = 0.1
/** Số lượt được giữ nguyên văn sau bản tóm tắt. */
export const KEEP_TURNS = 2
/** Nếu riêng các lượt được giữ đã vượt tỉ lệ này của cửa sổ context, chỉ giữ một lượt. */
const TAIL_MAX_SHARE = 0.25
/** Tool result ngắn hơn mức này thì không đáng cắt tỉa. */
const PRUNE_MIN_CHARS = 500
/** Các file đính kèm @ cũ được xóa trước một request khi việc đó tiết kiệm được chừng này token. */
export const ATTACHMENT_PRUNE_TOKENS = 20_000
/** Số lần thất bại tự động liên tiếp trước khi tự động nén dừng hẳn cho session. */
export const MAX_AUTO_FAILURES = 3

export const PRUNED_TEXT = "(old result pruned to save context; call the tool again if you need these figures)"
/**
 * Dành cho kết quả dữ liệu, có toàn văn nằm trong evidence của session. Một lần tải mới dữ liệu thị trường
 * sẽ khác các số liệu đã trích dẫn, nên cách lấy lại không được là gọi lại tool.
 */
export const prunedEvidence = (id: string) =>
  `(old result pruned to save context; the exact copy as fetched: read_result id="${id}". Call the tool again only for newer figures.)`
const PRUNED_PREFIX = "(old result pruned"
/** Marker dùng trước 16/11/2026 (tiếng Việt), vẫn còn trong các session đã lưu. */
const VI_PRUNED_PREFIX = "(đã dọn kết quả cũ"
/** Sau dòng đầu của một lời gọi thất bại: không có dữ liệu nào để lấy lại. */
export const PRUNED_ERROR_TEXT = "(this old call failed and its details were pruned; it returned no figures)"
const PRUNED_ERROR_HEAD_CHARS = 200
/** Tool result của một lượt được giữ mà dài hơn mức này thì bị cắt còn phần đầu và phần cuối khi riêng lượt được giữ đã quá lớn (#335). */
export const TAIL_RESULT_MAX_CHARS = 8_000
/** Trong phần mà một kết quả bị cắt giữ lại, tỉ lệ lấy từ cuối: tổng của bảng hay kết luận của báo cáo thường nằm ở đó. */
export const SHRUNK_TAIL_SHARE = 0.25
/** Cách một kết quả gần đây bị cắt mở đầu ghi chú của nó; kết quả bắt đầu bằng chuỗi này không bao giờ bị cắt lần nữa. */
const SHRUNK_PREFIX = "(large result shortened"
export const shrunkNote = (id: string | undefined, head: number, tail: number, total: number) =>
  id
    ? `${SHRUNK_PREFIX}: kept the first ${head} and the last ${tail} of ${total} characters; the exact copy as fetched: read_result id="${id}".)`
    : `${SHRUNK_PREFIX}: kept the first ${head} and the last ${tail} of ${total} characters; the middle is no longer in context.)`
/** Nằm giữa phần đầu và phần cuối mà một kết quả bị cắt giữ lại. */
export const SHRUNK_GAP = "\n[… middle cut …]\n"
/** Kết quả của chúng nhỏ và mang state mà harness hoặc model vẫn cần. */
const PROTECTED = new Set(["todo_write", "load_skill", "ask_user"])

/** Phần đầu lớn cỡ này dùng biến thể tóm tắt gọn (bỏ phần phân tích). */
export const COMPACT_LEAN_TOKENS = 100_000

export type CompactVariant = "full" | "lean"

/**
 * Các kết quả cũ bị cắt tỉa trước khi yêu cầu tóm tắt (compactHistory), nên số liệu của phần lớn
 * lời gọi chỉ còn lại trong câu trả lời của cùng lượt; lượt không có lời gọi thì không có số liệu nào (ngày
 * 30/10 một số liệu không tool nào trả về lại được gán một tool làm nguồn: AAA "LNTT +29,3%"). Một bản tóm tắt
 * trước đó là tin nhắn assistant không có lời gọi, vì vậy có luật riêng.
 */
const VERIFIED_FIGURES =
  'Table: chỉ tiêu | giá trị | đơn vị | nguồn | thời điểm. Include only figures supported by a tool result with a source and time. Copy values and units verbatim, no rounding. When a result is pruned, enter every figure the answer of that same turn took from it, with its read_result id in the source column. The answer of a turn without a tool call supports no figure. Rows of an earlier summary\'s table that name a tool, a link or a read_result id stay as they are. Never enter user-provided, hypothetical or earlier-answer-only figures in this table; keep them under "Yêu cầu của người dùng" with their actual origin, never a tool name. If there are no supported figures, write (không có).'

/**
 * Spec 007: bộ nhớ, các ràng buộc đã lưu của người dùng và hồ sơ nhà đầu tư được gửi lại với mọi
 * request, nên bản tóm tắt chép lại chúng chỉ giữ một bản cũ mà lần sửa hoặc xóa sau này không chạm tới được.
 */
const MEMORY_LABELS =
  'Do not copy the content of memory blocks ("[Memory · …]"), saved constraints or the investor profile: they are resent every turn. To refer to one, use its label, e.g. "bài học #7", "luận điểm HPG".'

const PREFERENCES = "What the user said in this conversation about risk appetite, time horizon, tickers of interest and preferred presentation."

const MISSING_DATA = "Which tools or sources failed, how that was handled, and which figures are still missing. Never fill in numbers for the missing parts."

/**
 * Thứ tự và các câu trả lời giúp model khi tiếp tục nói được điều gì đến trước (#420). Mỗi cái một câu: bản
 * tóm tắt vượt COMPACT_MAX_OUTPUT_TOKENS bị vứt bỏ, nên một cuộc hội thoại dài vẫn phải vừa.
 */
const REQUEST_HISTORY =
  "The overall goal. Then each user request on its own numbered line, in chronological order from the first, close to its original wording, followed by the answer that was given: one short sentence with its key figures as stated. Label figures the user provided or assumed as such; do not imply that an earlier answer was independently verified."

/**
 * Gửi sau phần đầu khi tóm tắt; bản tóm tắt phải thay thế được mọi thứ phía trên nó.
 * Một request, như /compact của Claude Code: model trước tiên kiểm kê
 * cuộc hội thoại trong một nháp <analysis>, rồi viết <summary>;
 * {@link formatCompactSummary} chỉ giữ lại phần tóm tắt.
 */
export function compactPrompt(instructions?: string, variant: CompactVariant = "full") {
  const sections =
    variant === "lean"
      ? [
          "## Yêu cầu của người dùng",
          REQUEST_HISTORY,
          "## Ràng buộc và sở thích",
          PREFERENCES,
          "## Số liệu đã xác minh",
          VERIFIED_FIGURES,
          "## Lỗi và dữ liệu còn thiếu",
          MISSING_DATA,
          "## Việc đang dở và bước tiếp theo",
          "Unfinished work and what should be done next.",
        ]
      : [
          "## Yêu cầu của người dùng",
          REQUEST_HISTORY,
          "## Ràng buộc và sở thích",
          PREFERENCES,
          "## Số liệu đã xác minh",
          VERIFIED_FIGURES,
          "## Phân tích và kết luận đã đưa ra",
          "The main views, their assumptions, the risks raised.",
          "## Lỗi và dữ liệu còn thiếu",
          MISSING_DATA,
          "## Việc đang dở và bước tiếp theo",
          "Unfinished work and what to do next if the user wants.",
        ]
  return [
    "Summarise the whole conversation above so work can continue without rereading it. Reply in text only, no tool calls. Write in the conversation's language, keeping the section headings below as they are.",
    "",
    "First write a short <analysis> block as an inventory, no opinions: each tool called and how often; which tools failed and why; the data series fetched (ticker, period, source); each user question; skills loaded. This block is scratch and will be dropped.",
    "Then write the summary in a <summary> block with exactly these sections; write \"(không có)\" for an empty one:",
    MEMORY_LABELS,
    "",
    ...sections,
    ...(instructions?.trim() ? ["", `The user's extra instructions for the summary: ${instructions.trim()}`] : []),
  ].join("\n")
}

/**
 * Bản tóm tắt không có nháp <analysis>. Câu trả lời không có các thẻ thì được lấy nguyên;
 * một <analysis> không bao giờ đóng nghĩa là câu trả lời bị cắt ngang (undefined).
 */
export function formatCompactSummary(text: string): string | undefined {
  const opened = text.indexOf("<analysis>")
  if (opened >= 0 && text.indexOf("</analysis>", opened) < 0) return undefined
  const withoutAnalysis = text.replace(/<analysis>[\s\S]*?<\/analysis>/g, "")
  const summary = /<summary>([\s\S]*?)(?:<\/summary>|$)/.exec(withoutAnalysis)
  const body = (summary ? summary[1]! : withoutAnalysis).trim()
  return body || undefined
}

const isRealUser = (m: ModelMessage) => m.role === "user"

/** Các lượt: mỗi lượt bắt đầu ở một tin nhắn người dùng; tool call và kết quả của chúng nằm cùng một lượt. */
export function splitTurns(messages: readonly ModelMessage[]): ModelMessage[][] {
  const turns: ModelMessage[][] = []
  for (const message of messages) {
    if (isRealUser(message) || turns.length === 0) turns.push([message])
    else turns.at(-1)!.push(message)
  }
  return turns
}

/** Chi phí của một ảnh (Anthropic: khoảng 1.6k token cho ảnh 1092×1092). */
export const IMAGE_TOKENS = 1600

/** Kích thước ước tính của các tin nhắn; một ảnh tính là IMAGE_TOKENS, không tính theo chuỗi base64 của nó. */
export const tokensOf = (messages: readonly ModelMessage[]) => {
  let images = 0
  const text = JSON.stringify(messages, function (this: Record<string, unknown>, key, value) {
    // Chỉ phần base64 của một part ảnh (ảnh người dùng, image-data/media/file của tool, phần
    // `{ type: "data", data }` có gắn thẻ của một file part), không phải mọi "data" dài.
    const imagePart =
      this.type === "image" || this.type === "image-data" || this.type === "media" || this.type === "file" || this.type === "data" || "mediaType" in this
    if (imagePart && (key === "image" || key === "data") && typeof value === "string" && value.length > 1000) {
      images++
      return ""
    }
    return value
  })
  return estimateTokens(text) + images * IMAGE_TOKENS
}

type ResultPart = { type: string; toolName?: string; toolCallId?: string; output?: { type?: string; value?: unknown } }

function firstLine(output: ResultPart["output"]): string | undefined {
  const value = output?.value
  if (typeof value === "string") return value.split("\n", 1)[0]
  if (output?.type === "content" && Array.isArray(value)) {
    const text = (value as { type?: string; text?: string }[]).find((p) => p?.type === "text")?.text
    return text?.split("\n", 1)[0]
  }
  return undefined
}

const isPrunedError = (output: ResultPart["output"]) => typeof output?.value === "string" && output.value.endsWith(PRUNED_ERROR_TEXT)

/** Thay các tool result lớn nằm ngoài `keepTurns` lượt cuối bằng một dòng giữ chỗ. */
/** Khối `<subagent_meta>` của một kết quả spawn_subagent, nếu có. */
function subagentMeta(output: unknown): string | undefined {
  const value = (output as { value?: unknown } | undefined)?.value
  if (typeof value !== "string") return undefined
  return /<subagent_meta>[\s\S]*?<\/subagent_meta>/.exec(value)?.[0]
}

export function pruneToolResults(messages: readonly ModelMessage[], keepTurns = KEEP_TURNS): { messages: ModelMessage[]; pruned: number } {
  const turns = splitTurns(messages)
  const old = Math.max(0, turns.length - keepTurns)
  let pruned = 0
  const out = turns.flatMap((turn, index) => {
    if (index >= old) return turn
    return turn.map((message) => {
      if (message.role !== "tool") return message
      const content = message.content.map((part) => {
        const p = part as ResultPart
        if (p.type !== "tool-result" || (p.toolName && PROTECTED.has(p.toolName))) return part
        const size = JSON.stringify(p.output ?? "").length
        const head = firstLine(p.output)
        if (size < PRUNE_MIN_CHARS || head?.startsWith(PRUNED_PREFIX) || head?.startsWith(VI_PRUNED_PREFIX) || isPrunedError(p.output)) return part
        pruned++
        // Dòng loaded-tools là cách các lượt sau biết deferred tool nào gọi được;
        // khối metadata của subagent giữ agent_id của nó để send_message còn tìm tới được.
        const meta = subagentMeta(p.output)
        const failed = p.output?.type === "error-text" || p.output?.type === "error-json"
        const value = loadedPrefixOf(head)
          ? `${head}\n${PRUNED_TEXT}`
          : meta
            ? `${PRUNED_TEXT}\n${meta}`
            : failed || head?.startsWith(SOURCE_FAILED_PREFIX)
              ? `${head ? `${head.slice(0, PRUNED_ERROR_HEAD_CHARS)}\n` : ""}${PRUNED_ERROR_TEXT}`
              : p.toolName?.startsWith("mcp__") && p.toolCallId
                ? prunedEvidence(p.toolCallId)
                : PRUNED_TEXT
        return { ...part, output: { type: failed ? "error-text" : "text", value } } as typeof part
      })
      return { ...message, content } as ModelMessage
    })
  })
  return { messages: out, pruned }
}

/** Các skill có nội dung đã được nạp bằng load_skill (đầu vào của tool call, và danh sách của lần nén trước). */
function loadedSkills(messages: readonly ModelMessage[]): string[] {
  const names = new Set<string>()
  for (const m of messages) {
    if (isCompactMarker(m)) for (const name of compactCarry(m).skills) names.add(name)
    if (m.role !== "assistant" || typeof m.content === "string") continue
    for (const p of m.content) {
      if (p.type === "tool-call" && p.toolName === "load_skill") {
        const name = (p.input as { name?: unknown })?.name
        if (typeof name === "string") names.add(name)
      }
    }
  }
  return [...names]
}

export interface CompactOptions {
  /** Số token của request gần nhất (usage của provider), hoặc undefined để ước tính. */
  contextTokens?: number
  /** Các giới hạn của model (contextLimits); undefined → không có ngưỡng tự động (chỉ thủ công) và không giới hạn phần đuôi. */
  limits?: ContextLimits
  /** /compact thủ công: tóm tắt cả khi dưới ngưỡng. */
  manual?: boolean
  /**
   * Tóm tắt khi lịch sử đã cắt tỉa vẫn lớn ít nhất chừng này, thay cho ngưỡng
   * tự động (idle compaction: 200k trên cửa sổ 1M thấp hơn nhiều so với ngưỡng đó).
   */
  summarizeAbove?: number
  instructions?: string
  /** Tóm tắt phần đầu (mọi thứ trừ các lượt được giữ). Ném lỗi khi thất bại. */
  summarize: (head: ModelMessage[], instructions?: string) => Promise<string>
  /** Được gọi ngay trước khi gửi request tóm tắt (nó tốn một request). */
  onSummarize?: () => void
}

export interface CompactResult {
  messages: ModelMessage[]
  before: number
  after: number
  pruned: number
  summary?: string
  /** Lý do tóm tắt thất bại (việc cắt tỉa, nếu có, vẫn được áp dụng). */
  error?: string
}

/** Co giãn context đo được theo mức lịch sử đã thu nhỏ (system và tool không đổi). */
function scaled(before: number, from: readonly ModelMessage[], to: readonly ModelMessage[]) {
  const a = tokensOf(from)
  const b = tokensOf(to)
  const fixed = Math.max(0, before - a)
  return Math.round(fixed + b)
}

/**
 * Các file đính kèm bằng `@` (mentions.ts) nằm ngoài `keepTurns` lượt cuối bị mất nội dung
 * (đường dẫn, số dòng và mtime vẫn giữ). Chỉ khi việc đó tiết kiệm ít nhất `minTokens`: mỗi lần viết lại lịch sử
 * cũ làm mất prefix cache của provider, nên nó được làm theo đợt (PRUNE_MINIMUM của
 * opencode là 20k). `0` cắt tỉa bất cứ thứ gì có (khi nén).
 */
export function pruneAttachments(messages: readonly ModelMessage[], minTokens = ATTACHMENT_PRUNE_TOKENS, keepTurns = KEEP_TURNS): { messages: ModelMessage[]; pruned: number } {
  const turns = splitTurns(messages)
  const old = turns.slice(0, Math.max(0, turns.length - keepTurns)).reduce((n, t) => n + t.length, 0)
  // Một stub "unchanged, see above" sau đó vẫn trỏ tới nội dung này: nó được giữ.
  const stubbedAt = new Map<string, number>()
  messages.forEach((message, index) => {
    for (const text of attachmentsOf(message)) {
      const key = attachmentKey(text)
      if (key && attachmentAttrs(text)?.da_gui) stubbedAt.set(key, index)
    }
  })
  let pruned = 0
  let saved = 0
  const out = messages.map((message, index) => {
    if (index >= old || message.role !== "user" || typeof message.content === "string" || attachmentsOf(message).length === 0) return message
    const content = message.content.map((part) => {
      const cleared = part.type === "text" ? clearedAttachment(part.text) : undefined
      if (!cleared || part.type !== "text") return part
      if ((stubbedAt.get(attachmentKey(part.text) ?? "") ?? -1) > index) return part
      pruned++
      saved += estimateTokens(part.text) - estimateTokens(cleared)
      return { ...part, text: cleared }
    })
    return { ...message, content } as ModelMessage
  })
  if (pruned === 0 || saved < minTokens) return { messages: [...messages], pruned: 0 }
  return { messages: out, pruned }
}

/** Trước một request: xóa các đính kèm cũ khi chúng cộng dồn đủ nhiều (pruneAttachments). */
export function pruneAttachmentsForRequest(history: readonly ModelMessage[], contextTokens: number | undefined) {
  const { messages, pruned } = pruneAttachments(history)
  if (pruned === 0) return undefined
  return { messages, pruned, contextTokens: contextTokens === undefined ? undefined : scaled(contextTokens, history, messages) }
}

/**
 * Bước khẩn cấp cho các lượt mà việc nén giữ lại (#335): khi riêng chúng đã vượt phần được chia của
 * cửa sổ context, mọi tool result lớn ở đó chỉ giữ phần đầu và phần cuối kèm một ghi chú. Cặp tool-call/result
 * được giữ nguyên; dòng loaded-tools, metadata của subagent, lỗi và các tool được bảo vệ không bị động tới.
 * Kết quả mà model đã đọc lại bằng read_result không bị cắt lần nữa, nên việc nén không thể lặp vòng
 * "cắt → read_result → cắt".
 */
export function shrinkRecentResults(messages: readonly ModelMessage[], maxChars = TAIL_RESULT_MAX_CHARS): { messages: ModelMessage[]; shrunk: number } {
  let shrunk = 0
  const out = messages.map((message) => {
    if (message.role !== "tool") return message
    const content = message.content.map((part) => {
      const p = part as ResultPart
      if (p.type !== "tool-result" || (p.toolName && (PROTECTED.has(p.toolName) || p.toolName === "read_result"))) return part
      if (p.output?.type !== "text" && p.output?.type !== "json") return part
      const text = typeof p.output.value === "string" ? p.output.value : JSON.stringify(p.output.value)
      const head = firstLine(p.output)
      if (
        text.length <= maxChars ||
        head?.startsWith(SHRUNK_PREFIX) ||
        head?.startsWith(PRUNED_PREFIX) ||
        head?.startsWith(VI_PRUNED_PREFIX) ||
        loadedPrefixOf(head) ||
        subagentMeta(p.output)
      )
        return part
      shrunk++
      const id = p.toolName?.startsWith("mcp__") ? p.toolCallId : undefined
      const tailChars = Math.floor(maxChars * SHRUNK_TAIL_SHARE)
      const start = text.slice(0, maxChars - tailChars)
      const end = text.slice(text.length - tailChars)
      return { ...part, output: { type: "text", value: `${shrunkNote(id, start.length, end.length, text.length)}\n${start}${SHRUNK_GAP}${end}` } } as typeof part
    })
    return { ...message, content } as ModelMessage
  })
  return { messages: out, shrunk }
}

export async function compactHistory(history: readonly ModelMessage[], opts: CompactOptions): Promise<CompactResult> {
  const before = opts.contextTokens ?? tokensOf(history)
  const tools = pruneToolResults(history)
  const files = pruneAttachments(tools.messages, 0)
  const prunedMessages = files.messages
  const pruned = tools.pruned + files.pruned
  const afterPrune = scaled(before, history, prunedMessages)
  const base: CompactResult = { messages: prunedMessages, before, after: afterPrune, pruned }
  const summarizeAbove = opts.summarizeAbove ?? opts.limits?.threshold
  if (!opts.manual && summarizeAbove !== undefined && afterPrune < summarizeAbove) return base

  const turns = splitTurns(prunedMessages)
  let keep = KEEP_TURNS
  const tailShare = opts.limits ? opts.limits.window * TAIL_MAX_SHARE : Infinity
  if (tokensOf(turns.slice(-keep).flat()) > tailShare) keep = 1
  // Ngay cả một lượt được giữ cũng quá lớn: cắt các kết quả lớn của nó còn phần đầu, giữ lại cách lấy lại.
  let tail = turns.slice(-keep).flat()
  let shrunk = 0
  if (tokensOf(tail) > tailShare) ({ messages: tail, shrunk } = shrinkRecentResults(tail))
  // Quá ngắn để tóm tắt: chỉ đáng báo khi người dùng yêu cầu, trừ khi việc cắt kết quả đã có tác dụng.
  if (turns.length <= keep) {
    if (shrunk === 0) return { ...base, error: opts.manual && turns.length > 0 ? "Hội thoại còn quá ngắn để tóm tắt." : undefined }
    const messages = [...turns.slice(0, -keep).flat(), ...tail]
    return { messages, before, after: scaled(before, history, messages), pruned: pruned + shrunk }
  }
  const head = turns.slice(0, -keep).flat()

  let summary: string
  opts.onSummarize?.()
  try {
    summary = (await opts.summarize(head, opts.instructions)).trim()
  } catch (error) {
    return { ...base, error: error instanceof Error ? error.message : String(error) }
  }
  if (!summary) return { ...base, error: "Model trả về bản tóm tắt rỗng." }

  const carry = {
    tools: loadedTools(history),
    skills: loadedSkills(head),
    todos: currentTodos(history),
  }
  // Một stub file "unchanged, see above" được giữ có thể trỏ vào phần đầu đã được tóm tắt.
  const messages = withoutOrphanStubs([...compactPair(summary, carry), ...tail])
  return { messages, before, after: scaled(before, history, messages), pruned: pruned + shrunk, summary }
}

/** Lượt kế tiếp có nên nén trước hay không. */
export function shouldAutoCompact(opts: { contextTokens: number; limits?: ContextLimits; floor?: number; failures: number; disabled: boolean }) {
  if (opts.disabled || !opts.limits || opts.failures >= MAX_AUTO_FAILURES) return false
  if (opts.contextTokens < opts.limits.threshold) return false
  // Đã nén nhưng vẫn lớn: chờ tăng trưởng thật sự, nếu không mỗi lượt sẽ lại tốn phí —
  // nhưng không quá một nửa khoảng trống còn lại dưới (window − reserve): với ngưỡng sát
  // cửa sổ context, 10% của cửa sổ 1M sẽ nằm vượt ra ngoài chính cửa sổ đó.
  if (opts.floor !== undefined) {
    const room = opts.limits.window - opts.limits.reserve - opts.floor
    const growth = Math.min(opts.limits.window * RECOMPACT_GROWTH_SHARE, Math.max(0, room / 2))
    if (opts.contextTokens < opts.floor + growth) return false
  }
  return true
}
