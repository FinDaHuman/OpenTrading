import { createAlibaba } from "@ai-sdk/alibaba"
import { createAnthropic } from "@ai-sdk/anthropic"
import { createCerebras } from "@ai-sdk/cerebras"
import { createCohere } from "@ai-sdk/cohere"
import { createDeepInfra } from "@ai-sdk/deepinfra"
import { createGoogleGenerativeAI } from "@ai-sdk/google"
import { createGroq } from "@ai-sdk/groq"
import { createMistral } from "@ai-sdk/mistral"
import { createOpenAI } from "@ai-sdk/openai"
import { createOpenAICompatible } from "@ai-sdk/openai-compatible"
import { createPerplexity } from "@ai-sdk/perplexity"
import { createTogetherAI } from "@ai-sdk/togetherai"
import { createVercel } from "@ai-sdk/vercel"
import { createXai } from "@ai-sdk/xai"
import { createOpenRouter } from "@openrouter/ai-sdk-provider"
import type { LanguageModel } from "ai"
import type { Catalog, CatalogModel, CatalogProvider } from "./catalog"
import { appVersion } from "./build-info"
import { conversationId } from "./conversation"
import { countedFetch } from "./requests"
import { supportsNativeDeferral } from "./tools/native-deferral"
import type { OpenRouterRouting } from "./openrouter-routing"

export type ProviderId = string

type Options = {
  apiKey: string
  baseURL?: string
  name: string
  fetch: typeof globalThis.fetch
  routing?: OpenRouterRouting
  /** Giới hạn output của model (catalog), cho một API cần max_tokens mà SDK không biết được theo id. */
  maxOutput?: number
}

type GeminiContent = { role?: string; parts?: unknown[] }

/**
 * Google SDK biến một tool message và một tin nhắn người dùng ngay sau nó (lời nhắc theo từng bước của chúng ta,
 * prompt tóm tắt khi chạm giới hạn bước) thành hai content `user` liên tiếp. Gemini yêu cầu các lượt
 * luân phiên, và chính Gemini CLI cũng gửi thêm các phần văn bản bên trong lượt function-response,
 * nên các content liền kề cùng role được gộp thành một.
 */
export function mergeGeminiTurns(contents: GeminiContent[]): GeminiContent[] {
  const merged: GeminiContent[] = []
  for (const content of contents) {
    const last = merged.at(-1)
    if (last && content.role && last.role === content.role) last.parts = [...(last.parts ?? []), ...(content.parts ?? [])]
    else merged.push({ ...content, parts: [...(content.parts ?? [])] })
  }
  return merged
}

const geminiFetch = (base: typeof globalThis.fetch) => (async (input: RequestInfo | URL, init?: RequestInit) => {
  if (typeof init?.body === "string" && init.body.includes('"contents"')) {
    try {
      const body = JSON.parse(init.body) as { contents?: GeminiContent[] }
      if (Array.isArray(body.contents)) init = { ...init, body: JSON.stringify({ ...body, contents: mergeGeminiTurns(body.contents) }) }
    } catch {
      // không phải JSON: gửi nguyên như vậy
    }
  }
  return base(input, init)
}) as typeof globalThis.fetch
type Factory = (o: Options) => (modelId: string) => Exclude<LanguageModel, string>

