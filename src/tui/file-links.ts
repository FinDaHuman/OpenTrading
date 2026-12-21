import { statSync } from "node:fs"
import path from "node:path"
import { pathToFileURL } from "node:url"
import { MAX_LINK_URL_BYTES, type CliRenderer } from "@opentui/core"
import { createSignal, type Accessor } from "solid-js"

/**
 * Đường dẫn file bấm được trong transcript (#345): hyperlink OSC 8, qua cơ chế link sẵn có của OpenTUI.
 *
 * Không có gì thay đổi trừ khi terminal báo là hiểu OSC 8 (`renderer.capabilities.hyperlinks`,
 * được phát hiện tự động, kể cả multiplexer): fallback là văn bản thường như trước. Chỉ link các file
 * thường đang tồn tại dưới các gốc workspace (thư mục chính và các thư mục /add-dir), không bao giờ link file mà
 * một cú bấm có thể chạy (chỉ các loại xem được; script hay chương trình sẽ chạy bằng handler của nó), không bao giờ link
 * đường dẫn UNC (stat ở đó có thể làm treo một frame), không bao giờ link dài hơn mức renderer giữ. OPENTRADING_HYPERLINKS=0
 * tắt tính năng; OPENTRADING_HYPERLINKS=1 bật nó ở nơi không phát hiện được terminal (hyperlinkEnvironment).
 */

/**
 * Các loại file mà cú bấm mở ra để xem. Là danh sách cho phép: trên Windows cú bấm đi tới handler của file,
 * và một loại script (.bat, .ps1, .js, .py…) sẽ bị chạy thay vì được mở.
 */
const VIEWABLE = new Set(
  "md markdown txt csv tsv json jsonl log yaml yml toml xml pdf png jpg jpeg gif webp svg xlsx xls docx pptx ts tsx".split(" "),
)

/** Nơi tra cứu đường dẫn tương đối: các gốc workspace. Do app thiết lập. */
let roots: () => readonly string[] = () => []
export function setLinkRoots(get: () => readonly string[]) {
  roots = get
  known.clear()
}

/** Kết quả tra cứu theo gốc và token. Lần không tìm thấy chỉ được giữ ngắn: file có thể được ghi ngay sau đó. */
const known = new Map<string, { href?: string; at: number }>()
const KNOWN_MAX = 2000
const MISS_MS = 2000

/** File mà token đường dẫn chỉ tới, nằm trong một gốc, dưới dạng URL file://; undefined khi không phải file để link. */
export function fileHref(token: string): string | undefined {
  const list = roots()
  const key = `${list.join("\u0000")}\u0000${token}`
  const hit = known.get(key)
  if (hit && (hit.href || Date.now() - hit.at < MISS_MS)) return hit.href
  const href = resolve(token, list)
  if (known.size >= KNOWN_MAX) known.clear()
  known.set(key, { href, at: Date.now() })
  return href
}

const isUnc = (p: string) => /^[\\/]{2}/.test(p)
const inside = (root: string, file: string) => {
  const rel = path.relative(root, file)
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel))
}

function resolve(token: string, list: readonly string[]): string | undefined {
  // Dấu hai chấm sau ký tự ổ đĩa là URL hoặc NTFS stream (x.exe::$DATA sẽ mở file exe).
  if (!token || isUnc(token) || token.slice(/^[A-Za-z]:[\\/]/.test(token) ? 2 : 0).includes(":")) return undefined
  if (!VIEWABLE.has(path.extname(token).slice(1).toLowerCase())) return undefined
  const candidates = path.isAbsolute(token) ? [path.resolve(token)] : list.map((root) => path.resolve(root, token))
  for (const file of candidates) {
    if (isUnc(file) || !list.some((root) => inside(path.resolve(root), file))) continue
    try {
      if (!statSync(file).isFile()) continue
    } catch {
      continue
    }
    // Dấu ngoặc và khoảng trắng sẽ kết thúc đích của link markdown; dấu nháy thì an toàn cả hai cách.
    const href = pathToFileURL(file).href.replace(/[()]/g, (c) => (c === "(" ? "%28" : "%29"))
    if (Buffer.byteLength(href) > MAX_LINK_URL_BYTES) return undefined
    return href
  }
  return undefined
}

/**
 * Một chuỗi trông như đường dẫn: tuỳ chọn bắt đầu bằng ổ đĩa, ./, ../ hoặc /, các đoạn gồm chữ cái (cả tiếng Việt),
 * chữ số, `._-+@`, nối bằng / hoặc \, kết thúc bằng phần mở rộng. `:12` hoặc `:12:3` phía sau được để ngoài token.
 */
const PATH = /(?:[A-Za-z]:[\\/]|\.{1,2}[\\/]|[\\/])?(?:[\p{L}\p{N}_.+@-]+[\\/])*[\p{L}\p{N}_+@-][\p{L}\p{N}_.+@-]*\.[\p{L}\p{N}]{1,10}/gu

export type Segment = { text: string; href?: string }

/** `text` được cắt thành các đoạn thường và các đường dẫn file đã link; một đoạn thường khi không có gì để link. */
export function linkSegments(text: string): Segment[] {
  const out: Segment[] = []
  let at = 0
  for (const m of text.matchAll(PATH)) {
    const start = m.index!
    // Là một phần của từ dài hơn hoặc URL (…/x.html, a@b.com): để nguyên.
    const before = text[start - 1]
    if (before && /[\p{L}\p{N}_.:/\\@-]/u.test(before)) continue
    const href = fileHref(m[0])
    if (!href) continue
    if (start > at) out.push({ text: text.slice(at, start) })
    out.push({ text: m[0], href })
    at = start + m[0].length
  }
  if (at < text.length || out.length === 0) out.push({ text: text.slice(at) })
  return out
}

