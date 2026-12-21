import type { LanguageModelMiddleware } from "ai"
import type { ModelMessage } from "ai"
import { isContextOverflow, tokensOf } from "./compact"
import { groupDigits } from "./subagents/result"

/**
 * Retry cho request model, theo loại lỗi (opencode `session/retry.ts`; Claude Code
 * cũng làm vậy): cả hai đều tắt retry riêng của SDK và tự chạy retry của mình,
 * vì SDK retry mọi lỗi 429 như nhau, chờ trong im lặng, và bỏ mất RetryInfo
 * của Gemini. Stream được tạo với `maxRetries: 0` và được bọc bằng middleware này.
 *
 * - hạn mức theo ngày, key/request sai, tràn ngữ cảnh: không bao giờ retry (không giúp được gì);
 * - rate limit theo phút: chờ đúng thời gian provider yêu cầu (RetryInfo, retry-after, "try again
 *   in 20s"), tối đa {@link MAX_WAIT_MS}, {@link RATE_RETRIES} lần;
 * - quá tải, 5xx, lỗi mạng: 2s·2ⁿ⁻¹ cộng thêm tối đa 25% jitter, tối đa 30s, {@link RETRIES} lần.
 *
 * Chỉ request được retry, trước khi có gì được stream: một bước đã chạy thì không bao giờ
 * bị lặp lại, nên các bước trước và các tool call không chạy hai lần.
 */

export const RETRIES = 4
export const RATE_RETRIES = 2
/** Thời gian chờ dài hơn mức này thì được báo lại thay vì ngủ chờ. */
export const MAX_WAIT_MS = 60_000
const BASE_MS = 2_000
const CAP_MS = 30_000

export type FailureKind = "daily-quota" | "rate-limit" | "overloaded" | "network" | "fatal"

export interface Failure {
  kind: FailureKind
  /** Thời gian chờ mà provider yêu cầu, khi nó có nói. */
  delayMs?: number
  /** Lý do ngắn bằng tiếng Việt cho UI. */
  label: string
}

export interface RetryNotice {
  /** Số thứ tự retry, đếm từ 1. */
  attempt: number
  max: number
  delayMs: number
  /** Thời điểm lần thử tiếp theo bắt đầu (epoch ms): thời gian chờ thực sự được ngủ, dùng cho đếm ngược. */
  until: number
  label: string
}

export interface RetryOptions {
  /** Số lần retry tầng truyền tải do nơi gọi chỉ định rõ; bằng 0 thì tắt tầng retry này. */
  maxRetries?: number
  onRetry?: (notice: RetryNotice) => void
  /** Kích thước ước tính của request, để nhận ra request quá lớn so với hạn mức theo phút. */
  requestTokens?: () => number
  /** Được inject trong test. Phải reject khi signal bị abort. */
  sleep?: (ms: number, signal?: AbortSignal) => Promise<void>
  random?: () => number
}

interface ErrorShape {
  name?: string
  message?: string
  statusCode?: number
  responseBody?: string
  responseHeaders?: Record<string, string>
  isRetryable?: boolean
  lastError?: unknown
  cause?: unknown
}

const DAILY = /PerDay|per[ _-]?day|insufficient_quota|\b(TPD|RPD)\b|daily (limit|quota)/i
const RATE = /\b429\b|RESOURCE_EXHAUSTED|rate.?limit|too many requests|quota/i
const OVERLOADED = /overloaded|UNAVAILABLE|temporarily unavailable|try again later/i
const NETWORK = /fetch failed|ECONNRESET|ECONNREFUSED|ETIMEDOUT|EAI_AGAIN|ENOTFOUND|socket|network|terminated|other side closed/i
const RETRY_STATUS = new Set([408, 409, 425, 500, 502, 503, 504, 529])