/** Các package AI SDK đóng gói cùng OpenTrading, đánh key theo tên npm mà models.dev dùng. */
const SDK: Record<string, Factory> = {
  "@ai-sdk/openai": (o) => {
    const sdk = createOpenAI(o)
    // Bên thứ ba dùng lại OpenAI SDK thường cài đặt Chat Completions, không phải Responses.
    return o.baseURL ? (id) => sdk.chat(id) : (id) => sdk(id)
  },
  "@ai-sdk/anthropic": (o) => {
    const { routing, ...rest } = o
    if (!isOpenRouterHost(o.baseURL)) return createAnthropic(rest)
    // Anthropic Messages API của OpenRouter (openRouterMessages): một Bearer key, app attribution của nó, provider
    // routing trong body, và namespace tuỳ chọn `anthropic` mà các dấu cache và tool reference dùng.
    return createAnthropic({
      baseURL: o.baseURL,
      authToken: o.apiKey,
      name: "anthropic",
      headers: OPENROUTER_HEADERS,
      fetch: messagesBodyFetch(o.fetch, routing, o.maxOutput),
    })
  },
  "@ai-sdk/google": (o) => createGoogleGenerativeAI({ ...o, fetch: geminiFetch(o.fetch) }),
  "@ai-sdk/groq": (o) => createGroq(o),
  "@ai-sdk/mistral": (o) => createMistral(o),
  "@ai-sdk/xai": (o) => createXai(o),
  "@ai-sdk/deepinfra": (o) => createDeepInfra(o),
  "@ai-sdk/cerebras": (o) => createCerebras(o),
  "@ai-sdk/cohere": (o) => createCohere(o),
  "@ai-sdk/togetherai": (o) => createTogetherAI(o),
  "@ai-sdk/perplexity": (o) => createPerplexity(o),
  "@ai-sdk/vercel": (o) => createVercel(o),
  "@ai-sdk/alibaba": (o) => createAlibaba(o),
  "@openrouter/ai-sdk-provider": (o) => {
    const { routing, ...rest } = o
    const own = isOpenRouter(o.baseURL)
    const sdk = createOpenRouter({ ...rest, ...(own ? OPENROUTER_APP : {}) })
    // Provider routing là của riêng OpenRouter; các gateway dùng lại SDK không có nó.
    const settings = own && routing ? { provider: routing as never } : undefined
    return (id) => (settings ? sdk.chat(id, settings) : sdk.chat(id))
  },
}

/**
 * App attribution của OpenRouter (openrouter.ai/docs/app-attribution): HTTP-Referer định danh
 * ứng dụng, X-OpenRouter-Title đặt tên cho nó (X-Title là tên cũ hơn), và category xếp
 * nó vào nhóm coding agent. Một số model miễn phí chỉ trả lời các ứng dụng mà nó định danh được
 * ("only available on agentic harnesses"); opencode và Cline gửi cùng các header này.
 */
const OPENROUTER_APP_URL = "https://github.com/FinDaHuman/OpenTrading"
const OPENROUTER_APP_HEADERS = { "X-Title": "OpenTrading", "X-OpenRouter-Categories": "cli-agent" }
const OPENROUTER_APP = { appName: "OpenTrading", appUrl: OPENROUTER_APP_URL, headers: OPENROUTER_APP_HEADERS }

/** Các gateway khác dùng lại OpenRouter SDK (models.dev: standardcompute); chúng không nhận header OpenRouter. */
export function isOpenRouter(baseURL: string | undefined) {
  if (!baseURL) return true
  try {
    const host = new URL(baseURL).hostname
    return host === "openrouter.ai" || host.endsWith(".openrouter.ai")
  } catch {
    return false
  }
}

/**
 * OpenCode Go/Zen (opencode.ai/docs/go, "Where can I use it?"): một client "nên" tự định danh
 * bằng user agent của chính nó thay vì tên SDK, và gửi "một session ID ổn định trong
 * `x-opencode-session` cho mỗi cuộc hội thoại" để routing và prompt caching. Các client chỉ
 * gửi nó trên một số đường được liệt kê ở đó là có vấn đề, nên nó được thêm ở đây, trên
 * hàm fetch mà mọi request tới host đó đều đi qua, bất kể SDK hay chỗ gọi nào.
 */
function isOpenCode(baseURL: string | undefined) {
  if (!baseURL) return false
  try {
    const host = new URL(baseURL).hostname
    return host === "opencode.ai" || host.endsWith(".opencode.ai")
  } catch {
    return false
  }
}

export const USER_AGENT = `opentrading/${appVersion} (${process.platform} ${process.arch})`

/**
 * OpenRouter phục vụ một model từ nhiều provider (Claude: Anthropic, Vertex, Bedrock, Azure…), mỗi cái
 * có cache riêng, và giữ một cuộc hội thoại trên endpoint đã cache prompt của nó: "provider
 * sticky routing" (openrouter.ai/docs/features/prompt-caching). Nó được đánh key theo `session_id` hoặc header
 * `x-session-id`. Không có nó, OpenRouter đoán cuộc hội thoại từ hash của system message đầu tiên
 * và message không phải system đầu tiên, và chỉ dính sau lần cache hit đầu; có nó thì dính từ request
 * thành công đầu tiên — điều tài liệu khuyên cho các agent nhiều lượt. Tối đa 256 ký tự.
 */
