import { Readability } from "@mozilla/readability"
import { parseHTML } from "linkedom"
import TurndownService from "turndown"
// @ts-expect-error turndown-plugin-gfm không đi kèm định nghĩa kiểu (types)
import { gfm } from "turndown-plugin-gfm"

/** Charset lấy từ header Content-Type, nếu không có thì từ <meta charset>, nếu không nữa thì UTF-8. Một số trang VN vẫn dùng windows-1258. */
export function decodeText(bytes: Uint8Array, contentType: string): string {
  const fromHeader = contentType.match(/charset=["']?([\w-]+)/i)?.[1]
  const head = new TextDecoder("latin1").decode(bytes.slice(0, 2048))
  const fromMeta = head.match(/<meta[^>]+charset=["']?([\w-]+)/i)?.[1]
  const label = (fromHeader ?? fromMeta ?? "utf-8").toLowerCase()
  try {
    return new TextDecoder(label).decode(bytes)
  } catch {
    return new TextDecoder("utf-8").decode(bytes)
  }
}

export const isPdf = (contentType: string, bytes: Uint8Array) =>
  /application\/pdf/i.test(contentType) || (bytes[0] === 0x25 && bytes[1] === 0x50 && bytes[2] === 0x44 && bytes[3] === 0x46)

export const isHtml = (contentType: string, text: string) => /html|xml/i.test(contentType) || /^\s*<(!doctype html|html)/i.test(text)

/** Các kiểu dạng văn bản được đọc nguyên như vậy; mọi kiểu khác là nhị phân. */
export const isTextual = (contentType: string) => !contentType || /^(text\/|application\/(json|xml|javascript|x-ndjson|ld\+json|rss|atom))/i.test(contentType)

let turndown: TurndownService | undefined
function markdowner() {
  if (!turndown) {
    turndown = new TurndownService({ headingStyle: "atx", codeBlockStyle: "fenced", bulletListMarker: "-" })
    turndown.use(gfm)
    turndown.remove(["script", "style", "noscript", "iframe", "form", "button"])
    turndown.remove((node) => node.nodeName.toLowerCase() === "svg")
    // Ảnh tốn token và model không thể nhìn thấy chúng ở đây.
    turndown.addRule("no-images", { filter: "img", replacement: () => "" })
  }
  return turndown
}

/**
 * Nội dung chính dưới dạng markdown: Readability chọn ra bài viết (các trang cafef/vietstock phần lớn là
 * menu và quảng cáo), turndown giữ lại link, bảng và tiêu đề. Các trang Readability không đọc được
 * (bảng dữ liệu, trang danh sách) sẽ fallback về toàn bộ body trừ nav/header/footer.
 */
export function htmlToMarkdown(html: string, baseUrl: string): { title?: string; markdown: string; extracted: boolean } {
  const { document } = parseHTML(html)
  try {
    const base = document.createElement("base")
    base.setAttribute("href", baseUrl)
    document.head?.prepend(base)
  } catch {
    // không có <head>: link tương đối vẫn là tương đối
  }
  const title = document.querySelector("title")?.textContent?.trim() || undefined
  let article: { title?: string | null; content?: string | null; textContent?: string | null } | null = null
  try {
    article = new Readability(document.cloneNode(true) as unknown as Document, { charThreshold: 300 }).parse()
  } catch {
    article = null
  }
  if (article?.content && (article.textContent?.trim().length ?? 0) > 300) {
    return { title: article.title?.trim() || title, markdown: tidy(markdowner().turndown(article.content)), extracted: true }
  }
  for (const el of document.querySelectorAll("nav, header, footer, aside, script, style, noscript, svg, form")) el.remove()
  // Menu, thanh bên và ô quảng cáo là các div thường trên nhiều trang tin tức VN.
  for (const el of document.querySelectorAll("[class], [id]")) {
    const tag = `${el.getAttribute("class") ?? ""} ${el.getAttribute("id") ?? ""}`.toLowerCase()
    if (/(^|[\s_-])(menu|nav|navbar|breadcrumb|sidebar|footer|header|banner|ads?|advert|social|share|popup|modal|cookie)([\s_-]|$)/.test(tag)) el.remove()
  }
  return { title, markdown: tidy(markdowner().turndown(document.body?.innerHTML ?? html)), extracted: false }
}

const tidy = (md: string) =>
  md
    .replace(/\[\s*\]\([^)]*\)/g, "") // link bị rỗng sau khi ảnh đã bị bỏ
    .replace(/^\s*[-*]\s*$/gm, "")
    .replace(/\n{3,}/g, "\n\n")
    .trim()

/** Văn bản của một file PDF (công bố thông tin, báo cáo của công ty chứng khoán). PDF scan không có lớp văn bản: sẽ báo như vậy. */
export async function pdfToText(bytes: Uint8Array): Promise<{ text: string; pages: number }> {
  const { extractText, getDocumentProxy } = await import("unpdf")
  const doc = await getDocumentProxy(bytes)
  const { text, totalPages } = await extractText(doc, { mergePages: true })
  return { text: String(text).replace(/[ \t]+\n/g, "\n").trim(), pages: totalPages }
}