/**
 * Markdown với đường dẫn file được biến thành link: một inline code span mà toàn bộ nội dung là một file
 * (`` `src/x.ts` `` → `` [`src/x.ts`](file://…) ``) và một đường dẫn trần trong văn bản. Code block có rào và thụt lề,
 * link có sẵn, autolink, URL và HTML được giữ nguyên, nên khi bật link màn hình vẫn hiện
 * đúng các ký tự như cũ.
 */
export function linkMarkdown(markdown: string): string {
  if (!markdown) return markdown
  const lines = markdown.split("\n")
  let fence: string | undefined
  let prevBlank = true
  let inList = false
  return lines
    .map((line) => {
      // Thụt lề bao nhiêu cũng được: rào code trong một mục danh sách thường thụt 4+ dấu cách. Nhận nhầm
      // quá nhiều thành rào chỉ làm mất một link.
      const opener = /^\s*(`{3,}|~{3,})/.exec(line)
      if (fence) {
        if (opener && opener[1]![0] === fence[0] && opener[1]!.length >= fence.length && !line.slice(opener[0].length).trim()) fence = undefined
        return line
      }
      if (opener) {
        fence = opener[1]
        return line
      }
      const blank = !line.trim()
      if (!blank && /^ {0,3}([-*+]|\d{1,9}[.)])\s/.test(line)) inList = true
      else if (blank) {
        /* danh sách vẫn tiếp tục qua dòng trống khi phần theo sau được thụt lề */
      } else if (!/^\s/.test(line)) inList = false
      // Code thụt lề: bốn dấu cách (hoặc một tab) sau một dòng trống, bên ngoài danh sách.
      const indentedCode = /^( {4}|\t)/.test(line) && prevBlank && !inList
      prevBlank = blank || (indentedCode && prevBlank)
      return indentedCode ? line : linkInline(line)
    })
    .join("\n")
}

/** Code span, link, autolink, URL, thẻ HTML và escape bằng dấu gạch chéo ngược: được khớp để bỏ qua hoặc link. */
const INLINE = /(`+)([^`]|[^`][\s\S]*?[^`])\1(?!`)|!?\[[^\]]*\]\([^)]*\)|!?\[[^\]]*\]\[[^\]]*\]|<[^>\s]+>|[a-z][a-z0-9+.-]+:\/\/\S+|\\[!-/:-@[-`{-~]/gi

function linkInline(line: string): string {
  let out = ""
  let at = 0
  for (const m of line.matchAll(INLINE)) {
    const start = m.index!
    out += linkProse(line.slice(at, start))
    const [whole, ticks, body] = m
    if (ticks && body !== undefined) {
      // Một code span chỉ được link khi toàn bộ nội dung (bỏ một dấu cách mỗi bên) là một file.
      const content = body.startsWith(" ") && body.endsWith(" ") && body.trim() ? body.slice(1, -1) : body
      const href = !content.trim() || content !== content.trim() ? undefined : fileHref(content)
      out += href ? `[${whole}](${href})` : whole
    } else out += whole
    at = start + whole.length
  }
  return out + linkProse(line.slice(at))
}

/** Đường dẫn trần trong văn bản. Ký tự đặc biệt của markdown trong đường dẫn (`_`, `*`) sẽ bị đọc là nhấn mạnh: các đường dẫn đó giữ nguyên. */
function linkProse(text: string): string {
  if (!text) return text
  return linkSegments(text)
    .map((s) => (s.href && !/[*_[\]<>]/.test(s.text) ? `[${s.text}](${s.href})` : s.text))
    .join("")
}

/**
 * Môi trường renderer cho OPENTRADING_HYPERLINKS=1: ép bật hỗ trợ OSC 8 của OpenTUI (qua
 * FORCE_HYPERLINK của chính nó). Cần ở nơi không phát hiện được terminal, vd. PowerShell mở bằng Win+R rồi
 * chuyển sang Windows Terminal (không có WT_SESSION, không trả lời XTVERSION). FORCE_HYPERLINK đặt tường minh sẽ được ưu tiên.
 */
export function hyperlinkEnvironment(env: NodeJS.ProcessEnv = process.env): Record<string, string> {
  return env.OPENTRADING_HYPERLINKS === "1" && env.FORCE_HYPERLINK === undefined ? { FORCE_HYPERLINK: "1" } : {}
}

const perRenderer = new WeakMap<CliRenderer, Accessor<boolean>>()

/**
 * True khi terminal nhận link OSC 8. `capabilities` là null cho tới khi terminal trả lời, nên hàm này
 * theo dõi sự kiện "capabilities" của renderer; một listener cho mỗi renderer, dù bao nhiêu dòng hỏi.
 */
export function useLinks(renderer: CliRenderer): Accessor<boolean> {
  const known = perRenderer.get(renderer)
  if (known) return known
  const on = (caps: { hyperlinks?: boolean } | null | undefined) => caps?.hyperlinks === true && process.env.OPENTRADING_HYPERLINKS !== "0"
  const [links, setLinks] = createSignal(on(renderer.capabilities))
  renderer.on("capabilities", (caps: { hyperlinks?: boolean }) => setLinks(on(caps)))
  perRenderer.set(renderer, links)
  return links
}
