import type { AgentEvent } from "../core/events"
import { short } from "./ui/bar"

/**
 * The provider's prompt-cache split of the main agent's requests, for /context and the cache-expiry note.
 * `input` is the whole prompt (every SDK provider we ship counts cache reads and writes in it); each part
 * is set only when the provider reports it — never guessed.
 */
export interface RequestCache {
  /** When the request's usage came back (ms). */
  at: number
  input: number
  cacheRead?: number
  cacheWrite?: number
  /** Input neither read from nor written to the cache. */
  noCache?: number
  /** The tools the request declared, in the order sent. */
  tools?: string[]
  /** How its tools differ from the previous request's: the whole prompt is cached again from the tools on. */
  toolChange?: ToolChange
}

/** A request's tool list against the previous one's. Anything but the same list re-writes the whole cache. */
export interface ToolChange {
  added: string[]
  removed: string[]
  /** Tools both requests sent are in another order. */
  moved: boolean
}

/** Every request of the last turn of the main agent, summed. */
export interface TurnCache {
  requests: number
  input: number
  /** Undefined once any request of the turn did not report its uncached part. */
  uncached?: number
}

type StepUsage = Extract<AgentEvent, { type: "step-usage" }>

/** `previous`: the request before, of the same prompt (state.lastRequest; cleared after a compaction or a model change). */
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

/** Undefined when either list is unknown or both are the same, in the same order. */
export function toolChange(previous: readonly string[] | undefined, next: readonly string[] | undefined): ToolChange | undefined {
  if (!previous || !next) return undefined
  const before = new Set(previous)
  const after = new Set(next)
  const added = next.filter((n) => !before.has(n))
  const removed = previous.filter((n) => !after.has(n))
  // The tools both requests sent, in each one's order.
  const was = previous.filter((n) => after.has(n))
  const now = next.filter((n) => before.has(n))
  const moved = was.some((n, i) => now[i] !== n)
  return added.length > 0 || removed.length > 0 || moved ? { added, removed, moved } : undefined
}

/** The turn so far plus one more request; `turn` undefined starts a new turn. */
export function addToTurn(turn: TurnCache | undefined, request: RequestCache): TurnCache {
  const first = turn === undefined
  const uncached = first ? request.noCache : turn.uncached === undefined || request.noCache === undefined ? undefined : turn.uncached + request.noCache
  return { requests: (turn?.requests ?? 0) + 1, input: (turn?.input ?? 0) + request.input, ...(uncached !== undefined ? { uncached } : {}) }
}

/** The provider has shown it caches this conversation's prompt: it read or wrote some of it. */
export const cacheSeen = (request: RequestCache | undefined) => !!request && ((request.cacheRead ?? 0) > 0 || (request.cacheWrite ?? 0) > 0)

export interface ExpiryInput {
  now: number
  lastRequest: RequestCache | undefined
  /** The provider's cache lifetime (core/cache-ttl.ts); undefined = not known, never warn. */
  ttl: number | undefined
  /** A turn or a compaction is running: the cache is being used right now. */
  busy: boolean
  /** The next request's size, as the status bar shows it. */
  contextTokens: number | undefined
}

/**
 * The note under the prompt once the cache has likely expired: the next request pays for its whole prompt
 * again. Only for a provider with a known lifetime that has shown it caches this conversation.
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

/** One line for /context: why the request wrote its whole prompt to the cache again. */
export function toolChangeText(change: ToolChange): string {
  const what = [
    change.added.length > 0 ? `thêm ${names(change.added)}` : "",
    change.removed.length > 0 ? `bớt ${names(change.removed)}` : "",
    change.moved ? "đổi thứ tự tool" : "",
  ].filter(Boolean)
  return `Request này đổi danh sách tool so với request trước (${what.join("; ")}): tool đứng đầu prompt nên provider ghi cache lại từ đầu.`
}