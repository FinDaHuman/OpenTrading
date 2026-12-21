import type { ModelMessage } from "ai"
import { AUTO_BLOCK_PREFIXES, RULE_DENY_PREFIXES, USER_DENY_PREFIXES } from "../permission/denial"
import { stableJson } from "../tools/loop-guard"
import { noticeAlternatives, SOURCE_FAILED_PREFIX } from "../tools/outcome"
import { loadedPrefixOf } from "../tools/search"

/**
 * Các lời gọi thất bại của một lượt cộng lại thành gì, đọc từ các message của lượt: chúng giống
 * nhau trong một bước đang chạy, ở cuối lượt, và trong một session đã lưu.
 *
 * Thấy một lỗi chưa đủ để model báo cáo nó (Failure-Transparent Agents: báo thành công sai
 * trong khoảng một trên năm câu trả lời, dù lỗi nằm trong ngữ cảnh), nên lượt giữ một danh sách
 * dữ liệu nó không lấy được: UI hiển thị danh sách đó bất kể model viết gì, và model được nhắc.
 * LoopGuard chỉ thấy cùng một lời gọi lặp lại; một chuỗi thất bại còn bao gồm cả việc đổi đối số,
 * các lời gọi luân phiên, và các lời gọi không hợp lệ không bao giờ tới được tool.
 */

export type ToolOutcome =
  | "ok"
  | "source-unavailable"
  | "deferred"
  | "invalid-call"
  | "denied"
  | "aborted"
  | "timeout"
  | "rate-limited"
  | "quota"
  | "transport"
  | "tool-error"

/** Số bước liên tiếp chỉ toàn thất bại trước khi model được bảo đổi hướng. */
export const FAILURE_STREAK_NUDGE = 4
/** Sau đó tool bị tắt trong một bước, để lượt kết thúc bằng một câu trả lời. */
export const FAILURE_STREAK_STOP = 8
export interface FailureThresholds { nudge: number; stop: number }

/** Không phải thành công cũng không phải thất bại của chính lời gọi. */
const NEUTRAL = new Set<ToolOutcome>(["deferred", "denied", "aborted"])
/** Lời gọi lẽ ra có thể mang về dữ liệu nhưng đã không. */
const DATA_LOST = new Set<ToolOutcome>(["source-unavailable", "timeout", "rate-limited", "quota", "transport"])

