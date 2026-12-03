/**
 * How long a provider keeps a conversation's prompt cache with no request, where that is known.
 *
 * - Anthropic: cache_control "ephemeral" lives 5 minutes, refreshed by each hit (requestFor marks it).
 * - Gemini (implicit caching): the same 5-minute default.
 * - OpenRouter passes the model's own provider cache through: by the model id's vendor.
 *
 * Anything else is undefined: OpenAI keeps a prefix 5–10 minutes up to an hour, DeepSeek's disk cache
 * holds for hours, smaller hosts say nothing. A wrong number would only cry wolf, so no warning there.
 */
export const DEFAULT_CACHE_TTL_MS = 5 * 60_000

const BY_NPM: Record<string, number> = {
  "@ai-sdk/anthropic": DEFAULT_CACHE_TTL_MS,
  "@ai-sdk/google": DEFAULT_CACHE_TTL_MS,
}

const BY_VENDOR: Record<string, number> = {
  anthropic: DEFAULT_CACHE_TTL_MS,
  google: DEFAULT_CACHE_TTL_MS,
}

export function cacheTtlMs(npm: string | undefined, model: string | undefined): number | undefined {
  if (npm && BY_NPM[npm] !== undefined) return BY_NPM[npm]
  if (npm === "@openrouter/ai-sdk-provider" && model) return BY_VENDOR[model.split("/")[0]!.toLowerCase()]
  return undefined
}
