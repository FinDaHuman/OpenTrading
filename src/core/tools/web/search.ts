import { LRUCache } from "lru-cache"
import { z } from "zod"
import { vnDay } from "../net-dates"
import { LOCAL_SOURCE, type ToolDef } from "../types"
import { cleanDomains, hostMatches, PRESETS, type Preset } from "./domains"
import { guardedNative, nativeSearch, webTarget, type NativeSearch } from "./side-model"
import { loadConfig } from "../../config"
import { hostedSearch } from "./hosted-search"

/**
 * web_search ở mức của WebSearch trong Claude Code và web.run của Codex:
 * - tìm kiếm riêng của provider trước (Gemini grounding, Anthropic web_search, OpenAI
 *   Responses web_search) trong một lời gọi phụ, sau đó là các API cần key (Exa, Parallel, Tavily, Brave),
 *   rồi đến trang HTML của DuckDuckGo;
 * - danh sách cho phép/chặn domain và các preset Việt Nam, một khoảng thời gian gần đây;
 * - kết quả được đánh số kèm domain và ngày, và một lời nhắc trích dẫn nguồn ngay cạnh các nhận định
 *   (Codex) cùng danh sách nguồn ở cuối (Claude Code).
 */

export type WebSearchInput = {
  query: string
  allowed_domains?: string[]
  blocked_domains?: string[]
  preset?: Preset
  recency_days?: number
  num_results?: number
}

export interface Hit {
  title?: string
  url: string
  snippet?: string
  date?: string
}

const TIMEOUT_MS = 45_000
const NATIVE_TIMEOUT_MS = 15_000
const HOSTED_TIMEOUT_MS = 25_000
const DUCKDUCKGO_RESERVE_MS = 5_000
const cache = new LRUCache<string, string>({ max: 100, ttl: 5 * 60_000 })

const hostOf = (url: string) => {
  try {
    return new URL(url).hostname.replace(/^www\./, "")
  } catch {
    return ""
  }
}

export interface SearchPlan {
  query: string
  n: number
  allowed: string[]
  blocked: string[]
  /** Ngày ISO: các kết quả được đăng vào hoặc sau ngày này. */
  since?: string
  /** Khoảng thời gian được yêu cầu (recency_days), cho các backend nhận số ngày hoặc một mức (bucket). */
  days?: number
}

export function planSearch(input: WebSearchInput, now = new Date()): SearchPlan {
  if ((input.allowed_domains?.length ?? 0) > 0 && (input.blocked_domains?.length ?? 0) > 0) {
    throw new Error("Do not pass allowed_domains and blocked_domains together.")
  }
  const allowed = [...new Set([...cleanDomains(input.allowed_domains), ...(input.preset ? PRESETS[input.preset] : [])])]
  const since = input.recency_days ? vnDay(now.getTime() - input.recency_days * 86_400_000) : undefined
  return { query: input.query.trim(), n: input.num_results ?? 8, allowed, blocked: cleanDomains(input.blocked_domains), since, ...(since ? { days: input.recency_days } : {}) }
}

/** Toán tử `site:` cho các backend không có bộ lọc domain (Brave, DuckDuckGo, Gemini). */
export function withSiteOperators(plan: SearchPlan) {
  const allow = plan.allowed.length > 0 ? ` (${plan.allowed.map((d) => `site:${d}`).join(" OR ")})` : ""
  const block = plan.blocked.map((d) => ` -site:${d}`).join("")
  return `${plan.query}${allow}${block}`
}

/** Ngày đăng của một kết quả khi đó là ngày thật ("2026-10-01…"); "2 days ago" của Brave thì không phải. */
const hitDay = (h: Hit) => (h.date && /^\d{4}-\d{2}-\d{2}/.test(h.date) ? h.date.slice(0, 10) : undefined)

/**
 * Loại các kết quả nằm ngoài danh sách cho phép, nằm trong danh sách chặn, hoặc có ngày trước khoảng thời gian gần đây
 * (không phải backend nào cũng tuân theo chúng, và một số chỉ làm tròn khoảng thời gian thành tuần/tháng/năm).
 * Kết quả không có ngày vẫn được giữ: formatResults ghi rõ là không biết ngày.
 */
