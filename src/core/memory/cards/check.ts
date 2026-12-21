import { policyRule } from "../policy"
import type { LimitKey } from "../limits"
import { requiredText } from "../store/text"
import type { RawCardBlock } from "./block"
import type { CardDraft, CardKind } from "./types"

/**
 * Một khối thẻ có trở thành thẻ hay không (spec 007 YC-018, YC-019, YC-022). Kiểm tra bằng code, không bao giờ bằng model:
 * - loại thẻ là loại mà bảng chính sách cho phép agent chính đề xuất (ràng buộc, phong cách, bài học; không bao giờ là luận điểm
 *   hay quyết định);
 * - ràng buộc hoặc phong cách phải chứa nguyên văn lời của chính người dùng trong lượt này (research R-10), để văn bản từ
 *   trang web, tool hay sub-agent không thể trở thành quy tắc (MINJA);
 * - mọi trường đều qua cùng các giới hạn và kiểm tra secret như form của spec-003.
 */

const KINDS: Record<string, { kind: CardKind; fields: Record<string, LimitKey>; quote: boolean }> = {
  rang_buoc: { kind: "constraint", fields: { noi_dung: "constraintItem" }, quote: true },
  cach_trinh_bay: { kind: "style", fields: { noi_dung: "constraintItem" }, quote: true },
  bai_hoc: { kind: "lesson", fields: { tieu_de: "lessonTitle", tom_tat: "lessonSummary" }, quote: false },
}

/** Trích dẫn ngắn hơn mức này chứng minh được rất ít: "tôi", "không" có trong hầu hết tin nhắn. */
const MIN_QUOTE_CHARS = 8

const norm = (s: string) => s.normalize("NFC").replace(/\s+/g, " ").trim().toLocaleLowerCase("vi")

/** Trích dẫn là một chuỗi liên tiếp các từ người dùng đã gõ (bỏ qua hoa thường, khoảng trắng và dạng Unicode). */
export function quoteMatches(quote: string, typed: string): boolean {
  const q = norm(quote.replace(/^["“«]|["”»]$/g, ""))
  return q.length >= MIN_QUOTE_CHARS && norm(typed).includes(q)
}

/** Kết thúc một mệnh đề trong tin nhắn của người dùng: một quy tắc phải bắt đầu và kết thúc tại đó. */
const CLAUSE_EDGE = /[.,;:!"“”'()\-–—]/

/**
 * Quy tắc là nguyên một mệnh đề người dùng đã gõ (config `memory.cardsAutoSave`): nó bắt đầu ở đầu
 * tin nhắn hoặc sau một dấu câu và kết thúc ở cuối hoặc trước một dấu câu, không bao giờ là câu hỏi. Một chuỗi từ
 * nằm giữa một mệnh đề là chưa đủ: "khuyến nghị mua VNM" nằm trong "đừng bao giờ khuyến nghị mua VNM", với
 * nghĩa ngược lại (#312 review F1).
 */
export function ruleIsVerbatim(rule: string, typed: string): boolean {
  const r = norm(rule.replace(/^["“«]|["”»]$/g, "").replace(/[.!;]+\s*$/, ""))
  if (r.length < MIN_QUOTE_CHARS) return false
  const t = norm(typed)
  for (let at = t.indexOf(r); at >= 0; at = t.indexOf(r, at + 1)) {
    const before = t.slice(0, at).trimEnd()
    const after = t.slice(at + r.length).trimStart()
    const starts = before === "" || CLAUSE_EDGE.test(before.at(-1)!)
    const ends = after === "" || (CLAUSE_EDGE.test(after[0]!) && after[0] !== "?")
    if (starts && ends) return true
  }
  return false
}

/** `typed`: lời của chính người dùng trong lượt này, đã bỏ các thông báo (topics.ts typedText). */
export function acceptCard(raw: RawCardBlock, ctx: { typed: string }): CardDraft | undefined {
  const spec = raw.loai ? KINDS[raw.loai] : undefined
  if (!spec || !raw.fields) return undefined
  if (!policyRule("main_agent", "propose", spec.kind)) return undefined
  const allowed = new Set([...Object.keys(spec.fields), ...(spec.quote ? ["cau_goc"] : [])])
  if (Object.keys(raw.fields).some((k) => !allowed.has(k))) return undefined
  const values: Record<string, string> = {}
  try {
    for (const [field, limit] of Object.entries(spec.fields)) values[field] = requiredText(field, raw.fields[field] ?? "", limit)
  } catch {
    return undefined
  }
  if (!ctx.typed.trim()) return undefined
  if (spec.quote) {
    const quote = raw.fields.cau_goc?.trim()
    if (!quote || !quoteMatches(quote, ctx.typed)) return undefined
    return { kind: spec.kind, text: values.noi_dung, quote, verbatim: ruleIsVerbatim(values.noi_dung!, ctx.typed) }
  }
  return { kind: spec.kind, title: values.tieu_de, summary: values.tom_tat }
}
