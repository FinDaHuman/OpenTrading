/**
 * Phần nào của một câu trả lời đang streaming được giao cho bộ render markdown.
 *
 * OpenTUI hiển thị một bản xem trước đồng bộ của khối cuối cùng và thay nó bằng kết quả tree-sitter
 * ngay sau đó; nếu đưa vào cú pháp khối mới gõ dở (`## Kế`, `| a |`, một `**` chưa đóng) thì mỗi
 * khung hình sẽ nhảy qua lại giữa ký hiệu thô và văn bản đã định dạng. Vì vậy, giống Claude Code và
 * Codex, mỗi dòng chỉ được hiển thị khi đã kết thúc, kèm hai nới lỏng cho đoạn văn một dòng chậm
 * và cho bảng:
 * - dòng cuối chưa xong vẫn được hiển thị (kèm con trỏ) khi nó là văn xuôi thường hoặc một mục
 *   list/quote đã có chữ, tính đến ký hiệu inline đầu tiên còn đang mở;
 * - một bảng kẻ ống (pipe table) ở cuối được giữ lại cho đến khi một dòng không thuộc bảng xuất hiện
 *   (cơ chế table holdback của Codex), để lưới được dàn trang một lần thay vì cân lại ở mỗi hàng.
 */

export interface StreamView {
  /** Markdown cần render. */
  markdown: string
  /** Số hàng của một bảng đang bị giữ lại bên dưới phần markdown (0 khi không có). */
  heldTableRows: number
}

export const STREAM_CURSOR = " ▍"

const FENCE = /^\s{0,3}(`{3,}|~{3,})/
const TABLE_ROW = /^\s*\|/
const TABLE_RULE = /^\s*\|?\s*:?-{2,}/
/** Một mục list hoặc quote đã có chữ: loại khối của nó không thể thay đổi nữa. */
const ITEM_WITH_TEXT = /^\s*([-*+]|\d{1,9}[.)]|>)\s+\S/
/** Mọi thứ khác mở đầu bằng cú pháp khối, hoặc vẫn có thể biến thành cú pháp khối. */
const BLOCK_START = /^\s*(#|\||>|[-*+](\s|$)|\d{1,9}[.)]?(\s|$)|`{1,3}|~{1,3}|[-*_=]+\s*$)/

/**
 * Dòng tính đến ký hiệu inline đầu tiên còn đang mở (`**`, `` ` ``, `*`, một link), thứ mà bản xem trước
 * sẽ hiển thị thô cho đến khi nó đóng lại. Cắt ở đó thay vì ẩn cả dòng giúp chữ đã có
 * trên màn hình không biến mất khi một ký hiệu được mở.
 */
function settled(line: string) {
  const open = (re: RegExp) => {
    const at = [...line.matchAll(re)].map((m) => m.index)
    return at.length % 2 === 1 ? at[at.length - 1]! : Infinity
  }
  // Một `*` đứng riêng (không thuộc `**`, không phải ký hiệu mục list) là in nghiêng.
  const lone = /(?<!\*)\*(?!\*)/g
  const marker = /^\s*[*]\s/.exec(line)?.[0].length ?? 0
  const singles = [...line.slice(marker).matchAll(lone)].map((m) => m.index + marker)
  // Một link đang được gõ: `[nhãn`, `[nhãn]`, `[nhãn](https://…`.
  const link = /\[[^\]]*(\](\([^)]*)?)?$/.exec(line)?.index ?? Infinity
  const cut = Math.min(open(/\*\*/g), open(/`/g), singles.length % 2 === 1 ? singles[singles.length - 1]! : Infinity, link)
  return cut === Infinity ? line : line.slice(0, cut).trimEnd()
}

/** Phần của dòng cuối chưa xong có thể hiển thị, hoặc "" nếu không hiển thị phần nào. */
function partialLine(line: string) {
  if (!line.trim() || (BLOCK_START.test(line) && !ITEM_WITH_TEXT.test(line))) return ""
  const shown = settled(line)
  // Một mục bị cắt về chỉ còn ký hiệu trơn sẽ biến thành một khối khác.
  return ITEM_WITH_TEXT.test(shown) || (shown.trim() && !BLOCK_START.test(shown)) ? shown : ""
}

export function streamView(text: string, done: boolean): StreamView {
  if (done) return { markdown: text.trimEnd(), heldTableRows: 0 }
  const cut = text.lastIndexOf("\n")
  const lines = cut < 0 ? [] : text.slice(0, cut).split("\n")
  const partial = text.slice(cut + 1)

  let fence: string | undefined
  for (const line of lines) {
    const m = FENCE.exec(line)
    if (!m) continue
    if (!fence) fence = m[1]![0]!
    else if (m[1]![0] === fence) fence = undefined
  }

  // Một bảng vẫn đang dài thêm: các hàng cuối của nó phải chờ đến khi dòng sau chúng cho thấy bảng đã kết thúc.
  let held = 0
  if (!fence && (partial === "" || TABLE_ROW.test(partial))) {
    let start = lines.length
    while (start > 0 && TABLE_ROW.test(lines[start - 1]!)) start--
    if (start < lines.length) {
      held = lines.slice(start).filter((l) => !TABLE_RULE.test(l)).length + (partial.trim() ? 1 : 0)
      lines.length = start
    }
  }

  let body = lines.join("\n")
  if (held === 0 && partial) {
    if (fence) {
      // Code: dòng là văn bản thường, trừ khi đó là một hàng rào đóng (closing fence) đang được gõ.
      if (!/^\s*(`+|~+)\s*$/.test(partial)) body += (body ? "\n" : "") + partial
    } else {
      const shown = partialLine(partial)
      if (shown) body += (body ? "\n" : "") + shown + STREAM_CURSOR
    }
  }
  return { markdown: body.trimEnd(), heldTableRows: held }
}
