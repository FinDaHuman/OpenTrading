/** Các dạng public của memory store v5.1. Thời gian là chuỗi ISO 8601 UTC; ngày là YYYY-MM-DD. */

/** Cách một mục đi vào store. Chỉ "manual" được ghi trước các spec thẻ (007) và import. */
export const SOURCES = ["manual", "card", "investor_import"] as const
export type Source = (typeof SOURCES)[number]

export const CONSTRAINT_KINDS = ["constraint", "style"] as const
export type ConstraintKind = (typeof CONSTRAINT_KINDS)[number]
export const SUBJECT_KINDS = ["ticker", "sector", "market"] as const
export type SubjectKind = (typeof SUBJECT_KINDS)[number]
/** Các state mà một thesis còn sống có thể được đặt; "none" chỉ có nghĩa là "không có thesis". */
export const LIVE_THESIS_STATES = ["watching", "refuted", "closed"] as const
export type ThesisState = "none" | (typeof LIVE_THESIS_STATES)[number]
export const CONFIDENCES = ["low", "medium", "high"] as const
export type Confidence = (typeof CONFIDENCES)[number]

/** Những gì các lần đọc trả về cho một mục, hoặc một version của nó, có nội dung đã bị xoá. */
export interface DeletedEntry {
  id: number
  deleted: true
  deletedAt: string
}
export interface DeletedVersion {
  version: number
  deleted: true
}

export interface ConstraintVersion {
  id: number
  kind: ConstraintKind
  version: number
  text: string
  scope: string
  source: Source
  createdAt: string
}

export interface AliasEntry {
  alias: string
  addedAt: string
  retiredAt?: string
}

export interface Subject {
  id: number
  kind: SubjectKind
  /** Alias đang dùng được thêm vào cuối cùng: mã cổ phiếu đã đổi tên hiển thị mã mới. */
  display: string
  aliases: AliasEntry[]
  sectorId?: number
  uppercaseOnly: boolean
  /** Version thesis cao nhất từng cấp; không bao giờ giảm, nên thesis viết lại tiếp tục số đếm. */
  lastVersion: number
  currentVersion?: number
  thesisState: ThesisState
  thesisStateAt?: string
}

export interface ThesisVersion {
  subjectId: number
  version: number
  text: string
  detail?: string
  conditions: string[]
  reviewBy?: string
  validFrom: string
  validTo?: string
  source: Source
}

export interface LessonVersion {
  id: number
  version: number
  title: string
  summary: string
  appliesTo: number[]
  exceptions?: string
  detail?: string
  tags: string[]
  source: Source
  createdAt: string
}

/** Version thesis mà một quyết định dựa vào, như người dùng đã thấy; "none" khi không có thesis. */
export type DecisionBasis = { version: number; deleted?: true } | "none"

export interface Decision {
  id: number
  subjectId: number
  basis: DecisionBasis
  /** Bộ đếm tập ràng buộc tại thời điểm quyết định được ghi. */
  constraintSet: number
  action: string
  reason: string
  expectation?: string
  confidence?: Confidence
  reviewOn?: string
  changeMind?: string
  source: Source
  createdAt: string
}

export interface Saved {
  id: number
  version: number
}

export interface ConstraintInput {
  kind: ConstraintKind
  text: string
  source?: Source
}

export interface SubjectInput {
  kind: SubjectKind
  alias: string
  sectorId?: number
  uppercaseOnly?: boolean
}

export interface ThesisInput {
  text: string
  detail?: string
  conditions: string[]
  reviewBy?: string
  source?: Source
}

export interface LessonInput {
  title: string
  summary: string
  appliesTo?: number[]
  exceptions?: string
  detail?: string
  tags?: string[]
  source?: Source
}

export interface DecisionInput {
  subjectId: number
  /** Tuỳ chọn: một quyết định có thể không có thesis đứng sau ("Bán VNM để cơ cấu"). */
  thesisVersion?: number
  action: string
  reason: string
  expectation?: string
  confidence?: Confidence
  reviewOn?: string
  changeMind?: string
  source?: Source
}
