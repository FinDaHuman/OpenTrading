import type { ConstraintLine } from "../binding/constraints"
import { labelledList } from "../binding/render"
import { escapeMemoryLine, escapeMemoryText } from "./escape"

/**
 * Mọi văn bản mà notebook provider gửi đi: phần system, trang mục lục, các khối có nhãn, các reminder.
 * Định dạng được cố định tới từng byte (cùng dữ liệu, cùng byte) để prompt caching giữ được và một khối trong một
 * session đã lưu đọc đúng như model đã thấy. Văn bản được lưu đi qua escape.ts và không bao giờ bắt đầu một dòng.
 */

export const THESIS_STATE_LABEL: Readonly<Record<string, string>> = {
  watching: "đang theo dõi",
  refuted: "đã bị bác bỏ",
  closed: "đã đóng",
}
/** Một state luận điểm như các khối và ghi chú in ra. */
export const stateLabel = (state: string) => THESIS_STATE_LABEL[state] ?? escapeMemoryLine(state)

// Việt Nam không có giờ mùa hè, nên một offset cố định cho ra cùng một ngày trên mọi máy, không
// phụ thuộc vào dữ liệu múi giờ mà một runtime mang theo.
export const VIETNAM_OFFSET_MS = 7 * 3_600_000

/**
 * dd/mm/yyyy: một thời điểm được lưu dưới dạng ngày theo lịch Việt Nam, hoặc một ngày lịch được lưu thì giữ nguyên. Một giá trị
 * không phải ngày (một file bị hỏng bên ngoài ứng dụng) được hiển thị như đã lưu, đã escape, không bao giờ đoán.
 */
export function formatDate(value: string): string {
  const ms = new Date(value).getTime()
  if (!/^\d{4}-\d{2}-\d{2}/.test(value) || Number.isNaN(ms)) return escapeMemoryLine(value)
  const day = /^\d{4}-\d{2}-\d{2}$/.test(value) ? value : new Date(ms + VIETNAM_OFFSET_MS).toISOString().slice(0, 10)
  const [y, m, d] = day.split("-")
  return `${d}/${m}/${y}`
}

export type { ConstraintLine }

/**
 * Phần system: phần hướng dẫn, rồi tới phong cách đầy đủ. Các ràng buộc không nằm ở đây: memory/binding gửi
 * chúng tới mọi agent trong khối riêng của chúng, bất kể memory đang bật chế độ nào, nên chúng chỉ đi ra đúng một lần.
 */
export function renderInstructions(guide: string, styles: readonly ConstraintLine[]): string {
  const body = labelledList("Cách trình bày người dùng muốn:", styles)
  return body.length === 0 ? guide : `${guide}\n\n${body.join("\n")}`
}

export interface IndexThesis {
  subjectId: number
  display: string
  sectorDisplay?: string
  state: string
}
export interface IndexLesson {
  id: number
  title: string
}

const INDEX_HEADER = "[Sổ ghi nhớ · mục lục · người dùng tự ghi]"

function thesisName(t: IndexThesis) {
  const notes = [
    t.sectorDisplay === undefined ? undefined : escapeMemoryLine(t.sectorDisplay),
    t.state === "watching" ? undefined : stateLabel(t.state),
  ].filter((n) => n !== undefined)
  return escapeMemoryLine(t.display) + (notes.length > 0 ? ` (${notes.join(", ")})` : "")
}

function indexText(theses: readonly IndexThesis[], lessons: readonly IndexLesson[], t: number, l: number) {
  const lines = [INDEX_HEADER]
  if (t > 0) lines.push(`Luận điểm: ${theses.slice(theses.length - t).map(thesisName).join(" · ")}`)
  if (t < theses.length) lines.push(`… còn ${theses.length - t} luận điểm`)
  if (l > 0) {
    const names = lessons.slice(lessons.length - l).map((x) => `#${x.id} ${escapeMemoryLine(x.title)}`)
    lines.push(`Bài học: ${names.join(" · ")}`)
  }
  if (l < lessons.length) lines.push(`… còn ${lessons.length - l} bài, tìm bằng memory_read`)
  lines.push("Đọc nội dung: memory_read")
  return lines.join("\n")
}

/**
 * Chỉ tên, theo id. Khi vượt `maxChars`, danh sách dài hơn mất mục cũ nhất của nó (id thấp nhất, liệt kê đầu tiên) cho tới khi
 * vừa, và phần còn lại được đếm: các mục mới nhất vẫn trong tầm nhìn và core không bao giờ phải cắt
 * trang mục lục giữa một mục.
 */
