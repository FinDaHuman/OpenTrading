import { LRUCache } from "lru-cache"
import { z } from "zod"
import { vnStamp } from "../net-dates"
import { LOCAL_SOURCE, type ToolDef } from "../types"
import { decodeText, htmlToMarkdown, isHtml, isPdf, isTextual, pdfToText } from "./convert"
import { isPreapproved } from "./domains"
import { checkUrl, fetchPublic, type Resolver } from "./net"
import { extractWithModel, webTarget, type Extracted } from "./side-model"

/**
 * web_fetch ở mức của WebFetch trong Claude Code: chỉ https, từ chối địa chỉ private
 * (kiểm tra trên IP đã phân giải), theo các redirect cùng site và báo lại các redirect khác host, chuyển HTML
 * thành markdown (giữ nội dung chính, link và bảng), trích văn bản PDF, cache 15 phút,
 * một `prompt` tùy chọn được một side model trả lời dựa trên trang, và phân trang bằng `start_char`.
 * Các host ngoài preset Việt Nam sẽ hỏi người dùng trước (theo từng domain).
 */

export type WebFetchInput = { url: string; prompt?: string; start_char?: number }

const PAGE = 50_000
/** Phần trang được giữ bên cạnh một câu trả lời phụ bị cắt, dù câu trả lời dài đến đâu. */
const PAGE_MIN = 10_000
const PROMPT_INPUT = 100_000

/** Giới hạn của toàn bộ lời gọi (wrap.ts chạy đua với nó): việc tải trang và side model dùng chung giới hạn này. */
export const FETCH_TOOL_TIMEOUT_MS = 125_000
/** Cách một kết quả mở đầu khi provider của side model chặn output của nó (ổn định, giống `REDIRECT:`, cho test và trace). */
export const FILTERED_PREFIX = "BLOCKED:"
/** Giới hạn riêng của việc tải trang. */
const DOWNLOAD_TIMEOUT_MS = 60_000
/** Giới hạn riêng của side model, nằm trong phần thời gian mà việc tải trang để lại từ giới hạn của lời gọi. */
const EXTRACT_MAX_MS = 90_000
/** Được giữ lại để trang và một ghi chú vẫn kịp trả về trước khi giới hạn của lời gọi kích hoạt. */
const EXTRACT_MARGIN_MS = 5_000
/** Còn lại ít hơn mức này: bỏ qua side model, trang được trả về kèm một ghi chú. */
const EXTRACT_MIN_MS = 10_000

interface Page {
  url: string
  status: number
  statusText: string
  contentType: string
  bytes: number
  fetchedAt: string
  title?: string
  markdown: string
  /** Điều người đọc cần biết về trang: PDF scan, trang gần như rỗng (render bằng JS), không tìm thấy bài viết chính. */
  note?: string
}

const cache = new LRUCache<string, Page>({ maxSize: 50 * 1024 * 1024, sizeCalculation: (p) => p.markdown.length + 1, ttl: 15 * 60_000 })

export interface FetchDeps {
  fetch?: typeof fetch
  resolve?: Resolver
  extract?: (content: string, prompt: string, url: string, signal: AbortSignal) => Promise<string | Extracted>
  /** Test: đồng hồ dùng để đo ngân sách thời gian của side model. */
  now?: () => number
}

async function load(url: URL, signal: AbortSignal, deps: FetchDeps): Promise<Page | { redirect: string; status: number }> {
  const cached = cache.get(url.href)
  if (cached) return cached
  const got = await fetchPublic(url, signal, { fetch: deps.fetch, resolve: deps.resolve })
  if (got.kind === "redirect") return { redirect: got.to.href, status: got.status }
  if (got.status >= 400) throw new Error(`HTTP ${got.status} ${got.statusText} fetching ${got.url.href}.${got.status === 401 || got.status === 403 ? " The page needs a login or blocks bots." : ""}`)
  const base = { url: got.url.href, status: got.status, statusText: got.statusText, contentType: got.contentType.split(";")[0]!.trim(), bytes: got.bytes.byteLength, fetchedAt: vnStamp() }
  let page: Page
  if (isPdf(got.contentType, got.bytes)) {
    const { text, pages } = await pdfToText(got.bytes)
    const scanned = text.length < 50 * Math.max(1, pages)
    page = {
      ...base,
      markdown: text,
      note: scanned ? `PDF of ${pages} pages with almost no text layer (a scan): its content cannot be read; look for an HTML version or the data through MCP tools.` : `PDF of ${pages} pages.`,
    }
  } else if (isTextual(got.contentType)) {
    const text = decodeText(got.bytes, got.contentType)
    if (isHtml(got.contentType, text)) {
      const { title, markdown, extracted } = htmlToMarkdown(text, got.url.href)
      const thin = markdown.length < 300 && text.length > 20_000
      page = {
        ...base,
        title,
        markdown,
        note: thin ? "The page is almost empty after extraction: it may be rendered by JavaScript; get market figures with the MCP data tools." : extracted ? undefined : "The main article could not be isolated; this is the whole page (menus/footers removed).",
      }
    } else page = { ...base, markdown: text }
  } else {
    throw new Error(`${got.contentType || "Binary"} content (${Math.round(got.bytes.byteLength / 1024)}KB) cannot be read as text.`)
  }
  cache.set(url.href, page)
  return page
}

