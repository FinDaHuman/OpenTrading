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
  /** The model's output limit (catalog), for an API that needs max_tokens the SDK cannot know for the id. */
  maxOutput?: number
}

type GeminiContent = { role?: string; parts?: unknown[] }

/**
 * The Google SDK turns a tool message and a following user message (our per-step nudge,
 * the step-limit summary prompt) into two `user` contents in a row. Gemini expects turns to
 * alternate, and Gemini CLI itself sends extra text parts inside the function-response turn,
 * so adjacent same-role contents are merged into one.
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
      // not JSON: send as is
    }
  }
  return base(input, init)
}) as typeof globalThis.fetch
type Factory = (o: Options) => (modelId: string) => Exclude<LanguageModel, string>

/** AI SDK packages bundled with OpenTrading, keyed by the npm name models.dev uses. */
const SDK: Record<string, Factory> = {
  "@ai-sdk/openai": (o) => {
    const sdk = createOpenAI(o)
    // Third parties that reuse the OpenAI SDK usually implement Chat Completions, not Responses.
    return o.baseURL ? (id) => sdk.chat(id) : (id) => sdk(id)
  },
  "@ai-sdk/anthropic": (o) => {
    const { routing, ...rest } = o
    if (!isOpenRouterHost(o.baseURL)) return createAnthropic(rest)
    // OpenRouter's Anthropic Messages API (openRouterMessages): a Bearer key, its app attribution, provider
    // routing in the body, and the options namespace `anthropic` the cache marks and tool references use.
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
    // Provider routing is OpenRouter's own; gateways that reuse the SDK do not get it.
    const settings = own && routing ? { provider: routing as never } : undefined
    return (id) => (settings ? sdk.chat(id, settings) : sdk.chat(id))
  },
}

/**
 * OpenRouter app attribution (openrouter.ai/docs/app-attribution): HTTP-Referer identifies
 * the app, X-OpenRouter-Title names it (X-Title is the older name), and the category files
 * it with the coding agents. Some free models only answer apps it can attribute
 * ("only available on agentic harnesses"); opencode and Cline send the same headers.
 */
const OPENROUTER_APP_URL = "https://github.com/FinDaHuman/OpenTrading"
const OPENROUTER_APP_HEADERS = { "X-Title": "OpenTrading", "X-OpenRouter-Categories": "cli-agent" }
const OPENROUTER_APP = { appName: "OpenTrading", appUrl: OPENROUTER_APP_URL, headers: OPENROUTER_APP_HEADERS }

/** Other gateways reuse the OpenRouter SDK (models.dev: standardcompute); they get no OpenRouter headers. */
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
 * OpenCode Go/Zen (opencode.ai/docs/go, "Where can I use it?"): a client "should" identify
 * itself with its own user agent rather than an SDK name, and send "a stable session ID in
 * `x-opencode-session` for each conversation" for routing and prompt caching. Clients that
 * send it on some paths only are listed there as problematic, so it is added here, on the
 * fetch every request to that host goes through, whatever the SDK or call site.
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
 * OpenRouter serves a model from several providers (Claude: Anthropic, Vertex, Bedrock, Azure…), each
 * with a cache of its own, and keeps a conversation on the endpoint that cached its prompt: "provider
 * sticky routing" (openrouter.ai/docs/features/prompt-caching). It is keyed by `session_id` or the
 * `x-session-id` header. Without one, OpenRouter guesses the conversation from a hash of the first system
 * and first non-system message, and sticks only after a first cache hit; with one, from the first
 * successful request — what the docs advise for multi-turn agents. At most 256 characters.
 */
export const OPENROUTER_SESSION_HEADER = "x-session-id"
const OPENROUTER_SESSION_MAX = 256

/** Whether requests to this endpoint go to OpenRouter itself (not a gateway reusing its SDK). */
function toOpenRouter(baseURL: string | undefined, npm: string | undefined) {
  return baseURL ? isOpenRouter(baseURL) : npm === "@openrouter/ai-sdk-provider"
}

/**
 * The conversation id a gateway routes and caches by, read at request time: one model object serves
 * every conversation of the process. `conversation`: this request's own (a subagent's); unset = the
 * process's current one.
 */