export const OPENROUTER_SESSION_HEADER = "x-session-id"
const OPENROUTER_SESSION_MAX = 256

/** Liệu request tới endpoint này có đi tới chính OpenRouter không (không phải gateway dùng lại SDK của nó). */
function toOpenRouter(baseURL: string | undefined, npm: string | undefined) {
  return baseURL ? isOpenRouter(baseURL) : npm === "@openrouter/ai-sdk-provider"
}

/**
 * Id cuộc hội thoại mà gateway dùng để routing và cache, đọc lúc gửi request: một đối tượng model phục vụ
 * mọi cuộc hội thoại của tiến trình. `conversation`: id riêng của request này (của một subagent); không đặt = id
 * hiện tại của tiến trình.
 */
const gatewayFetch = (base: typeof globalThis.fetch, conversation: string | undefined, gateway: "opencode" | "openrouter") =>
  ((input: RequestInfo | URL, init?: RequestInit) => {
    const headers = new Headers(init?.headers)
    const session = conversation ?? conversationId()
    if (gateway === "opencode") {
      // Đặt sau cùng, để nó thay user agent "ai/<version> …" của SDK.
      headers.set("user-agent", USER_AGENT)
      if (session) headers.set("x-opencode-session", session)
    } else if (session) headers.set(OPENROUTER_SESSION_HEADER, session.slice(0, OPENROUTER_SESSION_MAX))
    if (gateway !== "openrouter") return base(input, { ...init, headers })
    // Provider nào OpenRouter đã route tới, cho served-by của bước: Chat Completions SDK báo nó trong
    // metadata, Anthropic SDK (Messages API) thì không, nên header của response được đọc cho cả hai.
    return base(input, { ...init, headers }).then((response) => {
      const provider = response.headers.get("x-provider-name")
      if (provider) lastServed.set(session ?? "", provider)
      return response
    })
  }) as typeof globalThis.fetch

const lastServed = new Map<string, string>()

/** Provider mà OpenRouter đã route request cuối của cuộc hội thoại này tới (x-provider-name), nếu nó có báo. */
export const servedByOpenRouter = (conversation: string | undefined) => lastServed.get(conversation ?? conversationId() ?? "")

/**
 * Hàm fetch mà mọi request tới model đều đi qua: được đếm (quota, sổ eval) và, với một gateway
 * route theo cuộc hội thoại (opencode.ai, openrouter.ai), kèm header session của nó. Các client dựng
 * bên ngoài languageModel (native search) cũng dùng nó, nên không đường nào tới gateway đi ra mà thiếu nó.
 * `npm`: SDK mà request dùng, cho một endpoint mà catalog không cho URL.
 */
export function requestFetch(providerId: string, modelId: string, baseURL: string | undefined, conversation?: string, npm?: string): typeof globalThis.fetch {
  const counted = countedFetch(providerId, modelId, conversation)
  if (isOpenCode(baseURL)) return gatewayFetch(counted, conversation, "opencode")
  if (toOpenRouter(baseURL, npm)) return gatewayFetch(counted, conversation, "openrouter")
  return counted
}

const COMPATIBLE = "@ai-sdk/openai-compatible"

/** Các provider hiển thị đầu tiên trong /connect; còn lại xếp theo bảng chữ cái. */
const PRIORITY = ["groq", "google", "nvidia", "openai", "anthropic", "openrouter", "deepseek", "xai", "mistral"]