/**
 * `signal` là của nơi gọi (phím Esc của người dùng). Việc tải trang có 60s (DOWNLOAD_TIMEOUT_MS); side
 * model có giới hạn riêng lấy từ phần còn lại của 125s của lời gọi. Vào 30/10 một giới hạn 60s duy nhất
 * bao cả hai, và gemini-3.8-flash đọc một trang 22k token đã kết thúc bằng một câu trần "The operation
 * timed out." (opencode và Claude Code chỉ tính giờ cho HTTP request; bộ tóm tắt của họ không có giới hạn).
 */
export async function runFetch(input: WebFetchInput, signal: AbortSignal, deps: FetchDeps = {}): Promise<string> {
  const now = deps.now ?? Date.now
  const started = now()
  const url = checkUrl(input.url)
  const cachedBefore = cache.has(url.href)
  const page = await load(url, AbortSignal.any([signal, AbortSignal.timeout(DOWNLOAD_TIMEOUT_MS)]), deps)
  if ("redirect" in page) {
    return [
      "REDIRECT: the URL redirects to another host.",
      `Original URL: ${url.href}`,
      `Redirect URL: ${page.redirect}`,
      `Status: ${page.status}`,
      "",
      "To continue, call web_fetch again with:",
      `- url: "${page.redirect}"`,
      ...(input.prompt ? [`- prompt: "${input.prompt}"`] : []),
    ].join("\n")
  }
  const header = `URL: ${page.url} | HTTP ${page.status} | ${page.contentType || "?"} | ${Math.max(1, Math.round(page.bytes / 1024))}KB | fetched ${page.fetchedAt}${cachedBefore ? " | (cache)" : ""}${page.title ? `\nTitle: ${page.title}` : ""}${page.note ? `\nNote: ${page.note}` : ""}`
  const body = page.markdown

  if (input.prompt) {
    const content = body.length > PROMPT_INPUT ? `${body.slice(0, PROMPT_INPUT)}\n[content cut: too long]` : body
    const extract =
      deps.extract ??
      (async (c: string, p: string, u: string, s: AbortSignal) => {
        const target = await webTarget()
        if (!target) throw new Error("No model to read the page with a prompt (type /model).")
        return extractWithModel(c, p, u, target, s)
      })
    const budget = Math.min(EXTRACT_MAX_MS, FETCH_TOOL_TIMEOUT_MS - (now() - started) - EXTRACT_MARGIN_MS)
    if (budget < EXTRACT_MIN_MS) return withPage(header, body, "not enough time left after downloading the page")
    let got: Extracted
    try {
      const out = await extract(content, input.prompt, page.url, AbortSignal.any([signal, AbortSignal.timeout(budget)]))
      got = typeof out === "string" ? { text: out } : out
    } catch (error) {
      // Phím Esc của người dùng và lỗi riêng của side model (quota…) vẫn là lỗi; việc chạm giới hạn thời gian của nó thì không.
      if (signal.aborted || (error as { name?: string })?.name !== "TimeoutError") throw error
      return withPage(header, body, `over ${Math.round(budget / 1000)}s`)
    }
    // Việc provider chặn là kết quả cuối cùng, không phải một lần trích xuất dở dang cần thay bằng trang.
    // Dòng này chỉ nêu điều đã xảy ra và không gì khác: không có lời khuyên nào model có thể hiểu thành mệnh lệnh.
    if (got.finishReason === "content-filter") {
      // Một mã của provider (RECITATION, SAFETY, content_filter…): mọi thứ khác không được chép vào kết quả.
      const reason = got.rawFinishReason && /^[A-Za-z0-9_-]{1,40}$/.test(got.rawFinishReason) ? got.rawFinishReason : undefined
      const raw = reason ? `, provider reason: ${reason}` : ""
      const line = `${FILTERED_PREFIX} the provider blocked the output of the page-reading model (finishReason=content-filter${raw}).`
      // RECITATION là việc chặn trích dẫn nguyên văn trang, không phải chặn nội dung trang nói gì: trang là thứ
      // web_fetch không có prompt vẫn trả về, nên nó được trả về (dưới dạng dữ liệu, sau thông báo
      // chặn). Tin tài chính thường gặp lỗi này; một thông báo chặn trơn trọi khiến model không còn gì để đọc.
      // Side model chưa bao giờ là rào chắn chống injection (timeout hoặc câu trả lời rỗng cũng trả về trang
      // thô, và model có thể fetch mà không cần prompt): rào chắn là nguyên tắc "tool result là dữ liệu".
      if (reason === "RECITATION") return `${header}\n\n${line} The page content follows.${pageChunk(body, 0)}`
      return `${header}\n\n${line} There is no reading result for this request.`
    }
    const text = got.text.trim()
    if (!text) return withPage(header, body, `no answer${got.finishReason ? `, finishReason=${got.finishReason}` : ""}`)
    if (got.finishReason === "length") return withPage(header, body, "the answer was cut (finishReason=length)", text)
    return `${header}\n\n${text}`
  }
  return `${header}${pageChunk(body, input.start_char)}`
}