export function filterHits(hits: Hit[], plan: SearchPlan) {
  return hits.filter((h) => {
    const host = hostOf(h.url)
    if (!host) return false
    if (plan.allowed.length > 0 && !plan.allowed.some((d) => hostMatches(host, d))) return false
    if (plan.blocked.some((d) => hostMatches(host, d))) return false
    const day = hitDay(h)
    return !(plan.since && day && day < plan.since)
  })
}

/** Khoảng thời gian gần đây tính theo ngày, quy về các mức thô mà DuckDuckGo (df) và Brave (freshness) nhận, làm tròn lên. */
export function freshnessBucket(days: number | undefined): "d" | "w" | "m" | "y" | undefined {
  if (!days) return undefined
  return days <= 1 ? "d" : days <= 7 ? "w" : days <= 31 ? "m" : days <= 366 ? "y" : undefined
}

type Backend = { name: string; run: (plan: SearchPlan, signal: AbortSignal) => Promise<Hit[]> }

async function postJson(url: string, body: unknown, headers: Record<string, string>, signal: AbortSignal) {
  const res = await fetch(url, { method: "POST", signal, headers: { "Content-Type": "application/json", ...headers }, body: JSON.stringify(body) })
  if (!res.ok) throw new Error(`${new URL(url).hostname} HTTP ${res.status}`)
  return res.json() as Promise<Record<string, unknown>>
}

const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : undefined)

export const BACKENDS: Record<string, (key: string) => Backend> = {
  exa: (key) => ({
    name: "exa",
    async run(plan, signal) {
      const data = await postJson(
        "https://api.exa.ai/search",
        {
          query: plan.query,
          numResults: plan.n,
          type: "auto",
          contents: { highlights: { numSentences: 3 }, text: { maxCharacters: 600 } },
          ...(plan.allowed.length ? { includeDomains: plan.allowed } : {}),
          ...(plan.blocked.length ? { excludeDomains: plan.blocked } : {}),
          ...(plan.since ? { startPublishedDate: `${plan.since}T00:00:00.000Z` } : {}),
        },
        { "x-api-key": key },
        signal,
      )
      return ((data.results as Record<string, unknown>[]) ?? []).map((r) => ({
        title: str(r.title),
        url: String(r.url ?? ""),
        snippet: (Array.isArray(r.highlights) ? (r.highlights as string[]).join(" … ") : undefined) ?? str(r.text),
        date: str(r.publishedDate)?.slice(0, 10),
      }))
    },
  }),
  parallel: (key) => ({
    name: "parallel",
    async run(plan, signal) {
      const data = await postJson(
        "https://api.parallel.ai/v1beta/search",
        {
          objective: plan.query,
          search_queries: [plan.query],
          max_results: plan.n,
          ...(plan.allowed.length || plan.blocked.length
            || plan.since
            ? {
                source_policy: {
                  ...(plan.allowed.length ? { include_domains: plan.allowed } : {}),
                  ...(plan.blocked.length ? { exclude_domains: plan.blocked } : {}),
                  ...(plan.since ? { after_date: plan.since } : {}),
                },
              }
            : {}),
        },
        { "x-api-key": key },
        signal,
      )
      return ((data.results as Record<string, unknown>[]) ?? []).map((r) => ({
        title: str(r.title),
        url: String(r.url ?? ""),
        snippet: (Array.isArray(r.excerpts) ? (r.excerpts as string[]).join(" … ") : undefined) ?? str(r.content),
        date: str(r.publish_date)?.slice(0, 10),
      }))
    },
  }),
  tavily: (key) => ({
    name: "tavily",
    async run(plan, signal) {
      const days = plan.days
      const data = await postJson(
        "https://api.tavily.com/search",
        {
          query: plan.query,
          max_results: plan.n,
          search_depth: "basic",
          ...(days ? { topic: "news", days } : {}),
          ...(plan.allowed.length ? { include_domains: plan.allowed } : {}),
          ...(plan.blocked.length ? { exclude_domains: plan.blocked } : {}),
        },
        { Authorization: `Bearer ${key}` },
        signal,
      )
      return ((data.results as Record<string, unknown>[]) ?? []).map((r) => ({
        title: str(r.title),
        url: String(r.url ?? ""),
        snippet: str(r.content),
        date: str(r.published_date)?.slice(0, 10),
      }))
    },
  }),
  brave: (key) => ({
    name: "brave",
    async run(plan, signal) {
      // Dài hơn một năm thì không có mức nào: bộ lọc theo ngày ở bước sau sẽ lo phần còn lại.
      const bucket = freshnessBucket(plan.days)
      const freshness = bucket ? `&freshness=p${bucket}` : ""
      const url = `https://api.search.brave.com/res/v1/web/search?q=${encodeURIComponent(withSiteOperators(plan))}&count=${Math.min(plan.n, 20)}${freshness}`
      const res = await fetch(url, { signal, headers: { Accept: "application/json", "X-Subscription-Token": key } })
      if (!res.ok) throw new Error(`Brave HTTP ${res.status}`)
      const data = (await res.json()) as { web?: { results?: Record<string, unknown>[] } }
      return (data.web?.results ?? []).map((r) => ({
        title: str(r.title)?.replace(/<[^>]+>/g, ""),
        url: String(r.url ?? ""),
        snippet: str(r.description)?.replace(/<[^>]+>/g, ""),
        date: str(r.page_age)?.slice(0, 10) ?? str(r.age),
      }))
    },
  }),
}

