/**
 * Định tuyến provider của OpenRouter (openrouter.ai/docs/features/provider-routing). Một model id trên
 * OpenRouter được nhiều provider phục vụ với mức lượng tử hoá (quantization) và giá khác nhau, và mặc định
 * OpenRouter chọn một provider cho mỗi request và chuyển fallback sang provider khác khi lỗi. Ghim (pin) giữ mọi
 * request của một lần chạy trên cùng provider. Các key là của chính OpenRouter (snake_case), để một khối
 * có thể được sao chép từ tài liệu của họ; chúng đi vào body của request dưới dạng `provider`.
 */
export interface OpenRouterRouting {
  order?: string[]
  only?: string[]
  ignore?: string[]
  allow_fallbacks?: boolean
  require_parameters?: boolean
  quantizations?: string[]
  data_collection?: "allow" | "deny"
  sort?: "price" | "throughput" | "latency"
  zdr?: boolean
  max_price?: { prompt?: number | string; completion?: number | string; image?: number | string; audio?: number | string; request?: number | string }
}

/** config.json `openrouter.routing`: model id → routing; `"*"` áp dụng cho mọi model OpenRouter. */
export type OpenRouterRoutingConfig = Record<string, unknown>

/** Key của khối áp dụng cho mọi model OpenRouter. */
export const ANY_MODEL = "*"

const LISTS = ["order", "only", "ignore", "quantizations"] as const
const FLAGS = ["allow_fallbacks", "require_parameters", "zdr"] as const
const PRICES = ["prompt", "completion", "image", "audio", "request"] as const

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value)

/**
 * Phần hợp lệ của một khối routing. config.json được sửa bằng tay, nên giá trị sai bị
 * bỏ đi thay vì gửi đi: OpenRouter sẽ từ chối toàn bộ request vì nó.
 */
export function cleanRouting(raw: unknown): OpenRouterRouting {
  if (!isRecord(raw)) return {}
  const out: Record<string, unknown> = {}
  for (const key of LISTS) {
    const value = raw[key]
    if (Array.isArray(value)) {
      const items = value.filter((v): v is string => typeof v === "string" && v.trim() !== "").map((v) => v.trim())
      if (items.length > 0) out[key] = items
    }
  }
  for (const key of FLAGS) if (typeof raw[key] === "boolean") out[key] = raw[key]
  if (raw.data_collection === "allow" || raw.data_collection === "deny") out.data_collection = raw.data_collection
  if (raw.sort === "price" || raw.sort === "throughput" || raw.sort === "latency") out.sort = raw.sort
  if (isRecord(raw.max_price)) {
    const price: Record<string, number | string> = {}
    for (const key of PRICES) {
      const value = raw.max_price[key]
      if ((typeof value === "number" && Number.isFinite(value)) || (typeof value === "string" && value.trim() !== "")) price[key] = value
    }
    if (Object.keys(price).length > 0) out.max_price = price
  }
  return out as OpenRouterRouting
}

/**
 * Routing cho `modelId`: khối `"*"`, rồi khối riêng của model đè lên trên (key được đặt
 * cho model sẽ thắng). Undefined khi không có gì áp dụng.
 */
export function routingFor(config: { openrouter?: { routing?: OpenRouterRoutingConfig } }, modelId: string): OpenRouterRouting | undefined {
  const table = config.openrouter?.routing
  if (!isRecord(table)) return undefined
  const merged = { ...cleanRouting(table[ANY_MODEL]), ...cleanRouting(table[modelId]) }
  return Object.keys(merged).length > 0 ? merged : undefined
}

/** Một dòng cho log và kế hoạch eval, ví dụ `order deepseek · không fallback · fp8`. */
export function describeRouting(routing: OpenRouterRouting | undefined): string {
  if (!routing) return "không ghim"
  const parts: string[] = []
  if (routing.order) parts.push(`order ${routing.order.join(",")}`)
  if (routing.only) parts.push(`only ${routing.only.join(",")}`)
  if (routing.ignore) parts.push(`ignore ${routing.ignore.join(",")}`)
  if (routing.allow_fallbacks === false) parts.push("không fallback")
  if (routing.quantizations) parts.push(routing.quantizations.join(","))
  if (routing.sort) parts.push(`sort ${routing.sort}`)
  if (routing.require_parameters) parts.push("require_parameters")
  if (routing.zdr) parts.push("zdr")
  if (routing.data_collection) parts.push(`data_collection ${routing.data_collection}`)
  if (routing.max_price) parts.push("max_price")
  return parts.join(" · ") || "không ghim"
}