/** Xác định SDK và base URL mà một cặp provider/model cần, hoặc undefined nếu không hỗ trợ. */
function route(provider: CatalogProvider, model?: CatalogModel, modelId = model?.id): { factory: Factory; baseURL?: string } | undefined {
  const { npm, api } = wireOf(provider, model, modelId)
  // Các URL kiểu `${ACCOUNT_ID}` cần thêm cài đặt mà phiên bản này không thu thập.
  if (api?.includes("${")) return undefined
  if (npm && npm !== COMPATIBLE && SDK[npm]) return { factory: SDK[npm]!, baseURL: api }
  // Mọi thứ khác có base URL đều được giao tiếp như OpenAI-compatible.
  if (api) return { factory: (o) => createOpenAICompatible({ ...o, baseURL: o.baseURL!, includeUsage: true }), baseURL: api }
  return undefined
}

export const isSupported = (provider: CatalogProvider) => route(provider) !== undefined

/** Package SDK và base URL mà một cặp provider/model dùng (cho các tool riêng của provider). */
export function sdkOf(provider: CatalogProvider, modelId: string): { npm?: string; baseURL?: string } {
  const { npm, api } = wireOf(provider, provider.models[modelId], modelId)
  return { npm, baseURL: api }
}

/**
 * Claude trên OpenRouter đi qua Anthropic Messages API của OpenRouter (/api/v1/messages) thay vì Chat
 * Completions: chỉ định dạng đó mang `defer_loading` và `tool_reference` (tools/native-deferral.ts), nên
 * việc load một tool giữ được prompt cache và phần thinking đã có trong cuộc hội thoại. Config
 * `openrouter.messagesApi: false` quay lại Chat Completions (chat.ts resolveTarget đặt nó).
 */
let openRouterMessages = true
export function setOpenRouterMessages(on: boolean) {
  openRouterMessages = on
}
export const OPENROUTER_MESSAGES_URL = "https://openrouter.ai/api/v1"

/** Một model Anthropic trên OpenRouter (`anthropic/…`, hoặc alias `~anthropic/…-latest`). */
const CLAUDE_ON_OPENROUTER = /^~?anthropic\//

/** SDK và base URL dùng để giao tiếp với một model: của catalog, trừ Claude trên chính OpenRouter. */
function wireOf(provider: CatalogProvider, model: CatalogModel | undefined, modelId: string | undefined): { npm?: string; api?: string } {
  const npm = model?.provider?.npm ?? provider.npm
  const api = model?.provider?.api ?? provider.api
  // Chỉ ở nơi native deferral áp dụng (Claude 4.5+ và 5.x): Claude cũ hơn không được lợi gì từ việc chuyển.
  if (openRouterMessages && npm === "@openrouter/ai-sdk-provider" && isOpenRouter(api) && modelId && CLAUDE_ON_OPENROUTER.test(modelId) && supportsNativeDeferral(modelId)) {
    return { npm: "@ai-sdk/anthropic", api: OPENROUTER_MESSAGES_URL }
  }
  return { npm, api }
}

/** Một base URL trên chính openrouter.ai (khác với isOpenRouter, không có URL thì không phải OpenRouter). */
export const isOpenRouterHost = (baseURL: string | undefined) => !!baseURL && isOpenRouter(baseURL)

/** App attribution của OpenRouter dưới dạng header, cho SDK không có cài đặt appName/appUrl. */
const OPENROUTER_HEADERS = { "HTTP-Referer": OPENROUTER_APP_URL, "X-OpenRouter-Title": "OpenTrading", ...OPENROUTER_APP_HEADERS }

/** max_tokens khi cả nơi gọi lẫn catalog đều không cho giá trị (API của Anthropic bắt buộc trường này). */
const MESSAGES_DEFAULT_MAX_TOKENS = 32_000

/**
 * Body của một request định dạng Anthropic gửi tới OpenRouter: các tuỳ chọn provider routing (`provider`), và
 * `max_tokens` trong giới hạn output của catalog. Anthropic SDK biết giới hạn output của model theo id
 * (claude-haiku-5-5); các id có dấu chấm của OpenRouter (anthropic/claude-haiku-5.5) không khớp id nào, và khi đó nó
 * gửi mặc định 128k, cao hơn mức model được phép viết. Một giá trị nhỏ hơn do nơi gọi đặt (compaction) được giữ.
 */