export function classifyFailure(error: unknown): Failure {
  const e = (error ?? {}) as ErrorShape
  if (e.name === "AI_RetryError" && e.lastError) return classifyFailure(e.lastError)
  if (e.name === "AbortError") return { kind: "fatal", label: "đã huỷ" }
  const status = e.statusCode
  const text = `${e.message ?? ""} ${e.responseBody ?? ""}`
  if (isContextOverflow(text)) return { kind: "fatal", label: "hội thoại quá dài cho model" }
  if (status === 429 || (status === undefined && RATE.test(text) && !NETWORK.test(text))) {
    if (DAILY.test(text)) return { kind: "daily-quota", label: "hết quota ngày" }
    return { kind: "rate-limit", delayMs: requestedDelay(e), label: "bị giới hạn tốc độ (429)" }
  }
  // Một phản hồi 2xx mà stream sau đó bị đứt ("Failed to process successful response" của SDK với
  // cause kiểu "terminated"): kết nối rớt giữa chừng sau khi provider đã nhận
  // request (18/12: một lượt gpt-6-luna và, ngày 03/12, một subagent nemotron đã chết vì lỗi này sau 10 tool
  // call). Chỉ khi cause là lỗi mạng: một phản hồi 200 có JSON hoặc schema không parse được thì lần nào cũng lỗi như nhau.
  if (status !== undefined && status >= 200 && status < 300) {
    const cause = (e.cause ?? {}) as ErrorShape
    if (NETWORK.test(`${cause.name ?? ""} ${cause.message ?? ""}`)) return { kind: "network", label: "kết nối bị ngắt giữa chừng" }
  }
  if (status !== undefined) {
    if (RETRY_STATUS.has(status) || (status >= 500 && status < 600)) return { kind: "overloaded", label: `provider lỗi tạm thời (${status})` }
    if (e.isRetryable === true) return { kind: "overloaded", label: `provider lỗi tạm thời (${status})` }
    return { kind: "fatal", label: `lỗi ${status}` }
  }
  if (OVERLOADED.test(text)) return { kind: "overloaded", label: "provider quá tải" }
  if (NETWORK.test(text) || NETWORK.test(String((e.cause as ErrorShape | undefined)?.message ?? ""))) return { kind: "network", label: "lỗi mạng" }
  return { kind: "fatal", label: "lỗi không thử lại được" }
}

/**
 * Hạn mức input token theo phút của Gemini từ một lỗi 429 ("…input_token_count, limit: 250000",
 * quotaId "…InputTokensPerModelPerMinute…"); undefined với mọi giới hạn khác.
 */
export function inputTokensPerMinute(error: unknown): number | undefined {
  const e = (error ?? {}) as ErrorShape
  const text = `${e.message ?? ""} ${e.responseBody ?? ""}`
  if (!/input_token_count|InputTokensPer\w*Minute/i.test(text)) return undefined
  const limit = /limit:\s*(\d+)/.exec(text) ?? /"quotaValue"\s*:\s*"(\d+)"/.exec(text)
  return limit ? Number(limit[1]) : undefined
}

/** Một request chứa nhiều input token hơn mức gói cho phép mỗi phút: chờ không giúp được gì. */
export class RequestOverQuota extends Error {
  override name = "RequestOverQuota"
  constructor(tokens: number, limit: number) {
    super(
      `Request khoảng ${groupDigits(tokens)} token, vượt giới hạn ${groupDigits(limit)} token đầu vào mỗi phút của gói (429), nên chờ cũng không gửi được. Vào /config → Ngưỡng tự nén → Trần theo token (thấp hơn ${groupDigits(limit)}), rồi /compact; hoặc đổi model.`,
    )
  }
}

/** RetryInfo.retryDelay (Gemini), retry-after-ms / retry-after, hoặc "try again in 1m30s" (Groq, OpenAI). */
export function requestedDelay(e: ErrorShape): number | undefined {
  const body = e.responseBody ?? ""
  const info = /"retryDelay"\s*:\s*"(\d+(?:\.\d+)?)s"/.exec(body)
  if (info) return Math.round(Number(info[1]) * 1000)
  const headers = lowerKeys(e.responseHeaders)
  const ms = Number(headers["retry-after-ms"])
  if (Number.isFinite(ms) && ms >= 0 && headers["retry-after-ms"] !== undefined) return ms
  const after = headers["retry-after"]
  if (after !== undefined) {
    const seconds = Number(after)
    if (Number.isFinite(seconds)) return Math.max(0, seconds * 1000)
    const date = Date.parse(after)
    if (Number.isFinite(date)) return Math.max(0, date - Date.now())
  }
  const spoken = /try again in\s*(?:(\d+)m)?\s*(\d+(?:\.\d+)?)?\s*(ms|s)?/i.exec(`${e.message ?? ""} ${body}`)
  if (spoken && (spoken[1] || spoken[2])) {
    const minutes = Number(spoken[1] ?? 0)
    const value = Number(spoken[2] ?? 0)
    return Math.round(minutes * 60_000 + (spoken[3] === "ms" ? value : value * 1000))
  }
  return undefined
}

function lowerKeys(headers: Record<string, string> | undefined): Record<string, string> {
  const out: Record<string, string> = {}
  for (const [key, value] of Object.entries(headers ?? {})) out[key.toLowerCase()] = value
  return out
}