const DEFERRED = /chưa (được nạp|có trong bước)|was not in this step|could not be sent with this step/
// Tiếng Anh trước, sau đó là các văn bản tiếng Việt của những session được lưu trước 20/11/2026.
const DENIED = [
  ...AUTO_BLOCK_PREFIXES,
  ...USER_DENY_PREFIXES,
  ...RULE_DENY_PREFIXES,
  "The user stopped a loop",
  "The tool call was cancelled",
  "Could not run",
  "This call needs the user's confirmation",
  "Người dùng dừng vòng lặp",
  "Lời gọi tool đã bị huỷ",
  "Không chạy được",
  "Lời gọi này cần người dùng xác nhận",
]
const INVALID = /^(Tham số (không hợp lệ|của )|Invalid arguments|The arguments of|Không có tool|No tool "|Model tried to call)/
const ABORTED = /^Đã huỷ|^Cancelled\.|^Stopped\.|^Tool bị ngắt|^Tool interrupted/
const QUOTA = /hết quota|quota is exhausted/
const RATE_LIMITED = /giới hạn tốc độ|rate-limit|Server yêu cầu chờ|asks to wait/i
const TIMEOUT = /quá thời gian|timed out|stopped after \d+s|Hết thời gian/i
// `did not reconnect` và `[HTTP 5xx` là các dòng riêng của MCP client cho server vẫn chết
// sau khi chờ kết nối lại, và cho lỗi 5xx mà nó không retry (mcp/errors.ts, #325).
const TRANSPORT = /lỗi tạm thời|đang lỗi kết nối|chưa kết nối|temporary error|failing to connect|is not connected|did not reconnect|\[HTTP 5\d\d[,\]]|Connection closed|Streamable HTTP|fetch failed|ECONN/

/** Loại của một tool result, dựa vào những gì harness đã ghi trong đó. */
export function classifyOutcome(ok: boolean, text: string): ToolOutcome {
  if (ok) return text.startsWith(SOURCE_FAILED_PREFIX) ? "source-unavailable" : "ok"
  if (loadedPrefixOf(text) || DEFERRED.test(text)) return "deferred"
  if (DENIED.some((prefix) => text.startsWith(prefix))) return "denied"
  if (INVALID.test(text)) return "invalid-call"
  if (ABORTED.test(text)) return "aborted"
  if (QUOTA.test(text)) return "quota"
  if (RATE_LIMITED.test(text)) return "rate-limited"
  if (TIMEOUT.test(text)) return "timeout"
  if (TRANSPORT.test(text)) return "transport"
  return "tool-error"
}

function resultText(output: { type?: string; value?: unknown } | undefined) {
  const value = output?.value
  if (typeof value === "string") return value
  if (Array.isArray(value)) return (value as { type?: string; text?: string }[]).find((p) => p?.type === "text")?.text ?? ""
  return ""
}

/** Data tool: một MCP tool, hoặc một lần đọc web. Shell hay file edit thất bại không phải là thiếu dữ liệu. */
const bringsData = (name: string) => name.startsWith("mcp__") || name.startsWith("web_")

const shortName = (name: string) => name.replace(/^mcp__.+?__/, "")

export interface TurnFailures {
  /** Các tool mà lượt vẫn còn thiếu dữ liệu, theo tên ngắn. */
  gaps: string[]
  /** Số bước liên tiếp, tính tới bước cuối cùng, mà mọi lời gọi đều thất bại. */
  streak: number
  /** Một tool không phải của riêng harness (todo list, tool search, skills) đã trả về thứ gì đó để dựa vào trả lời. */
  usable: boolean
  /** Một data tool (MCP, web) đã trả về dữ liệu: có gaps mà không có cái này thì mọi nguồn đều đã thất bại. */
  fetched: boolean
  /**
   * Các data tool trả về lỗi của chính nó (MCP isError, eval replay miss), theo tên
   * ngắn. Không phải gaps: lời gọi có thể là lỗi của model, nên dòng UI và dataGaps của subagent
   * bỏ chúng ra, nhưng một lượt mà chỉ nhận được những cái này thì không có gì để trả lời (#414).
   */
  errored: string[]
}

/** Các tool vận hành harness, không lấy dữ liệu: việc chúng thành công không phải là thứ để dựa vào trả lời. */
const HARNESS_TOOLS = new Set(["todo_write", "tool_search", "load_skill"])

/** Trên lượt cuối cùng trong `messages` (tính từ user message của nó). */
export function turnFailures(messages: readonly ModelMessage[]): TurnFailures {
  const start = messages.findLastIndex((m) => m.role === "user")
  const inputs = new Map<string, unknown>()
  const missing = new Map<string, { name: string; alternatives: string[] }>()
  const worked = new Set<string>()
  const errored = new Set<string>()
  let streak = 0
  let usable = false
  let fetched = false
  for (const message of messages.slice(start + 1)) {
    if (message.role === "assistant" && Array.isArray(message.content)) {
      for (const part of message.content) if (part.type === "tool-call") inputs.set(part.toolCallId, part.input)
    }
    if (message.role !== "tool") continue
    let failed = false
    let succeeded = false
    for (const part of message.content) {
      if (part.type !== "tool-result") continue
      const output = part.output as { type?: string; value?: unknown }
      const outcome = classifyOutcome(!String(output?.type ?? "").startsWith("error"), resultText(output))
      const key = `${part.toolName}\u0000${stableJson(inputs.get(part.toolCallId))}`
      if (outcome === "ok") {
        succeeded = true
        if (!HARNESS_TOOLS.has(part.toolName)) usable = true
        if (bringsData(part.toolName)) fetched = true
        missing.delete(key)
        worked.add(shortName(part.toolName))
      } else if (!NEUTRAL.has(outcome)) {
        failed = true
        if (outcome === "tool-error" && bringsData(part.toolName)) errored.add(shortName(part.toolName))
        if (DATA_LOST.has(outcome) && bringsData(part.toolName)) {
          missing.set(key, { name: shortName(part.toolName), alternatives: outcome === "source-unavailable" ? noticeAlternatives(resultText(output)) : [] })
        }
      }
    }
    if (succeeded) streak = 0
    else if (failed) streak++
  }
  const gaps = [...missing.values()].filter((gap) => !gap.alternatives.some((name) => worked.has(name))).map((gap) => gap.name)
  return { gaps: [...new Set(gaps)], streak, usable, fetched, errored: [...errored] }
}

/**
 * Câu trả lời mà harness viết khi model không đưa ra câu nào sau mọi lần phục hồi và các nguồn
 * đều thất bại: nó nêu tên những gì còn thiếu và không đưa ra con số nào. Thấy ngày 13/11 (eval m6): cả hai nguồn
 * giá đều chết, model trả lời rỗng ba lần. Các tool trả về lỗi của chính nó
 * (#414) cũng được nêu tên, mà không gọi đó là sự cố ngừng hoạt động.
 */
export function gapsAnswer(gaps: readonly string[], errored: readonly string[] = []): string {
  const names = [...new Set([...gaps, ...errored])]
  // Lỗi của chính tool có thể đến từ câu hỏi (sai mã cổ phiếu hoặc kỳ): không phải sự cố, không chờ.
  const why = gaps.length === 0
    ? "tool báo lỗi"
    : errored.length > 0
      ? "tool báo lỗi, nguồn lỗi hoặc quá thời gian"
      : "nguồn lỗi hoặc quá thời gian"
  const next = gaps.length === 0
    ? "Bạn kiểm tra lại mã hoặc kỳ trong câu hỏi rồi hỏi lại, hoặc hỏi phần dữ liệu khác."
    : "Bạn thử hỏi lại sau ít phút, hoặc hỏi phần dữ liệu khác."
  return [
    `Mình chưa trả lời được câu này vì chưa lấy được dữ liệu cần thiết: ${names.join(", ")} (${why} trong lượt này).`,
    `Mình không đưa ra con số nào cho phần thiếu để tránh sai. ${next}`,
  ].join("\n\n")
}

const remind = (text: string) => `<nhac_nho>\n${text}\n</nhac_nho>`

/** Lời nhắc cho bước tiếp theo, nếu lượt có lời nhắc cần đưa. */
export function failureNudge({ gaps, streak }: Pick<TurnFailures, "gaps" | "streak">, threshold = FAILURE_STREAK_NUDGE): string | undefined {
  const lines = [
    ...(gaps.length > 0 ? [`This turn has not got data from: ${gaps.join(", ")}. When you answer, say plainly what is missing and do not fill in figures for it.`] : []),
    ...(streak === threshold ? [`${streak} steps in a row returned nothing but errors. Try another way, or answer with the data you have.`] : []),
  ]
  return lines.length > 0 ? remind(lines.join("\n")) : undefined
}

export const FAILURE_STREAK_FINAL = remind("Too many steps in a row returned nothing but errors, so tools are off for this step. Answer with the data you have, say plainly what is missing, and do not fill in figures.")

/** Dòng dưới câu trả lời: do harness viết, nên nó giữ nguyên bất kể model đã viết gì. */
export function gapsLine(gaps: readonly string[]) {
  return `! ${gaps.length} nguồn lỗi chưa khắc phục trong lượt này: ${gaps.join(", ")}`
}

/** Cùng dòng đó dưới kết quả của một subagent, thứ mà agent chính đọc. */
export function gapsNote(gaps: readonly string[]) {
  return `! ${gaps.length} failed sources not recovered in this run: ${gaps.join(", ")}`
}
