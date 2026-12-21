import type { AgentEvent } from "../core/events"
import { short } from "./ui/bar"

/**
  * Phần chia prompt-cache của provider cho các request của agent chính, dùng cho /context và ghi chú hết hạn cache.
  * `input` là toàn bộ prompt (mọi SDK provider chúng tôi phát hành đều tính lượt đọc và ghi cache vào đó); mỗi phần
  * chỉ được đặt khi provider báo nó — không bao giờ đoán.
 */
export interface RequestCache {
  /** Thời điểm usage của request trả về (ms). */
  at: number
  input: number
  cacheRead?: number
  cacheWrite?: number
  /** Phần input không đọc từ cache cũng không ghi vào cache. */
  noCache?: number
  /** Các tool mà request khai báo, theo thứ tự đã gửi. */
  tools?: string[]
  /** Các tool của nó khác với request trước thế nào: toàn bộ prompt được cache lại từ phần tool trở đi. */
  toolChange?: ToolChange
}

/** Danh sách tool của một request so với của request trước. Bất cứ gì khác danh sách cũ đều ghi lại toàn bộ cache. */
export interface ToolChange {
  added: string[]
  removed: string[]
  /** Các tool mà cả hai request đều gửi nằm theo thứ tự khác. */
  moved: boolean
}

/** Mọi request trong lượt cuối của agent chính, cộng dồn. */
export interface TurnCache {
  requests: number
  input: number
  /** Undefined khi có bất kỳ request nào của lượt không báo phần không cache của nó. */
  uncached?: number
}

type StepUsage = Extract<AgentEvent, { type: "step-usage" }>

/** `previous`: request trước đó, của cùng prompt (state.lastRequest; bị xoá sau một lần compaction hoặc đổi model). */
export function requestCache(event: StepUsage, at: number, previous?: RequestCache): RequestCache {
  const change = toolChange(previous?.tools, event.tools)
  return {
    at,
    input: event.inputTokens,
    ...(event.cachedInputTokens !== undefined ? { cacheRead: event.cachedInputTokens } : {}),
    ...(event.cacheWriteTokens !== undefined ? { cacheWrite: event.cacheWriteTokens } : {}),
    ...(event.noCacheTokens !== undefined ? { noCache: event.noCacheTokens } : {}),
    ...(event.tools ? { tools: event.tools } : {}),
    ...(change ? { toolChange: change } : {}),
  }
}

/** Undefined khi một trong hai danh sách không biết, hoặc cả hai giống nhau, cùng thứ tự. */
export function toolChange(previous: readonly string[] | undefined, next: readonly string[] | undefined): ToolChange | undefined {
  if (!previous || !next) return undefined
  const before = new Set(previous)
  const after = new Set(next)
  const added = next.filter((n) => !before.has(n))
  const removed = previous.filter((n) => !after.has(n))
  // Các tool mà cả hai request đều gửi, theo thứ tự của từng request.
  const was = previous.filter((n) => after.has(n))
  const now = next.filter((n) => before.has(n))
  const moved = was.some((n, i) => now[i] !== n)
  return added.length > 0 || removed.length > 0 || moved ? { added, removed, moved } : undefined
}

/** Lượt cho đến giờ cộng thêm một request; `turn` undefined thì bắt đầu một lượt mới. */
export function addToTurn(turn: TurnCache | undefined, request: RequestCache): TurnCache {
  const first = turn === undefined
  const uncached = first ? request.noCache : turn.uncached === undefined || request.noCache === undefined ? undefined : turn.uncached + request.noCache
  return { requests: (turn?.requests ?? 0) + 1, input: (turn?.input ?? 0) + request.input, ...(uncached !== undefined ? { uncached } : {}) }
}

/** Provider đã cho thấy nó cache prompt của cuộc hội thoại này: nó đã đọc hoặc ghi một phần prompt. */
export const cacheSeen = (request: RequestCache | undefined) => !!request && ((request.cacheRead ?? 0) > 0 || (request.cacheWrite ?? 0) > 0)

export interface ExpiryInput {
  now: number
  lastRequest: RequestCache | undefined
  /** Thời gian sống cache của provider (core/cache-ttl.ts); undefined = không biết, không bao giờ cảnh báo. */
  ttl: number | undefined
  /** Một lượt hoặc một lần compaction đang chạy: cache đang được dùng ngay lúc này. */
  busy: boolean
  /** Kích thước request kế tiếp, như thanh trạng thái hiển thị. */
  contextTokens: number | undefined
}

/**
  * Ghi chú dưới prompt khi cache có lẽ đã hết hạn: request kế tiếp lại phải trả tiền cho toàn bộ prompt
  * của nó. Chỉ dành cho provider có thời gian sống đã biết và đã cho thấy nó cache cuộc hội thoại này.
 */
export function cacheExpiryNotice(input: ExpiryInput): string | undefined {
  const r = input.lastRequest
  if (input.busy || input.ttl === undefined || !r || !cacheSeen(r)) return undefined
  const idle = input.now - r.at
  if (idle < input.ttl) return undefined
  const size = input.contextTokens ?? r.input
  return `Cache có thể đã hết hạn (${Math.floor(idle / 60_000)} phút không gửi, TTL ${Math.round(input.ttl / 60_000)} phút): lượt tới gửi ~${short(size)} token uncached · /compact để giảm`
}

const names = (list: readonly string[]) => (list.length > 3 ? `${list.slice(0, 3).join(", ")} +${list.length - 3}` : list.join(", "))

/** Một dòng cho /context: vì sao request đã ghi lại toàn bộ prompt của nó vào cache. */
export function toolChangeText(change: ToolChange): string {
  const what = [
    change.added.length > 0 ? `thêm ${names(change.added)}` : "",
    change.removed.length > 0 ? `bớt ${names(change.removed)}` : "",
    change.moved ? "đổi thứ tự tool" : "",
  ].filter(Boolean)
  return `Request này đổi danh sách tool so với request trước (${what.join("; ")}): tool đứng đầu prompt nên provider ghi cache lại từ đầu.`
}