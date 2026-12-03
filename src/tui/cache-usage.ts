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
}

/** Every request of the last turn of the main agent, summed. */
export interface TurnCache {
  requests: number
  input: number
  /** Undefined once any request of the turn did not report its uncached part. */
  uncached?: number
}

type StepUsage = Extract<AgentEvent, { type: "step-usage" }>

export function requestCache(event: StepUsage, at: number): RequestCache {
  return {
    at,
    input: event.inputTokens,
    ...(event.cachedInputTokens !== undefined ? { cacheRead: event.cachedInputTokens } : {}),
    ...(event.cacheWriteTokens !== undefined ? { cacheWrite: event.cacheWriteTokens } : {}),
    ...(event.noCacheTokens !== undefined ? { noCache: event.noCacheTokens } : {}),
  }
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