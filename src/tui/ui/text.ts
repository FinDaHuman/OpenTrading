/**
 * Các hàm hỗ trợ về độ rộng terminal. Độ rộng lấy từ Bun.stringWidth, hàm này đếm đúng những gì
 * terminal vẽ: tiếng Việt ở dạng NFD (chữ cái gốc + dấu kết hợp) là một ô cho mỗi
 * chữ cái, CJK/emoji là hai ô.
 */

export const width = (text: string) => Bun.stringWidth(text)

/**
 * Cắt còn `max` ô, kết thúc bằng "…" khi có phần bị bỏ đi. Các chuỗi khoảng trắng liên tiếp gộp lại
 * thành một dấu cách, trừ khi có `keepSpaces` (văn bản căn cột như bảng và biểu đồ), khi đó
 * chỉ tab và ký tự xuống dòng bị thay thế.
 */
export function truncate(text: string, max: number, keepSpaces = false): string {
  if (max <= 0) return ""
  const flat = keepSpaces ? text.replace(/\t/g, "  ").replace(/[\r\n]+/g, " ").trimEnd() : text.replace(/\s+/g, " ")
  if (width(flat) <= max) return flat
  let out = ""
  let used = 0
  // Duyệt theo grapheme để một chữ cái không bao giờ bị mất dấu kết hợp của nó.
  for (const { segment } of new Intl.Segmenter().segment(flat)) {
    const w = width(segment)
    if (used + w > max - 1) break
    out += segment
    used += w
  }
  return out.trimEnd() + "…"
}

/** Đệm thêm dấu cách cho đúng `cells` ô (sau khi cắt bớt nếu dài hơn). */
export function pad(text: string, cells: number): string {
  const cut = truncate(text, cells)
  return cut + " ".repeat(Math.max(0, cells - width(cut)))
}

/**
 * Xếp hạng các mục theo chuỗi truy vấn đã gõ (thứ tự của Claude Code / Codex): trùng tên chính xác, tiền tố (ngắn hơn
 * trước), chuỗi con, các ký tự theo đúng thứ tự, rồi đến các từ trong mô tả. Không phân biệt
 * dấu. Chỉ trả về các mục khớp; truy vấn rỗng giữ nguyên thứ tự ban đầu.
 */
export function rank<T>(
  items: T[],
  query: string,
  name: (t: T) => string,
  description: (t: T) => string = () => "",
  aliases: (t: T) => readonly string[] = () => [],
): T[] {
  const q = fold(query.trim())
  if (!q) return items
  const scored: { item: T; score: number; index: number }[] = []
  items.forEach((item, index) => {
    const n = fold(name(item))
    const d = fold(description(item))
    let score = -1
    if (n === q) score = 1000
    else if (n.startsWith(q)) score = 800 - n.length
    else if (n.includes(q)) score = 600 - n.indexOf(q)
    else if (subsequence(n, q)) score = 400 - n.length
    // Một tên khác (tên phụ): gõ đủ thì xếp ngay dưới tên trùng chính xác; gõ một phần thì xếp dưới mọi mục khớp theo tên
    // (để "/q" vẫn chọn /quyetdinh, không phải /exit qua "quit") và trên các mô tả. Không xét ký tự theo thứ tự.
    for (const alias of aliases(item).map(fold)) {
      if (alias === q) score = Math.max(score, 999)
      else if (alias.startsWith(q)) score = Math.max(score, 300 - alias.length)
      else if (alias.includes(q)) score = Math.max(score, 250 - alias.indexOf(q))
    }
    if (score < 0 && d.split(/[^a-z0-9]+/).some((w) => w.startsWith(q))) score = 200
    else if (score < 0 && d.includes(q)) score = 100
    if (score >= 0) scored.push({ item, score, index })
  })
  return scored.sort((a, b) => b.score - a.score || a.index - b.index).map((s) => s.item)
}

/** Chuyển thành chữ thường và bỏ dấu tiếng Việt (đ → d), để "phan tich" tìm được "phân tích". */
export function fold(text: string) {
  return text
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/đ/g, "d")
    .replace(/Đ/g, "D")
    .toLowerCase()
}

function subsequence(text: string, query: string) {
  let i = 0
  for (const ch of text) if (ch === query[i]) i++
  return i === query.length
}
