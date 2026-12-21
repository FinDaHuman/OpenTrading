import type { NotebookEntry, NotebookGroup } from "./admin"
import { recalledLength, recallCharLimit } from "./pack"
import { renderThesisBlock } from "./render"
import type { AnyDraft, ConstraintDraft, LessonDraft, ThesisDraft } from "./drafts"
import { draftFields, type FormGroup } from "./form-model"
import { foldName } from "./topics"

/**
 * Các cảnh báo mà một form hiển thị trước khi lưu. Không cảnh báo nào chặn việc lưu: một pattern không thể biết ý định của người dùng, nên một
 * cảnh báo sai tốn một lần nhấn phím trong khi một lần chặn sẽ cản một mục hợp lệ. Mỗi bảng pattern là một
 * danh sách cố định; thêm một pattern là một dòng cộng một test case. Thông điệp nêu tên pattern, không bao giờ nêu văn bản.
 */

export type WarningKind = "hard_rule" | "figure" | "duplicate" | "too_long"

export interface DraftWarning {
  kind: WarningKind
  field: string
  message: string
  duplicateOf?: { group: NotebookGroup; id: number }
}

const NOT_WORD = String.raw`(?<![\p{L}\p{N}])`
const END = String.raw`(?![\p{L}\p{N}])`
const phrase = (p: string) => new RegExp(NOT_WORD + p.replace(/ /g, String.raw`\s+`) + END, "u")

/**
 * Một quy tắc cứng được lưu thành bài học sẽ không còn được áp dụng luôn luôn, mà không ai được báo: sự nhầm lẫn gây hại nhất
 * giữa hai phần. So khớp trên văn bản NFC chữ thường còn dấu; các cụm nhiều từ còn được so
 * trên văn bản đã gấp (gõ không dấu). "cấm" không có dạng gấp: khi gấp nó thành "cảm", "cám" cũng vậy.
 */
const HARD_RULES: readonly { label: string; accented: RegExp; folded?: RegExp }[] = [
  { label: "không bao giờ", accented: phrase("không bao giờ"), folded: phrase("khong bao gio") },
  { label: "tuyệt đối không", accented: phrase("tuyệt đối không"), folded: phrase("tuyet doi khong") },
  { label: "cấm", accented: phrase("cấm") },
  { label: "không được", accented: phrase("không được"), folded: phrase("khong duoc") },
  // Một giới hạn vị thế ("tối đa 15% danh mục"), có hoặc không có "danh mục" và một khoảng trắng trước "%".
  {
    label: "tối đa … %",
    accented: new RegExp(NOT_WORD + String.raw`tối\s+đa\s*\d+(?:[.,]\d+)?\s*%`, "u"),
    folded: new RegExp(NOT_WORD + String.raw`toi\s+da\s*\d+(?:[.,]\d+)?\s*%`, "u"),
  },
]

/**
 * Giá và dự báo: notebook không phải một nguồn dữ liệu, và một giá đã cũ được đọc lại như một sự thật là một con số
 * bịa ra. Riêng số và phần trăm là các ngưỡng ("biên gộp dưới 10%"), nên chỉ một con số có
 * đơn vị tiền tệ, hoặc một cụm từ về giá hay dự báo, mới gây cảnh báo.
 */
const FIGURES: readonly RegExp[] = [
  new RegExp(String.raw`\d[\d.,]*\s*(?:đồng|đ|vnđ|vnd|nghìn|ngàn|k|triệu|tỷ|tỉ)` + END, "u"),
  phrase("giá mục tiêu"),
  phrase("giá hiện tại"),
  phrase("dự báo"),
  phrase("sẽ lên"),
  phrase("sẽ xuống"),
  phrase("sẽ đạt"),
]

const FIGURE_MESSAGE =
  "Có vẻ đây là giá hoặc dự báo. Sổ ghi nhớ không phải nguồn số liệu; model sẽ lấy số mới bằng tool. " +
  "Vẫn lưu nếu đây là ngưỡng của bạn."

const hardRuleMessage = (label: string) =>
  `Câu này có dạng một luật cứng («${label}»). Bài học chỉ được model đọc khi cần, không luôn được áp dụng. ` +
  "Muốn luôn áp dụng thì lưu thành ràng buộc."

function hardRule(text: string): string | undefined {
  const lower = text.normalize("NFC").toLocaleLowerCase("vi")
  const folded = foldName(text)
  return HARD_RULES.find((r) => r.accented.test(lower) || (r.folded?.test(folded) ?? false))?.label
}

