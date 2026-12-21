import type {
  Confidence,
  ConstraintKind,
  ConstraintVersion,
  LessonVersion,
  SubjectKind,
  ThesisVersion,
} from "../store/types"
import { formatDate } from "./render"

/**
 * Những gì một form notebook giữ trong lúc người dùng gõ: giá trị thuần, chỉ trong RAM, không bao giờ ghi ra đĩa.
 * Ngày được giữ đúng như người dùng đọc (DD/MM/YYYY); admin handle chuyển chúng sang dạng YYYY-MM-DD của store
 * khi lưu. Một bản nháp đọc từ store mang theo phiên bản mà form đã mở, đó chính là
 * thứ một lần sửa gửi lại, để một lần lưu không bao giờ ghi đè lên phiên bản người dùng chưa thấy.
 */

export interface ConstraintDraft {
  /** Chưa được chọn cho tới khi người dùng chọn một: không có mặc định nào biến mọi nhận xét thành quy tắc cứng. */
  kind?: ConstraintKind
  text: string
}

export interface NewSubjectDraft {
  kind: SubjectKind
  /** Mã của một mã cổ phiếu (ticker) được lưu bằng chữ in hoa. */
  alias: string
  sector?: { id: number } | { newName: string }
  otherAliases: string[]
  uppercaseOnly: boolean
}

export interface ThesisDraft {
  text: string
  detail?: string
  conditions: string[]
  reviewBy?: string
}

/** Một đối tượng mà bài học áp dụng cho: một đối tượng đã có trong notebook, hoặc một tên sẽ được tạo khi lưu. */
export type SubjectRef = { id: number; display: string } | { newName: string; kind: "ticker" | "sector" }

export interface LessonDraft {
  title: string
  summary: string
  appliesTo: SubjectRef[]
  exceptions?: string
  detail?: string
  tags: string[]
}

export interface DecisionDraft {
  action: string
  reason: string
  expectation?: string
  confidence?: Confidence
  reviewOn?: string
  changeMind?: string
  /** Phiên bản luận điểm mà form đã hiển thị, không bao giờ là phiên bản tra cứu lúc lưu. */
  basis: { version: number } | "none"
}

export type AnyDraft = ConstraintDraft | ThesisDraft | LessonDraft | DecisionDraft

export const refName = (ref: SubjectRef) => ("id" in ref ? ref.display : ref.newName)

/**
 * Loại của một tên "áp dụng cho" chưa biết, được tạo khi lưu sau khi người dùng đồng ý. Đúng ba chữ cái ASCII
 * hoặc chữ số, hoa thường tùy ý, là một mã cổ phiếu (fpt, HPG); bốn hoặc năm ký tự thì chỉ khi viết hoa (VN30), vì một
 * từ viết thường ngắn như vậy thường là tên viết tắt của một ngành hơn; mọi trường hợp khác là một ngành.
 */
export function guessKind(name: string): "ticker" | "sector" {
  const n = name.trim()
  return /^[A-Za-z0-9]{3}$/.test(n) || /^[A-Z0-9]{4,5}$/.test(n) ? "ticker" : "sector"
}

/** "2026-12-31" → "31/12/2026". */
export const fromStoreDay = (day: string | undefined) => (day ? formatDate(day) : undefined)

/**
 * Một ngày được gõ ("31/12/2026", "1/2/2027", hoặc ISO) dưới dạng YYYY-MM-DD của store; undefined khi để trống,
 * "invalid" khi đó không phải một ngày có thật trên lịch.
 */
export function toStoreDay(text: string | undefined): string | undefined | "invalid" {
  const value = text?.trim()
  if (!value) return undefined
  const vn = value.match(/^(\d{1,2})\/(\d{1,2})\/(\d{4})$/)
  const day = vn ? `${vn[3]}-${vn[2]!.padStart(2, "0")}-${vn[1]!.padStart(2, "0")}` : value
  if (!/^\d{4}-\d{2}-\d{2}$/.test(day)) return "invalid"
  const parsed = new Date(`${day}T00:00:00Z`)
  return !Number.isNaN(parsed.getTime()) && parsed.toISOString().slice(0, 10) === day ? day : "invalid"
}

export function constraintToDraft(c: ConstraintVersion): { id: number; version: number; kind: ConstraintKind; text: string } {
  return { id: c.id, version: c.version, kind: c.kind, text: c.text }
}

export function thesisToDraft(t: ThesisVersion): ThesisDraft & { version: number } {
  return {
    version: t.version,
    text: t.text,
    detail: t.detail,
    conditions: [...t.conditions],
    reviewBy: fromStoreDay(t.reviewBy),
  }
}

export function lessonToDraft(
  l: LessonVersion,
  name: (subjectId: number) => string,
): LessonDraft & { id: number; version: number } {
  return {
    id: l.id,
    version: l.version,
    title: l.title,
    summary: l.summary,
    appliesTo: l.appliesTo.map((id) => ({ id, display: name(id) })),
    exceptions: l.exceptions,
    detail: l.detail,
    tags: [...l.tags],
  }
}
