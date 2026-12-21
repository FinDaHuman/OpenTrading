/**
 * Một provider giữ prompt cache của cuộc hội thoại bao lâu khi không có request nào, ở nơi biết được điều đó.
 *
 * - Anthropic: cache_control "ephemeral" sống 5 phút, được làm mới sau mỗi lần trúng (requestFor đánh dấu nó).
 * - Gemini (implicit caching): cùng mặc định 5 phút.
 * - OpenRouter chuyển tiếp cache của chính provider của model: theo vendor trong model id.
 *
 * Mọi trường hợp khác là undefined: OpenAI giữ một prefix 5–10 phút tới một giờ, cache trên đĩa của DeepSeek
 * giữ hàng giờ, các host nhỏ hơn không nói gì. Một con số sai chỉ gây báo động giả, nên ở đó không cảnh báo.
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