const messagesBodyFetch = (base: typeof globalThis.fetch, routing: OpenRouterRouting | undefined, maxOutput: number | undefined) =>
  (async (input: RequestInfo | URL, init?: RequestInit) => {
    if (typeof init?.body === "string") {
      try {
        const body = JSON.parse(init.body) as Record<string, unknown>
        // Tối đa là giới hạn của chính model: với id nó không biết, SDK gửi mặc định 128k.
        const sent = typeof body.max_tokens === "number" ? body.max_tokens : undefined
        body.max_tokens = maxOutput !== undefined ? Math.min(sent ?? maxOutput, maxOutput) : (sent ?? MESSAGES_DEFAULT_MAX_TOKENS)
        if (routing) body.provider = routing
        init = { ...init, body: JSON.stringify(body) }
      } catch {
        // không phải JSON: gửi nguyên như vậy
      }
    }
    return base(input, init)
  }) as typeof globalThis.fetch

export function sortedProviders(catalog: Catalog): CatalogProvider[] {
  const rank = (id: string) => (PRIORITY.includes(id) ? PRIORITY.indexOf(id) : PRIORITY.length)
  return Object.values(catalog).sort((a, b) => rank(a.id) - rank(b.id) || a.name.localeCompare(b.name))
}

/**
 * Id của các model không phải chat model kể cả khi catalog ghi là text vào và ra:
 * embedding, giọng nói, tạo ảnh/video/nhạc, realtime/live, reranker, bộ phân loại guard và
 * an toàn, các agent deep-research và computer-use. Khớp theo nguyên đoạn của id
 * (`gemini-3.1-flash-live-preview`, `nvidia/nv-embedcode-7b-v1`), nên một tên chỉ đơn thuần
 * chứa các chữ cái đó vẫn được giữ. Là chốt chặn cuối cho các mục catalog; `tool_call` làm phần lớn việc.
 */
const NOT_CHAT =
  /(^|[-/_.:])(embed\w*|embedding|tts|whisper|transcribe|image|imagen|veo|lyria|live|realtime|audio|rerank\w*|guard|safety|moderation|deep-research|computer-use|ocr)([-/_.:]|$)/i

/**
 * Các model mà /model và /config đưa ra: chat model có thể gọi tool — vòng lặp agent
 * dựa trên tool, nên một model không có tool sẽ trả lời mà không có dữ liệu. Giống opencode, các mục deprecated
 * và alpha bị ẩn. Thiếu `tool_call` được tính là có, như trong vòng lặp agent.
 * `keep` (các model đã cấu hình) luôn được liệt kê, bất kể bộ lọc nói gì.
 */
export function chatModels(provider: CatalogProvider, keep: (string | undefined)[] = []): CatalogModel[] {
  return Object.values(provider.models)
    .filter((m) => keep.includes(m.id) || isChatModel(m))
    .sort((a, b) => a.name.localeCompare(b.name))
}

export function isChatModel(m: CatalogModel): boolean {
  if (m.status === "deprecated" || m.status === "alpha") return false
  if (m.modalities && !(m.modalities.input?.includes("text") && m.modalities.output?.includes("text"))) return false
  if (m.tool_call === false) return false
  return !NOT_CHAT.test(m.id)
}

/**
 * Các phần thêm theo từng request: `routing` = ghim provider của OpenRouter (provider khác bỏ qua);
 * `conversation` = id cuộc hội thoại mà OpenCode nhận (id riêng của subagent; không đặt = conversation.ts).
 */
export interface ModelOptions {
  routing?: OpenRouterRouting
  conversation?: string
}

export function languageModel(provider: CatalogProvider, modelId: string, apiKey: string, opts: ModelOptions = {}): Exclude<LanguageModel, string> {
  const target = route(provider, provider.models[modelId], modelId)
  if (!target) throw new Error(`Provider ${provider.name} chưa được hỗ trợ trong bản này.`)
  const fetch = requestFetch(provider.id, modelId, target.baseURL, opts.conversation, sdkOf(provider, modelId).npm)
  const maxOutput = provider.models[modelId]?.limit?.output
  const options: Options = { apiKey, baseURL: target.baseURL, name: provider.id, fetch, ...(maxOutput ? { maxOutput } : {}) }
  return target.factory(opts.routing ? { ...options, routing: opts.routing } : options)(modelId)
}
