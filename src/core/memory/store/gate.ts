import type { Database } from "bun:sqlite"
import { policyRule, type MemoryAction, type MemoryKind, type MemoryRole, type PolicyContext } from "../policy"
import { constraintReads } from "./constraints"
import type { StoreContext } from "./open"
import { displayOf } from "./subjects"
import { thesisReads } from "./theses"
import { lessonReads } from "./lessons"

/**
 * Đường đọc có kiểm tra policy: phần duy nhất của store được trao cho code hướng tới model.
 * Nó hỏi bảng policy cho từng loại và trả về các mục còn sống chiếu lên các trường được phép;
 * các mục đã xoá không bao giờ đi ra. Nó không có thao tác ghi và không có handle tới connection.
 */

export interface GateItem {
  kind: MemoryKind
  fields: Readonly<Record<string, unknown>>
}

export interface GateFilter {
  /** Chỉ các thesis của những subject này (các subject đang được tập trung). */
  subjectIds?: readonly number[]
  /** Chỉ những lesson này (thứ mà memory_read đã yêu cầu). */
  lessonIds?: readonly number[]
}

const KINDS: readonly MemoryKind[] = ["constraint", "style", "thesis", "lesson", "decision"]

/** Các trường cần đọc version của thesis. */
const VERSION_FIELDS = ["version", "text", "detail", "conditions", "reviewBy", "validFrom"]

function project(source: Record<string, unknown>, fields: readonly string[]) {
  const out: Record<string, unknown> = {}
  for (const f of fields) if (source[f] !== undefined) out[f] = source[f]
  return Object.freeze(out)
}

export function memoryGate(ctx: StoreContext) {
  const { db } = ctx
  const constraints = constraintReads(ctx)
  const theses = thesisReads(ctx)
  const lessons = lessonReads(ctx)

  /**
   * Mọi mục còn sống của một loại với các trường mà rule yêu cầu; policy quyết định mục nào trong số đó được đi ra.
   * Các trường tốn kém (version thesis, alias, tên hiển thị) chỉ được đọc khi được yêu cầu: việc so khớp chạy trên
   * mọi request và không cần văn bản thesis.
   */
  function entries(kind: MemoryKind, filter: GateFilter, fields: readonly string[]): Record<string, unknown>[] {
    // Quyết định một lần mỗi lần đọc từ các trường của rule, không phải theo từng mục.
    const want = (...names: string[]) => names.some((n) => fields.includes(n))
    const needVersion = want(...VERSION_FIELDS)
    const needDisplay = want("display")
    const needSector = want("sectorDisplay")
    const needAliases = want("aliases")
    const needPast = want("pastAliases")
    const needApplies = want("appliesToDisplay")
    switch (kind) {
      case "constraint":
      case "style":
        return constraints
          .constraints(kind)
          .map((c) => ({ id: c.id, version: c.version, text: c.text, scope: c.scope }))
      case "thesis":
        return thesisSubjects(db, filter).flatMap(({ id, sector_id, thesis_state, uppercase_only }) => {
          const v = needVersion ? theses.thesis(id) : undefined
          if (needVersion && !v) return []
          return [
            {
              subjectId: id,
              display: needDisplay ? displayOf(db, id) : undefined,
              sectorId: sector_id ?? undefined,
              sectorDisplay: sector_id === null || !needSector ? undefined : displayOf(db, sector_id),
              aliases: needAliases ? aliasesInUse(db, id) : undefined,
              pastAliases: needPast ? retiredAliases(db, id) : undefined,
              uppercaseOnly: uppercase_only === 1,
              version: v?.version,
              text: v?.text,
              detail: v?.detail,
              conditions: v?.conditions,
              reviewBy: v?.reviewBy,
              state: thesis_state,
              validFrom: v?.validFrom,
            },
          ]
        })
      case "lesson":
        return lessons
          .lessons()
          .filter((l) => !filter.lessonIds || filter.lessonIds.includes(l.id))
          .map((l) => ({
            ...l,
            appliesToDisplay: needApplies ? l.appliesTo.map((s) => displayOf(db, s)) : undefined,
          }))
      case "decision":
        // Chưa có rule nào cho một vai trò model đọc quyết định; vẫn liệt kê để rule "shared" trong tương lai không cần đường code mới.
        return (
          db
            .query("SELECT id, subject_id, action, reason FROM decisions WHERE deleted_at IS NULL ORDER BY id")
            .all() as { id: number; subject_id: number; action: string; reason: string }[]
        ).map((d) => ({ id: d.id, subjectId: d.subject_id, action: d.action, reason: d.reason }))
    }
  }

  return {
    read(
      role: MemoryRole,
      action: MemoryAction,
      context: PolicyContext = { shared: false },
      filter: GateFilter = {},
    ): GateItem[] {
      return ctx.read(() =>
        KINDS.flatMap((kind) => {
          const rule = policyRule(role, action, kind, context)
          if (!rule || rule.fields.length === 0) return []
          return entries(kind, filter, rule.fields).map((e) => Object.freeze({ kind, fields: project(e, rule.fields) }))
        }),
      )
    },
    allows(
      role: MemoryRole,
      action: MemoryAction,
      kind: MemoryKind,
      context: PolicyContext = { shared: false },
    ): boolean {
      return policyRule(role, action, kind, context) !== undefined
    },
  }
}

function thesisSubjects(db: Database, filter: GateFilter) {
  const rows = db
    .query(
      "SELECT id, sector_id, thesis_state, uppercase_only FROM subjects WHERE current_version IS NOT NULL ORDER BY id",
    )
    .all() as { id: number; sector_id: number | null; thesis_state: string; uppercase_only: number }[]
  return filter.subjectIds ? rows.filter((r) => filter.subjectIds!.includes(r.id)) : rows
}

/** Các alias đã ngừng dùng, cũ nhất trước: các mã cũ của một subject, cho những khối được gửi dưới các mã đó. */
const retiredAliases = (db: Database, subjectId: number) =>
  (
    db.query("SELECT alias FROM subject_aliases WHERE subject_id = ? AND retired_at IS NOT NULL ORDER BY id").all(
      subjectId,
    ) as { alias: string }[]
  ).map((a) => a.alias)

/** Các alias đang dùng, cũ nhất trước; mã đã ngừng dùng không bao giờ khớp. */
const aliasesInUse = (db: Database, subjectId: number) =>
  (
    db.query("SELECT alias FROM subject_aliases WHERE subject_id = ? AND retired_at IS NULL ORDER BY id").all(
      subjectId,
    ) as { alias: string }[]
  ).map((a) => a.alias)