const isFigure = (text: string) => {
  const lower = text.normalize("NFC").toLocaleLowerCase("vi")
  return FIGURES.some((p) => p.test(lower))
}

/** Ràng buộc và phong cách dùng chung một dãy id; bài học có dãy riêng. */
const sameTable = (a: NotebookGroup, b: NotebookGroup) => (a === "lesson") === (b === "lesson")

/** Văn bản mà một mục được so sánh theo: toàn bộ văn bản của một ràng buộc hay phong cách, tiêu đề của một bài học. */
const entryText = (e: NotebookEntry) => e.text ?? e.title

function duplicate(
  group: FormGroup,
  value: string,
  existing: readonly NotebookEntry[],
  self?: { group: NotebookGroup; id: number },
): DraftWarning | undefined {
  const key = foldName(value)
  if (!key) return undefined
  const field = group === "lesson" ? "title" : "text"
  const hit = existing.find(
    (e) =>
      (e.group === "constraint" || e.group === "style" || e.group === "lesson") &&
      !(self && self.id === e.id && sameTable(self.group, e.group)) &&
      foldName(entryText(e)) === key,
  )
  if (!hit) return undefined
  const message =
    hit.group === "constraint"
      ? `Trùng ràng buộc #${hit.id}.`
      : hit.group === "style"
        ? `Trùng cách trình bày #${hit.id}.`
        : group === "lesson"
          ? `Trùng tiêu đề bài học #${hit.id}. Sửa #${hit.id} trong /memory thay vì tạo mới?`
          : `Trùng tiêu đề bài học #${hit.id}.`
  return { kind: "duplicate", field, message, duplicateOf: { group: hit.group, id: hit.id } }
}

/**
 * Một luận điểm có khối dài hơn mức một lượt có thể mang sẽ không bao giờ được chèn ở tier đó: model chỉ nhận
 * một con trỏ và phải gọi memory_read. Đo như reminder gửi nó (không có chi tiết; một mã ngắn, một ngành).
 */
function tooLong(d: ThesisDraft): DraftWarning | undefined {
  const block = renderThesisBlock(
    { subjectId: 0, display: "MÃ", version: 1, text: d.text, conditions: d.conditions, reviewBy: d.reviewBy, state: "watching", validFrom: "" },
    { sector: { display: "Ngành", version: 1 } },
  )
  const length = recalledLength([block])
  if (length <= recallCharLimit()) return undefined
  const everywhere = length > recallCharLimit("A")
  return {
    kind: "too_long",
    field: "text",
    message: everywhere
      ? `Luận điểm dài ${length} ký tự, quá giới hạn tự chèn của mọi model: model chỉ thấy tên và phải tự đọc bằng memory_read. Rút gọn luận điểm hoặc chuyển bớt sang Chi tiết.`
      : `Luận điểm dài ${length} ký tự: model nhỏ (ngữ cảnh dưới 64k) không được tự chèn, chỉ thấy tên và phải tự đọc bằng memory_read. Rút gọn hoặc chuyển bớt sang Chi tiết nếu dùng model nhỏ.`,
  }
}

/**
 * Các cảnh báo cho một bản nháp so với các mục đang hoạt động của notebook. `self` là mục đang được sửa, mục này
 * không phải là bản trùng của chính nó.
 */
export function draftWarnings(
  group: FormGroup,
  draft: AnyDraft,
  existing: readonly NotebookEntry[],
  self?: { group: NotebookGroup; id: number },
): DraftWarning[] {
  const out: DraftWarning[] = []
  if (group === "lesson") {
    const d = draft as LessonDraft
    for (const [field, text] of [["title", d.title], ["summary", d.summary]] as const) {
      const label = hardRule(text)
      if (label) out.push({ kind: "hard_rule", field, message: hardRuleMessage(label) })
    }
  }
  for (const f of draftFields(group, draft)) {
    if (f.field === "appliesTo" || f.field === "tags" || f.field === "confidence") continue
    if (isFigure(f.value)) out.push({ kind: "figure", field: f.field, message: FIGURE_MESSAGE })
  }
  if (group === "thesis") {
    const long = tooLong(draft as ThesisDraft)
    if (long) out.push(long)
  }
  const compared =
    group === "constraint" ? (draft as ConstraintDraft).text : group === "lesson" ? (draft as LessonDraft).title : undefined
  const dup = compared === undefined ? undefined : duplicate(group, compared, existing, self)
  if (dup) out.push(dup)
  return out
}
