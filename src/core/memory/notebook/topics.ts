import { fold } from "../../skills/catalog"
import { splitNotices } from "../../subagents/notification"

/**
 * Một lượt nói về những đối tượng nào, chỉ từ những gì người dùng gõ. Kết quả của một sub-agent liệt kê hai mươi
 * mã cổ phiếu đi kèm phía trước chữ của người dùng; nếu đếm nó thì sẽ chèn hai mươi luận điểm không ai yêu cầu.
 */

export interface MatchEntry {
  subjectId: number
  aliases: readonly string[]
  uppercaseOnly: boolean
}

/** Chữ của chính người dùng, không có thông báo của sub-agent và ultradesk; `noticeOnly` khi không còn gì khác. */
export function typedText(query: string): { text: string; noticeOnly: boolean } {
  const { notices, rest } = splitNotices(query)
  return { text: rest, noticeOnly: notices.length > 0 && rest === "" }
}

const WORD = /[\p{L}\p{N}]/u
const SPACE = /\s/u

/**
 * Văn bản đã gấp (không dấu, chữ thường, mỗi chuỗi khoảng trắng còn một khoảng trắng) kèm, với mỗi ký tự đã gấp,
 * chỉ số trong văn bản NFC mà nó đến từ đó. Việc gấp làm thay đổi độ dài, nên một vị trí khớp chỉ bao giờ được
 * ánh xạ ngược qua bảng này, không bao giờ dùng lại làm chỉ số vào văn bản gốc.
 */
function folded(nfc: string): { text: string; origin: number[] } {
  let text = ""
  const origin: number[] = []
  let at = 0
  for (const ch of nfc) {
    if (SPACE.test(ch)) {
      if (!text.endsWith(" ")) {
        text += " "
        origin.push(at)
      }
    } else {
      const f = fold(ch)
      text += f
      for (let k = 0; k < f.length; k++) origin.push(at)
    }
    at += ch.length
  }
  return { text, origin }
}

/** Một tên hoặc một truy vấn như việc so khớp nhìn thấy: NFC, không dấu, chữ thường, khoảng trắng đơn, đã trim. */
export const foldName = (text: string) => folded(text.normalize("NFC")).text.trim()

/** Vị trí bắt đầu của lần xuất hiện nguyên từ đầu tiên của `key` trong `text`, hoặc -1. */
function firstWord(text: string, key: string): number {
  if (!key) return -1
  for (let i = text.indexOf(key); i >= 0; i = text.indexOf(key, i + 1)) {
    const before = text[i - 1]
    const after = text[i + key.length]
    if ((before === undefined || !WORD.test(before)) && (after === undefined || !WORD.test(after))) return i
  }
  return -1
}

/**
 * Các đối tượng được nhắc tới trong `text`, theo thứ tự xuất hiện đầu tiên, mỗi cái một lần. Bí danh khớp theo nguyên từ,
 * bỏ qua hoa thường và dấu; một đối tượng chỉ viết hoa ("TIN") chỉ khớp với dạng viết hoa của nó, nên
 * từ "tin" (tin tức) không chèn một luận điểm.
 */
export function detectSubjects(text: string, table: readonly MatchEntry[]): number[] {
  const nfc = text.normalize("NFC")
  const loose = folded(nfc)
  const hits: { subjectId: number; at: number; length: number }[] = []
  for (const entry of table) {
    let best: { at: number; length: number } | undefined
    for (const alias of entry.aliases) {
      const name = alias.normalize("NFC").trim()
      let at: number
      if (entry.uppercaseOnly) {
        at = firstWord(nfc, name.toLocaleUpperCase("vi"))
      } else {
        const i = firstWord(loose.text, foldName(name))
        at = i < 0 ? -1 : loose.origin[i]!
      }
      if (at >= 0 && (!best || at < best.at || (at === best.at && name.length > best.length))) {
        best = { at, length: name.length }
      }
    }
    if (best) hits.push({ subjectId: entry.subjectId, ...best })
  }
  return hits.sort((a, b) => a.at - b.at || b.length - a.length || a.subjectId - b.subjectId).map((h) => h.subjectId)
}