const gatewayFetch = (base: typeof globalThis.fetch, conversation: string | undefined, gateway: "opencode" | "openrouter") =>
  ((input: RequestInfo | URL, init?: RequestInit) => {
    const headers = new Headers(init?.headers)
    const session = conversation ?? conversationId()
    if (gateway === "opencode") {
      // Set last, so it replaces the SDK's "ai/<version> …" user agent.
      headers.set("user-agent", USER_AGENT)
      if (session) headers.set("x-opencode-session", session)
    } else if (session) headers.set(OPENROUTER_SESSION_HEADER, session.slice(0, OPENROUTER_SESSION_MAX))
    if (gateway !== "openrouter") return base(input, { ...init, headers })
    // Which provider OpenRouter routed to, for the step's served-by: the Chat Completions SDK reports it in its
    // metadata, the Anthropic SDK (Messages API) does not, so the response header is read for both.
    return base(input, { ...init, headers }).then((response) => {
      const provider = response.headers.get("x-provider-name")
      if (provider) lastServed.set(session ?? "", provider)
      return response
    })
  }) as typeof globalThis.fetch

const lastServed = new Map<string, string>()

/** The provider OpenRouter routed this conversation's last request to (x-provider-name), if it said. */
export const servedByOpenRouter = (conversation: string | undefined) => lastServed.get(conversation ?? conversationId() ?? "")

/**
 * The fetch every request to a model goes through: counted (quota, eval ledger) and, for a gateway
 * that routes by conversation (opencode.ai, openrouter.ai), with its session header. Clients built
 * outside languageModel (native search) take it too, so no path to a gateway goes out without it.
 * `npm`: the SDK the request uses, for an endpoint the catalog gives no URL.
 */
export function requestFetch(providerId: string, modelId: string, baseURL: string | undefined, conversation?: string, npm?: string): typeof globalThis.fetch {
  const counted = countedFetch(providerId, modelId, conversation)
  if (isOpenCode(baseURL)) return gatewayFetch(counted, conversation, "opencode")
  if (toOpenRouter(baseURL, npm)) return gatewayFetch(counted, conversation, "openrouter")
  return counted
}

const COMPATIBLE = "@ai-sdk/openai-compatible"

/** Providers shown first in /connect; everything else is alphabetical. */
const PRIORITY = ["groq", "google", "nvidia", "openai", "anthropic", "openrouter", "deepseek", "xai", "mistral"]

/** Resolve which SDK and base URL a provider/model pair needs, or undefined if unsupported. */
function route(provider: CatalogProvider, model?: CatalogModel, modelId = model?.id): { factory: Factory; baseURL?: string } | undefined {
  const { npm, api } = wireOf(provider, model, modelId)
  // `${ACCOUNT_ID}`-style URLs need extra settings this version does not collect.
  if (api?.includes("${")) return undefined
  if (npm && npm !== COMPATIBLE && SDK[npm]) return { factory: SDK[npm]!, baseURL: api }
  // Anything else that exposes a base URL is spoken to as OpenAI-compatible.
  if (api) return { factory: (o) => createOpenAICompatible({ ...o, baseURL: o.baseURL!, includeUsage: true }), baseURL: api }
  return undefined
}

export const isSupported = (provider: CatalogProvider) => route(provider) !== undefined

/** Which SDK package and base URL a provider/model pair uses (for provider-specific tools). */
export function sdkOf(provider: CatalogProvider, modelId: string): { npm?: string; baseURL?: string } {
  const { npm, api } = wireOf(provider, provider.models[modelId], modelId)
  return { npm, baseURL: api }
}

/**
 * Claude on OpenRouter goes through OpenRouter's Anthropic Messages API (/api/v1/messages) instead of Chat
 * Completions: only that format carries `defer_loading` and `tool_reference` (tools/native-deferral.ts), so
 * loading a tool keeps the prompt cache and the thinking already in the conversation. Config
 * `openrouter.messagesApi: false` goes back to Chat Completions (chat.ts resolveTarget sets it).
 */
let openRouterMessages = true
export function setOpenRouterMessages(on: boolean) {
  openRouterMessages = on
}
export const OPENROUTER_MESSAGES_URL = "https://openrouter.ai/api/v1"

/** An Anthropic model on OpenRouter (`anthropic/…`, or a `~anthropic/…-latest` alias). */
const CLAUDE_ON_OPENROUTER = /^~?anthropic\//