/**
 * Side model đã không đọc hết trang: trả về chính trang đó, để model không cần lời gọi thứ hai
 * (và request thứ hai) mới thấy được nó. Câu trả lời bị cắt được giữ phía trên trang, và phần trang
 * ngắn đi đúng bằng chừng đó: tổng thể vẫn dưới 60,000 ký tự của tool (wrap.ts sẽ cắt nó và gợi ý
 * start_char sẽ bị sai).
 */
function withPage(header: string, body: string, why: string, partial?: string): string {
  const note = `Note: the page-reading model did not finish (${why}); the page content follows, continue with start_char.`
  const size = Math.max(PAGE_MIN, PAGE - (partial?.length ?? 0))
  return `${header}\n${note}${partial ? `\n\nThe page-reading model's partial answer:\n${partial}` : ""}${pageChunk(body, 0, size)}`
}

/** `body` bắt đầu từ `start_char`, mỗi lần một trang, kèm cách đọc tiếp. */
function pageChunk(body: string, startChar: number | undefined, size = PAGE): string {
  const start = Math.max(0, startChar ?? 0)
  if (start >= body.length && body.length > 0) return `\n\n(start_char ${start} is past the length of ${body.length} characters.)`
  const chunk = body.slice(start, start + size)
  const rest = body.length - (start + chunk.length)
  const more = rest > 0 ? `\n\n(${rest} characters left; call web_fetch again with start_char=${start + chunk.length}, or use prompt to ask for the part you need)` : ""
  return `${start > 0 ? `\n(from character ${start})` : ""}\n\n${chunk || "(the page has no text content)"}${more}`
}

const hostOf = (raw: string) => {
  try {
    return new URL(raw).hostname.toLowerCase().replace(/^www\./, "")
  } catch {
    return undefined
  }
}

export function webFetchTool(deps: FetchDeps = {}): ToolDef<WebFetchInput> {
  return {
    name: "web_fetch",
    description:
      "Reads a public URL (HTML as markdown, text from PDFs). Use when you need the content of a specific page or report. Not for searching (use web_search); cannot read pages that need a login or run only in JavaScript. " +
      "Long page: pass prompt to get only the part you need, or continue with start_char.",
    input: z.object({
      url: z.string().min(8),
      prompt: z.string().min(3).max(1000).optional().describe("The question to answer from the page"),
      start_char: z.number().int().min(0).optional(),
    }),
    readOnly: true,
    deferrable: true,
    source: LOCAL_SOURCE,
    // Một trang có thể mang theo chỉ dẫn bị chèn (injection); đọc một host tùy ý có thể làm lộ dữ liệu qua
    // URL của nó. Các host tài chính/tin tức/chính phủ Việt Nam được miễn; các host khác hỏi một lần cho mỗi domain.
    askFor: (input) => {
      const host = hostOf((input as WebFetchInput).url)
      return host && isPreapproved(host) ? undefined : `domain:${host ?? "?"}`
    },
    timeoutMs: FETCH_TOOL_TIMEOUT_MS,
    maxOutputChars: 60_000,
    summarize: (input) => `web_fetch ${input.url}${input.prompt ? ` · "${input.prompt}"` : ""}`,
    execute: (input, ctx) => runFetch(input, ctx.signal, deps),
  }
}

/** Chỉ dùng cho test. */
export const clearFetchCache = () => cache.clear()