export function backoff(attempt: number, random: () => number = Math.random): number {
  const base = Math.min(CAP_MS, BASE_MS * 2 ** (attempt - 1))
  return Math.min(CAP_MS, Math.round(base * (1 + 0.25 * random())))
}

function retriesFor(kind: FailureKind): number {
  if (kind === "rate-limit") return RATE_RETRIES
  if (kind === "overloaded" || kind === "network") return RETRIES
  return 0
}

/** Test đặt OPENTRADING_RETRY_SCALE=0 để retry không ngủ chờ. */
const scale = () => {
  const value = Number(process.env.OPENTRADING_RETRY_SCALE ?? "1")
  return Number.isFinite(value) && value >= 0 ? value : 1
}

/** Thời gian {@link abortableSleep} thực sự chờ cho `ms`. */
export const sleptMs = (ms: number) => ms * scale()

export function abortableSleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const abort = () => {
      clearTimeout(timer)
      reject(signal?.reason ?? new DOMException("Aborted", "AbortError"))
    }
    if (signal?.aborted) return abort()
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", abort)
      resolve()
    }, sleptMs(ms))
    signal?.addEventListener("abort", abort, { once: true })
  })
}

/** Chạy `call`, retry những gì {@link classifyFailure} cho là có thể thành công về sau. */
export async function withRetries<T>(call: () => PromiseLike<T>, signal: AbortSignal | undefined, opts: RetryOptions = {}): Promise<T> {
  const sleep = opts.sleep ?? abortableSleep
  for (let attempt = 1; ; attempt++) {
    try {
      return await call()
    } catch (error) {
      if (signal?.aborted) throw error
      const failure = classifyFailure(error)
      if (failure.kind === "rate-limit" && opts.requestTokens) {
        const limit = inputTokensPerMinute(error)
        const tokens = limit === undefined ? 0 : opts.requestTokens()
        if (limit !== undefined && tokens > limit) throw new RequestOverQuota(tokens, limit)
      }
      const max = Math.min(retriesFor(failure.kind), opts.maxRetries ?? Infinity)
      if (attempt > max) throw error
      const delayMs = failure.kind === "rate-limit" && failure.delayMs !== undefined ? failure.delayMs : backoff(attempt, opts.random)
      if (delayMs > MAX_WAIT_MS) throw error
      // Một hàm sleep được inject chờ đúng thời gian được truyền vào; hàm mặc định thì được co giãn theo tỉ lệ (test).
      const until = Date.now() + (opts.sleep ? delayMs : sleptMs(delayMs))
      opts.onRetry?.({ attempt, max, delayMs, until, label: failure.label })
      await sleep(delayMs, signal)
    }
  }
}

/** Middleware retry request model (generate hoặc stream) trước khi có gì được stream. */
export function retryMiddleware(opts: RetryOptions = {}): LanguageModelMiddleware {
  return {
    wrapGenerate: ({ doGenerate, params }) => withRetries(doGenerate, params.abortSignal, { ...opts, requestTokens: () => promptTokens(params) }),
    wrapStream: ({ doStream, params }) => withRetries(doStream, params.abortSignal, { ...opts, requestTokens: () => promptTokens(params) }),
  }
}

/** Input ước tính của một request: prompt của nó (ảnh tính theo chi phí token) và schema của các tool. */
const promptTokens = (params: { prompt: unknown; tools?: unknown }) =>
  tokensOf(params.prompt as ModelMessage[]) + tokensOf([{ role: "user", content: JSON.stringify(params.tools ?? []) }])

/** Thời gian chờ theo cách UI hiển thị. */
export function retryText(notice: Pick<RetryNotice, "attempt" | "max" | "delayMs" | "label">): string {
  const seconds = Math.max(1, Math.round(notice.delayMs / 1000))
  return `Model ${notice.label}: thử lại sau ${seconds}s (lần ${notice.attempt}/${notice.max}). Esc để dừng.`
}

/** Một dòng cho người dùng khi đã hết lượt retry hoặc không thể retry. */
export function describeFailure(error: unknown): string | undefined {
  const failure = classifyFailure(error)
  if (failure.kind === "daily-quota") return "Model đã hết quota trong ngày (429). Đổi model bằng /model hoặc chờ quota reset."
  if (failure.kind === "rate-limit") {
    if (failure.delayMs === undefined) return "Hết quota hoặc bị giới hạn tốc độ (429). Thử lại sau hoặc đổi model."
    return `Model đang bị giới hạn tốc độ (429). Provider yêu cầu chờ khoảng ${Math.ceil(failure.delayMs / 1000)} giây. Thử lại sau hoặc đổi model.`
  }
  return undefined
}