export function renderIndex(
  theses: readonly IndexThesis[],
  lessons: readonly IndexLesson[],
  maxChars: number,
): string | undefined {
  if (theses.length === 0 && lessons.length === 0) return undefined
  let t = theses.length
  let l = lessons.length
  for (;;) {
    const text = indexText(theses, lessons, t, l)
    if (text.length <= maxChars || (t === 0 && l === 0)) return text
    if (l >= t && l > 0) l--
    else t--
  }
}

export interface ThesisBlockData {
  subjectId: number
  display: string
  version: number
  text: string
  conditions: readonly string[]
  reviewBy?: string
  state: string
  validFrom: string
  detail?: string
}

// Người dùng thường bắt đầu mỗi điều kiện bằng "Sai nếu"; nhãn trường của khối đã nói điều đó.
const WRONG_IF = /^\s*sai\s+nếu\s*:?\s*/iu
const condition = (c: string) => c.normalize("NFC").replace(WRONG_IF, "") || c

export function renderThesisBlock(
  t: ThesisBlockData,
  opts: { sector?: { display: string; version: number }; replaces?: number; detail?: boolean },
): string {
  const replaces = opts.replaces === undefined ? "" : ` · thay cho bản ${opts.replaces} đã gửi trước đó trong phiên`
  const lines = [
    `[Memory · luận điểm · ${escapeMemoryLine(t.display)} · bản ${t.version} · ghi ${formatDate(t.validFrom)} · người dùng tự ghi${replaces}]`,
    `Trạng thái: ${stateLabel(t.state)}`,
    escapeMemoryText("Luận điểm: ", t.text),
  ]
  if (t.conditions.length > 0) {
    lines.push(escapeMemoryText("Sai nếu: ", t.conditions.map((c, i) => `(${i + 1}) ${condition(c)}`).join("; ")))
  }
  if (t.reviewBy) lines.push(`Hạn xem lại: ${formatDate(t.reviewBy)}`)
  if (opts.sector) {
    lines.push(
      `Liên quan: luận điểm ngành ${escapeMemoryLine(opts.sector.display)} (bản ${opts.sector.version}), đọc bằng memory_read`,
    )
  }
  if (opts.detail && t.detail) lines.push(escapeMemoryText("Chi tiết: ", t.detail))
  return lines.join("\n")
}

export interface LessonBlockData {
  id: number
  version: number
  title: string
  summary: string
  appliesToDisplay: readonly string[]
  exceptions?: string
  detail?: string
  tags: readonly string[]
  createdAt: string
}

export function renderLessonBlock(l: LessonBlockData): string {
  const names = (list: readonly string[]) => list.map(escapeMemoryLine).join(", ")
  const lines = [
    `[Memory · bài học · #${l.id} · bản ${l.version} · ghi ${formatDate(l.createdAt)} · người dùng tự ghi]`,
    escapeMemoryText("Tiêu đề: ", l.title),
    escapeMemoryText("Tóm tắt: ", l.summary),
  ]
  if (l.appliesToDisplay.length > 0) lines.push(`Áp dụng cho: ${names(l.appliesToDisplay)}`)
  if (l.exceptions) lines.push(escapeMemoryText("Ngoại lệ: ", l.exceptions))
  if (l.detail) lines.push(escapeMemoryText("Chi tiết: ", l.detail))
  if (l.tags.length > 0) lines.push(`Tag: ${names(l.tags)}`)
  return lines.join("\n")
}

/** Dòng nhãn của một khối: thứ chứng minh khối đã tới lịch sử. */
export const labelOf = (block: string) => block.split("\n", 1)[0]!

const NOTE = "[Memory · nhắc]"

/** Ghi chú một dòng về các mục đã gửi trong session này, và con trỏ tới các khối không được chèn. */
/** Cách gọi loại của một thẻ với model và người dùng. */
export const CARD_KIND_LABEL: Record<"constraint" | "style" | "lesson", string> = {
  constraint: "ràng buộc",
  style: "cách trình bày",
  lesson: "bài học",
}