const RESULT = /<a[^>]*class="result__a"[^>]*href="([^"]+)"[^>]*>([\s\S]*?)<\/a>[\s\S]*?<a[^>]*class="result__snippet"[^>]*>([\s\S]*?)<\/a>/gi

/** Parse trang kết quả HTML của DuckDuckGo (được export cho test). */
export function parseDuckDuckGo(html: string, n: number): Hit[] {
  const clean = (s: string) =>
    s
      .replace(/<[^>]+>/g, "")
      .replace(/&#x([0-9a-f]+);/gi, (_, h) => String.fromCodePoint(parseInt(h, 16)))
      .replace(/&#(\d+);/g, (_, d) => String.fromCodePoint(Number(d)))
      .replace(/&quot;/g, '"')
      .replace(/&amp;/g, "&")
      .trim()
  const items: Hit[] = []
  for (const m of html.matchAll(RESULT)) {
    if (items.length >= n) break
    let url = clean(m[1] ?? "")
    const redirect = url.match(/uddg=([^&]+)/)
    if (redirect) {
      try {
        url = decodeURIComponent(redirect[1]!)
      } catch {
        // giữ lại URL redirect
      }
    }
    items.push({ title: clean(m[2] ?? ""), url, snippet: clean(m[3] ?? "") })
  }
  return items
}

const duckduckgo: Backend = {
  name: "duckduckgo",
  async run(plan, signal) {
    const bucket = freshnessBucket(plan.days)
    const res = await fetch(`https://html.duckduckgo.com/html/?q=${encodeURIComponent(withSiteOperators(plan))}&kl=vn-vi${bucket ? `&df=${bucket}` : ""}`, {
      signal,
      headers: { "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/128.0 Safari/537.36" },
    })
    if (!res.ok) throw new Error(`DuckDuckGo HTTP ${res.status}`)
    const items = parseDuckDuckGo(await res.text(), plan.n)
    if (items.length === 0) throw new Error("DuckDuckGo returned no readable results (it may be blocked)")
    return items
  },
}

/** Các backend cần key mà key đã được đặt, theo thứ tự, sau đó là DuckDuckGo. */
export function keyedBackends(env: Record<string, string | undefined> = process.env): Backend[] {
  const list: Backend[] = []
  if (env.EXA_API_KEY) list.push(BACKENDS.exa!(env.EXA_API_KEY))
  if (env.PARALLEL_API_KEY) list.push(BACKENDS.parallel!(env.PARALLEL_API_KEY))
  if (env.TAVILY_API_KEY) list.push(BACKENDS.tavily!(env.TAVILY_API_KEY))
  if (env.BRAVE_API_KEY ?? env.BRAVE_SEARCH_API_KEY) list.push(BACKENDS.brave!((env.BRAVE_API_KEY ?? env.BRAVE_SEARCH_API_KEY)!))
  list.push(duckduckgo)
  return list
}

const CITE =
  'REMINDER: cite with a markdown link [Title](URL) right next to each figure/claim taken from the results; end the answer with a "Nguồn:" section. Give the publication date for news. Check prices and market indices with the MCP data tools when available.'

export function formatResults(query: string, backend: string, hits: Hit[], summary?: string, notes: string[] = [], since?: string) {
  const day = vnDay()
  const lines = hits.map((h, i) => {
    // Khi có khoảng thời gian gần đây, kết quả không có ngày sẽ ghi rõ điều đó: nó đã qua bộ lọc ngày mà không được kiểm tra.
    const date = h.date ?? (since ? "date unknown" : undefined)
    const meta = [hostOf(h.url), date].filter(Boolean).join(" — ")
    const snippet = h.snippet ? `\n    ${h.snippet.replace(/\s+/g, " ").slice(0, 300)}` : ""
    return `[${i + 1}] ${h.title || "(untitled)"}${meta ? ` — ${meta}` : ""}\n    ${h.url}${snippet}`
  })
  return [
    `Search results for "${query}" (source: ${backend} · ${day})`,
    ...notes,
    ...lines,
    ...(summary ? ["", `Search engine summary: ${summary.slice(0, 1500)}`] : []),
    "",
    CITE,
  ].join("\n")
}

export interface SearchDeps {
  native?: (query: string, plan: SearchPlan, signal: AbortSignal) => Promise<NativeSearch | undefined>
  backends?: () => Backend[]
  hostedEnabled?: () => Promise<boolean>
  hosted?: typeof hostedSearch
}

const defaultNative: NonNullable<SearchDeps["native"]> = async (query, plan, signal) => {
  const target = await webTarget()
  if (!target) return undefined
  // Không phải tìm kiếm native nào cũng lọc domain hay ngày: truy vấn cũng mang theo các toán tử `site:` / `after:`,
  // và các nguồn được lọc lại một lần nữa sau đó.
  const base = plan.allowed.length || plan.blocked.length ? withSiteOperators(plan) : query
  const q = plan.since ? `${base} after:${plan.since}` : base
  // Theo từng model: model nào hết quota sẽ bị bỏ qua một lúc, model khác thì không.
  return guardedNative(`${target.provider.id}/${target.model}`, () => nativeSearch(q, target, { allowed: plan.allowed, blocked: plan.blocked }, signal))
}

export async function runSearch(input: WebSearchInput, signal: AbortSignal, deps: SearchDeps = {}): Promise<string> {
  const plan = planSearch(input)
  const started = Date.now()
  const hostedEnabled = await (deps.hostedEnabled ?? (async () => (await loadConfig()).webSearchHostedMcp === true))()
  const key = JSON.stringify({ plan, hostedEnabled })
  const cached = cache.get(key)
  if (cached) return `${cached}\n(cached result, up to 5 minutes old)`
  const failures: string[] = []
  // Ngân sách thời gian riêng: một lần tìm kiếm của provider chậm hoặc bị giới hạn tốc độ phải chừa thời gian cho các fallback.
  const nativeSignal = AbortSignal.any([signal, AbortSignal.timeout(NATIVE_TIMEOUT_MS)])
  const native = await (deps.native ?? defaultNative)(plan.query, plan, nativeSignal).catch((error: unknown) => {
    failures.push(`model search: ${error instanceof Error ? error.message.slice(0, 120) : String(error)}`)
    return undefined
  })
  if (native && native.sources.length > 0) {
    const kept = filterHits(native.sources.map((s) => ({ title: s.title, url: s.url })), plan)
    if (kept.length > 0) {
      // Bản tóm tắt của provider có thể trích bất kỳ nguồn nào nó đã dùng: một khi có nguồn bị lọc bỏ (một
      // domain bị chặn hoặc ngoài danh sách), bản tóm tắt cũng bị bỏ và chỉ còn lại các nguồn được giữ.
      const filtered = kept.length < native.sources.length
      const notes = filtered ? ["(Sources outside the domain filter were dropped, and so was the search engine summary, since it may quote them.)"] : []
      const out = formatResults(plan.query, native.backend, kept.slice(0, plan.n), filtered ? undefined : native.text, notes, plan.since)
      cache.set(key, out)
      return out
    }
    failures.push("model search: every source was removed by the domain filter")
  }
  const backends = [...(deps.backends ?? keyedBackends)()]
  if (hostedEnabled) {
    let hostedDeadline: number | undefined
    const hosted = (["exa", "parallel"] as const).map((provider): Backend => ({
      name: `${provider}-mcp`,
      run: (search, parentSignal) => {
        const now = Date.now()
        hostedDeadline ??= Math.min(started + TIMEOUT_MS - DUCKDUCKGO_RESERVE_MS, now + HOSTED_TIMEOUT_MS)
        const remaining = hostedDeadline - now
        if (remaining <= 0) throw new Error("hosted MCP search time budget exhausted")
        // Cho Parallel dùng bất kỳ thời gian nào Exa để lại, kể cả khi Exa bị timeout.
        const budget = provider === "exa" ? Math.ceil(remaining / 2) : remaining
        return (deps.hosted ?? hostedSearch)(provider, search, AbortSignal.any([parentSignal, AbortSignal.timeout(budget)]))
      },
    }))
    const duckIndex = backends.findIndex((backend) => backend.name === "duckduckgo")
    backends.splice(duckIndex < 0 ? backends.length : duckIndex, 0, ...hosted)
  }
  for (const backend of backends) {
    try {
      const hits = filterHits(await backend.run(plan, signal), plan).slice(0, plan.n)
      if (hits.length === 0) {
        failures.push(`${backend.name}: no results`)
        continue
      }
      const notes = failures.length > 0 ? [`(tried: ${failures.join("; ")})`] : []
      const out = formatResults(plan.query, backend.name, hits, undefined, notes, plan.since)
      cache.set(key, out)
      return out
    } catch (error) {
      if (signal.aborted) throw error
      failures.push(`${backend.name}: ${error instanceof Error ? error.message.slice(0, 120) : String(error)}`)
    }
  }
  throw new Error(
    `No results for "${plan.query}". Tried: ${failures.join("; ")}. Set EXA_API_KEY, TAVILY_API_KEY or BRAVE_API_KEY for steadier search, or loosen the domain/date filters.`,
  )
}

export function webSearchTool(deps: SearchDeps = {}): ToolDef<WebSearchInput> {
  const month = vnDay().slice(0, 7)
  return {
    name: "web_search",
    description:
      `Searches the web and returns numbered results (title, URL, date, snippet). Use for news (tin tức, thời sự), announcements and recent events; the current month is ${month}, so put the current year in queries for recent news. Search when information may have changed (people, regulations, corporate events) instead of answering from memory. Do not use when a data tool already covers the market figures. ` +
      "Prefer primary sources (HOSE/HNX, SBV, GSO, company IR). Read details with web_fetch. The answer cites sources with markdown links next to each claim and ends with a \"Nguồn:\" section.",
    input: z.object({
      query: z.string().min(2),
      allowed_domains: z.array(z.string()).max(20).optional().describe("Only these domains, e.g. [\"cafef.vn\"]"),
      preset: z.enum(["vn_finance", "vn_news", "vn_official"]).optional().describe("Vietnamese sources: finance, press, government"),
      recency_days: z.number().int().min(1).max(3650).optional(),
      num_results: z.number().int().min(1).max(20).optional().describe("Default 8"),
    }),
    readOnly: true,
    deferrable: true,
    // tool_search: "tin tức" phải tìm ra web_search, không phải send_message ("thông tin"), khi điểm bằng nhau (#316).
    searchHint: "tin tức thời sự báo chí sự kiện news headlines",
    source: LOCAL_SOURCE,
    timeoutMs: 60_000,
    summarize: (input) => `web_search "${input.query}"${input.preset ? ` · ${input.preset}` : ""}${input.recency_days ? ` · ${input.recency_days} ngày` : ""}`,
    execute: (input, ctx) => runSearch(input, AbortSignal.any([ctx.signal, AbortSignal.timeout(TIMEOUT_MS)]), deps),
  }
}

/** Chỉ dùng cho test. */
export const clearSearchCache = () => cache.clear()