/** The SDK and base URL a model is spoken to with: the catalog's, except Claude on OpenRouter itself. */
function wireOf(provider: CatalogProvider, model: CatalogModel | undefined, modelId: string | undefined): { npm?: string; api?: string } {
  const npm = model?.provider?.npm ?? provider.npm
  const api = model?.provider?.api ?? provider.api
  // Only where native deferral applies (Claude 4.5+ and 5.x): an older Claude gains nothing from the switch.
  if (openRouterMessages && npm === "@openrouter/ai-sdk-provider" && isOpenRouter(api) && modelId && CLAUDE_ON_OPENROUTER.test(modelId) && supportsNativeDeferral(modelId)) {
    return { npm: "@ai-sdk/anthropic", api: OPENROUTER_MESSAGES_URL }
  }
  return { npm, api }
}

/** A base URL on openrouter.ai itself (unlike isOpenRouter, no URL is not OpenRouter). */
export const isOpenRouterHost = (baseURL: string | undefined) => !!baseURL && isOpenRouter(baseURL)

/** OpenRouter's app attribution as headers, for an SDK that has no appName/appUrl settings. */
const OPENROUTER_HEADERS = { "HTTP-Referer": OPENROUTER_APP_URL, "X-OpenRouter-Title": "OpenTrading", ...OPENROUTER_APP_HEADERS }

/** max_tokens when neither the caller nor the catalog gives one (Anthropic's API requires the field). */
const MESSAGES_DEFAULT_MAX_TOKENS = 32_000

/**
 * The body of an Anthropic-format request to OpenRouter: the provider routing preferences (`provider`), and
 * `max_tokens` within the catalog's output limit. The Anthropic SDK knows a model's output limit by its id
 * (claude-haiku-5-5); OpenRouter's dotted ids (anthropic/claude-haiku-5.5) match none of them, and it then
 * sends its 128k default, above what the model may write. A smaller value the caller set (compaction) stays.
 */
const messagesBodyFetch = (base: typeof globalThis.fetch, routing: OpenRouterRouting | undefined, maxOutput: number | undefined) =>
  (async (input: RequestInfo | URL, init?: RequestInit) => {
    if (typeof init?.body === "string") {
      try {
        const body = JSON.parse(init.body) as Record<string, unknown>
        // At most the model's own limit: for an id it does not know, the SDK sends its 128k default.
        const sent = typeof body.max_tokens === "number" ? body.max_tokens : undefined
        body.max_tokens = maxOutput !== undefined ? Math.min(sent ?? maxOutput, maxOutput) : (sent ?? MESSAGES_DEFAULT_MAX_TOKENS)
        if (routing) body.provider = routing
        init = { ...init, body: JSON.stringify(body) }
      } catch {
        // not JSON: send as is
      }
    }
    return base(input, init)
  }) as typeof globalThis.fetch

export function sortedProviders(catalog: Catalog): CatalogProvider[] {
  const rank = (id: string) => (PRIORITY.includes(id) ? PRIORITY.indexOf(id) : PRIORITY.length)
  return Object.values(catalog).sort((a, b) => rank(a.id) - rank(b.id) || a.name.localeCompare(b.name))
}

/**
 * Ids of models that are not chat models even when the catalog lists text in and out:
 * embeddings, speech, image/video/music generation, realtime/live, rerankers, guard and
 * safety classifiers, deep-research and computer-use agents. Matched on whole id segments
 * (`gemini-3.1-flash-live-preview`, `nvidia/nv-embedcode-7b-v1`), so a name merely
 * containing the letters is kept. A backstop for catalog entries; `tool_call` does most.
 */
const NOT_CHAT =
  /(^|[-/_.:])(embed\w*|embedding|tts|whisper|transcribe|image|imagen|veo|lyria|live|realtime|audio|rerank\w*|guard|safety|moderation|deep-research|computer-use|ocr)([-/_.:]|$)/i

/**
 * Models offered by /model and /config: chat models that can call tools — the agent loop
 * is tool-driven, so a model without tools answers with no data. Like opencode, deprecated
 * and alpha entries are hidden. A missing `tool_call` counts as yes, as in the agent loop.
 * `keep` (the configured models) are always listed, whatever the filters say.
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
 * Per-request extras: `routing` = OpenRouter provider pinning (ignored by other providers);
 * `conversation` = the conversation id OpenCode gets (a subagent's own; unset = conversation.ts).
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