export const reminders = {
  lessonDeleted: (id: number) => `${NOTE} Bài học #${id} đã bị người dùng xoá; không dùng nội dung #${id} phía trên nữa.`,
  lessonNewVersion: (id: number, version: number, old: number) =>
    `${NOTE} Bài học #${id} đã có bản ${version}; bản ${old} phía trên đã cũ. Đọc bằng memory_read nếu cần.`,
  thesisDeleted: (name: string) => {
    const n = escapeMemoryLine(name)
    return `${NOTE} Luận điểm ${n} đã bị người dùng xoá; không dùng nội dung luận điểm ${n} phía trên nữa.`
  },
  thesisNewVersion: (name: string, version: number, old: number) =>
    `${NOTE} Luận điểm ${escapeMemoryLine(name)} đã có bản ${version}; bản ${old} phía trên đã cũ. Đọc bằng memory_read nếu cần.`,
  thesisState: (name: string, version: number, state: string) =>
    `${NOTE} Luận điểm ${escapeMemoryLine(name)} (bản ${version}) đã chuyển sang trạng thái: ${stateLabel(state)}.`,
  roomless: (name: string, version: number) =>
    `${NOTE} Luận điểm ${escapeMemoryLine(name)} (bản ${version}) chưa chèn ở lượt này vì hết chỗ; đọc bằng memory_read.`,
  tooLong: (name: string, version: number) =>
    `${NOTE} Luận điểm ${escapeMemoryLine(name)} (bản ${version}) dài hơn giới hạn tự chèn; đọc bằng memory_read.`,
  indexThesisAdded: (name: string) =>
    `${NOTE} Sổ có thêm luận điểm ${escapeMemoryLine(name)}, chưa có trong mục lục; đọc bằng memory_read nếu cần.`,
  indexLessonAdded: (id: number) => `${NOTE} Sổ có thêm bài học #${id}, chưa có trong mục lục; đọc bằng memory_read nếu cần.`,
  cardPending: (id: string, kind: string) =>
    `${NOTE} Gợi ý lưu ${id} (${kind}) đang chờ người dùng xem; không đề xuất lại.`,
  cardSaved: (id: string, group: string, n: number) => `${NOTE} Người dùng đã lưu gợi ý ${id} thành ${group} #${n}.`,
  cardDismissed: (id: string) => `${NOTE} Người dùng đã bỏ qua gợi ý ${id}; không đề xuất lại trong phiên này.`,
  compacted: (code: string) =>
    `${NOTE} Hội thoại phía trên đã được nén (mã nén ${code}); bản tóm tắt chỉ giữ nhãn memory, cần nội dung thì đọc bằng memory_read.`,
  storeError: (reason: string) => `[Memory · lỗi] Kho memory không mở được: ${reason}.`,
}

/*
 * Thứ đứng thay cho một khối trong lịch sử. `name` là tên luận điểm đúng như nhãn của khối
 * đã in (đã escape), vì mặt nạ được dựng từ lịch sử, không bao giờ từ store.
 */

/** Khối của một mục mà store đã xác nhận bị xóa: thay thế nó trong lịch sử vĩnh viễn. */
export const maskedLesson = (id: number) => `[Memory · bài học #${id} đã bị người dùng xoá]`
export const maskedThesis = (name: string) => `[Memory · luận điểm ${name} đã bị người dùng xoá]`

/**
 * Một khối không thể kiểm tra với store (không có store, không đọc được, hoặc nội dung của nó khác
 * phiên bản đã lưu): chỉ bị che trong những gì được gửi, không bao giờ trong lịch sử. Nó không nói "đã xóa",
 * điều mà không gì chứng minh được.
 */
export const heldLesson = (id: number, version: number) =>
  `[Memory · bài học #${id} · bản ${version} tạm che: chưa đối chiếu được với kho]`
export const heldThesis = (name: string, version: number) =>
  `[Memory · luận điểm ${name} · bản ${version} tạm che: chưa đối chiếu được với kho]`

/**
 * Câu trả lời của memory_read khi đúng phiên bản được hỏi đã nằm trong những gì model thấy ở bước này.
 * Nó chỉ tới khối bằng nhãn của khối, không theo lượt: model không bao giờ được cho thấy số lượt.
 */
export const alreadyShown = {
  lesson: (id: number, version: number) =>
    `Bài học #${id} bản ${version} đã có phía trên trong hội thoại, ở khối có nhãn [Memory · bài học · #${id} · bản ${version} · …]; nội dung không đổi.`,
  thesis: (name: string, version: number) =>
    `Luận điểm ${name} bản ${version} đã có phía trên trong hội thoại, ở khối có nhãn [Memory · luận điểm · ${name} · bản ${version} · …]; nội dung không đổi.`,
}
