import type { Database } from "bun:sqlite"
import { escapeMemoryLine } from "../notebook/escape"
import { parseList } from "./theses"

/**
 * Một khối trong lịch sử của session vẫn còn những version nào trong store, chỉ dùng cho bước kiểm tra redaction:
 * nó quyết định một khối có bị mask không, và không gì nó đọc đi tới model hay file. Nó đọc những thứ mà
 * policy gate không bao giờ trả về (các version thesis cũ hơn, alias đã ngừng dùng), vì một khối trong lịch sử có thể
 * là bất kỳ version nào và nhãn thesis mang tên mà subject có vào lúc được gửi. Quyết định thì
 * không bao giờ được đọc.
 */

export type PresenceRef =
  | { kind: "lesson"; id: number; version: number }
  /** `name` đúng như nhãn của khối đã in ra (đã escape). */
  | { kind: "thesis"; name: string; version: number }

export type PresenceVersion =
  | {
      kind: "lesson"
      id: number
      version: number
      title: string
      summary: string
      exceptions?: string
      detail?: string
      tags: string[]
    }
  | {
      kind: "thesis"
      name: string
      subjectId: number
      version: number
      text: string
      conditions: string[]
      reviewBy?: string
      detail?: string
    }

/** Mọi alias từng dùng, kể cả đã ngừng dùng, làm khoá theo cách nhãn in ra; đọc một lần, ở lần dùng đầu tiên. */
function aliasIndex(db: Database): (name: string) => number[] {
  let names: Map<string, number[]> | undefined
  return (name) => {
    if (!names) {
      names = new Map()
      const rows = db.query("SELECT subject_id, alias FROM subject_aliases ORDER BY subject_id, id").all() as {
        subject_id: number
        alias: string
      }[]
      for (const r of rows) {
        const key = escapeMemoryLine(r.alias)
        const list = names.get(key) ?? []
        if (!list.includes(r.subject_id)) list.push(r.subject_id)
        names.set(key, list)
      }
    }
    return names.get(name) ?? []
  }
}

/**
 * Các ref mà store này đã ghi nhận việc xoá: dòng của version vẫn còn (xoá là xoá logic, id
 * và số version không bao giờ dùng lại) và mang dấu xoá. Ref mà store không có dòng nào thì không nằm ở đây:
 * store có thể đơn giản không phải là store đã ghi nó (được tạo lại rỗng, khôi phục từ bản sao lưu cũ hơn).
 */
export function readTombstones(db: Database, refs: readonly PresenceRef[]): PresenceRef[] {
  const lesson = db.query(
    `SELECT 1 FROM lessons l JOIN lesson_versions v ON v.lesson_id = l.id
     WHERE l.id = ? AND v.version = ? AND l.deleted_at IS NOT NULL`,
  )
  const thesis = db.query("SELECT 1 FROM thesis_versions WHERE subject_id = ? AND version = ? AND deleted_at IS NOT NULL")
  const subjectsNamed = aliasIndex(db)
  return refs.filter((ref) =>
    ref.kind === "lesson"
      ? lesson.get(ref.id, ref.version) !== null
      : subjectsNamed(ref.name).some((id) => thesis.get(id, ref.version) !== null),
  )
}

const optional =<K extends string>(key: K, value: string | null) =>
  (value === null ? {} : { [key]: value }) as Partial<Record<K, string>>

/** Các version còn sống khớp với `refs`, theo thứ tự của `refs`; tên thesis được nhiều subject dùng thì trả về cho từng subject. */
export function readPresence(db: Database, refs: readonly PresenceRef[]): PresenceVersion[] {
  const lesson = db.query(
    `SELECT v.title, v.summary, v.exceptions, v.detail, v.tags FROM lessons l
     JOIN lesson_versions v ON v.lesson_id = l.id
     WHERE l.id = ? AND v.version = ? AND l.deleted_at IS NULL`,
  )
  const thesis = db.query(
    `SELECT text, conditions, review_by, detail FROM thesis_versions
     WHERE subject_id = ? AND version = ? AND deleted_at IS NULL`,
  )
  const subjectsNamed = aliasIndex(db)

  const out: PresenceVersion[] = []
  for (const ref of refs) {
    if (ref.kind === "lesson") {
      const r = lesson.get(ref.id, ref.version) as {
        title: string
        summary: string
        exceptions: string | null
        detail: string | null
        tags: string | null
      } | null
      if (!r) continue
      out.push({
        kind: "lesson",
        id: ref.id,
        version: ref.version,
        title: r.title,
        summary: r.summary,
        ...optional("exceptions", r.exceptions),
        ...optional("detail", r.detail),
        tags: parseList(r.tags),
      })
      continue
    }
    for (const subjectId of subjectsNamed(ref.name)) {
      const r = thesis.get(subjectId, ref.version) as {
        text: string
        conditions: string | null
        review_by: string | null
        detail: string | null
      } | null
      if (!r) continue
      out.push({
        kind: "thesis",
        name: ref.name,
        subjectId,
        version: ref.version,
        text: r.text,
        conditions: parseList(r.conditions),
        ...optional("reviewBy", r.review_by),
        ...optional("detail", r.detail),
      })
    }
  }
  return out
}
