import path from "node:path"
import { countChars } from "../limits"
import { MemoryStoreError } from "../store/errors"
import type { MemoryReader, MemoryWriter } from "../store/open"
import { aliasKey } from "../store/subjects"
import { checkCount, optionalText, requiredText, textList } from "../store/text"
import type {
  ConstraintKind,
  ConstraintVersion,
  DecisionInput,
  LessonInput,
  LessonVersion,
  Source,
  Subject,
  ThesisInput,
  ThesisVersion,
} from "../store/types"
import type { MemoryProvider } from "../types"
import {
  constraintToDraft,
  lessonToDraft,
  thesisToDraft,
  toStoreDay,
  type AnyDraft,
  type ConstraintDraft,
  type DecisionDraft,
  type LessonDraft,
  type NewSubjectDraft,
  type ThesisDraft,
} from "./drafts"
import { renderNotebookFolder, renderNotebookMarkdown, writeNotebookExport, writeNotebookFolderExport } from "./export"
import { formatDate, THESIS_STATE_LABEL } from "./render"

/**
 * Handle của người dùng trên notebook, cho màn hình /memory và các form notebook: việc đọc của chính người dùng
 * (mọi loại, kể cả quyết định), các lần đọc điền vào một form, và mọi lần ghi, mỗi lần đều được kiểm tra với
 * phiên bản trên màn hình. Đây là một object capability: provider được trao cho agent loop không giữ tham chiếu nào
 * tới nó, và chỉ code import module này mới tra cứu được nó (một test kiểm tra rằng chỉ các dialog /memory
 * và các form làm vậy, bên ngoài thư mục này). Lỗi store trở thành những gì màn hình hiển thị ở đây, và chỉ ở đây.
 */

export type NotebookGroup = "constraint" | "style" | "thesis" | "lesson" | "decision"

export interface NotebookEntry {
  group: NotebookGroup
  /** Luận điểm: id của đối tượng. */
  id: number
  /** Không có với quyết định (chúng được thêm vào cuối, không bao giờ được sửa đổi). */
  version?: number
  /** Một dòng cho danh sách. */
  title: string
  /** Mọi thứ được lưu, cho màn hình chi tiết (văn bản thuần: một màn hình, không phải một prompt). */
  detail: string
  state?: string
  createdAt: string
  /** Thứ dùng để kiểm tra trùng lặp: toàn bộ văn bản của một ràng buộc hay phong cách, tiêu đề của một bài học. */
  text?: string
}

export type RemoveResult =
  | { ok: true; message: string }
  | { ok: false; reason: "conflict" | "busy" | "deleted" | "failed"; message: string; currentVersion?: number }

/** Một lần đọc điền vào một form: một lần đọc thất bại nói rõ lý do, nó không bao giờ trả về rỗng ("chưa có gì"). */
export type Read<T> = { ok: true; value: T } | { ok: false; message: string }

export interface SubjectLookup {
  found?: Subject
  /** Luận điểm hiện tại của `found`, nếu nó có. */
  thesis?: ThesisVersion
  /** `found` đã có một luận điểm bị xóa: số phiên bản cuối của nó, để lần viết lại ghi "bản trước đã xoá". */
  deletedUpTo?: number
  /** Không tìm thấy, nhưng mã này từng là một bí danh của đối tượng này (một mã cổ phiếu đã đổi tên). */
  retired?: { subjectId: number; display: string; retiredAt: string }
}

/** Một đối tượng được tạo trong một lần lưu, trước khi một bước sau của lần lưu đó thất bại. */
export interface CreatedSubject {
  /** Trường nào của form đã yêu cầu nó: đối tượng chính, ngành mới của nó, hoặc một mục "áp dụng cho". */
  role: "subject" | "sector" | "applies_to"
  /** Với "applies_to": chỉ số của mục trong LessonDraft.appliesTo. */
  index?: number
  id: number
  display: string
  /**
   * Với "subject": mọi bí danh nó phải có cuối cùng, mã chính đứng cuối (store gọi tên một đối tượng theo
   * bí danh mới nhất của nó). Một bước sau có thể đã thất bại trước khi thêm đủ; gửi chúng lại sẽ thêm những cái còn thiếu.
   */
  aliases?: string[]
}

/** Một đối tượng đã tồn tại; `aliases` (từ một kết quả dở dang) được thêm vào nếu còn thiếu. */
export type SubjectTarget = { id: number; aliases?: readonly string[] }

export type SaveFailure = "deleted" | "busy" | "invalid" | "limit" | "secret" | "alias_taken" | "failed"

export type SaveResult =
  | { ok: true; message: string; saved: { id: number; version?: number } }
  | { ok: false; reason: "conflict"; message: string; current: AnyDraft & { version: number; id?: number } }
  | {
      ok: false
      reason: SaveFailure
      message: string
      /** Trường mà store đã nêu tên, khi nó có nêu. */
      field?: string
      /** Một số đối tượng đã được tạo trước bước thất bại: form giờ coi chúng là các đối tượng đã tồn tại. */
      partial?: { message: string; created: CreatedSubject[] }
    }

export type ThesisStateChoice = "watching" | "refuted" | "closed"

export interface NotebookAdmin {
  readonly path: string
  /** Lý do notebook hiện không đọc hay sửa được, nếu không được. */
  problem(): string | undefined
  entries(): NotebookEntry[]
  remove(group: NotebookGroup, key: { id: number; version?: number }): RemoveResult

  lookupSubject(alias: string): Read<SubjectLookup>
  subject(id: number): Read<SubjectLookup>
  sectors(): Read<{ id: number; display: string }[]>
  constraintDraft(id: number): Read<{ id: number; version: number; kind: ConstraintKind; text: string }>
  lessonDraft(id: number): Read<LessonDraft & { id: number; version: number }>
  /** Số ký tự các mục đang hoạt động của một loại, loại ra mục đang được sửa. */
  activeConstraintChars(kind: ConstraintKind, except?: number): Read<number>

  /** `from.card`: được lưu từ một thẻ gợi ý (spec 007), lưu với nguồn "card". */
  saveConstraint(draft: ConstraintDraft, edit?: { id: number; expected: number }, from?: { card?: boolean }): SaveResult
  /** `expected`: phiên bản luận điểm mà form đã mở, null khi nó mở ở trạng thái "chưa có luận điểm". */
  saveThesis(subject: SubjectTarget | NewSubjectDraft, expected: number | null, draft: ThesisDraft): SaveResult
  saveLesson(draft: LessonDraft, edit?: { id: number; expected: number }, from?: { card?: boolean }): SaveResult
  saveDecision(subject: SubjectTarget | NewSubjectDraft, draft: DecisionDraft): SaveResult
  setThesisState(subjectId: number, expected: number, state: ThesisStateChoice): SaveResult
  /**
   * Một bản sao Markdown của notebook trong thư mục exports; quyết định chỉ khi được yêu cầu cho riêng lần này.
   * `folder`: mỗi nhóm một thư mục với mỗi mục một file và một trang mục lục (#346); `file` là đường dẫn của thư mục đó.
   */
  exportMarkdown(opts: { decisions: boolean; folder?: boolean }): Promise<{ ok: true; file: string } | { ok: false; message: string }>
}

/** Những gì lifecycle.ts trao lại: phía người dùng của store, trong lúc nó đang mở. */
export interface AdminSide {
  readonly path: string
  reader(): MemoryReader | undefined
  writer(): MemoryWriter | undefined
  problem(): MemoryStoreError | undefined
  closed(): boolean
}

const admins = new WeakMap<object, NotebookAdmin>()

/** Được lifecycle.ts gọi khi nó mở một notebook; mỗi provider một lần. */
export function grantNotebookAdmin(provider: MemoryProvider, admin: NotebookAdmin): void {
  if (admins.has(provider)) throw new Error("This notebook already has an admin handle")
  admins.set(provider, admin)
}

/** Handle cho một notebook provider; undefined với mọi memory khác (tắt). */
export function notebookAdmin(memory: MemoryProvider): NotebookAdmin | undefined {
  return admins.get(memory)
}

const SOURCE: Record<Source, string> = {
  manual: "tự ghi",
  card: "từ thẻ gợi ý",
  investor_import: "nhập từ INVESTOR.md",
}
const saved = (version: number | undefined, at: string, source: Source) =>
  `${version === undefined ? "" : `Bản ${version} · `}lưu ${formatDate(at)} · nguồn: ${SOURCE[source]}`
const firstLine = (text: string) => text.split(/\r?\n/, 1)[0]!
const lines = (...parts: (string | false | undefined)[]) => parts.filter((p): p is string => !!p).join("\n")

function readEntries(r: MemoryReader): NotebookEntry[] {
  const out: NotebookEntry[] = []
  for (const kind of ["constraint", "style"] as const) {
    for (const c of r.constraints(kind)) {
      out.push({
        group: kind,
        id: c.id,
        version: c.version,
        title: firstLine(c.text),
        text: c.text,
        detail: lines(c.text, "", saved(c.version, c.createdAt, c.source)),
        createdAt: c.createdAt,
      })
    }
  }
  const subjects = r.subjects()
  const name = (id: number) => subjects.find((s) => s.id === id)?.display ?? `#${id}`
  for (const s of subjects) {
    const t = s.currentVersion === undefined ? undefined : r.thesis(s.id)
    if (!t) continue
    const state = THESIS_STATE_LABEL[s.thesisState] ?? s.thesisState
    out.push({
      group: "thesis",
      id: s.id,
      version: t.version,
      title: s.display,
      state,
      detail: lines(
        `Trạng thái: ${state}`,
        `Luận điểm: ${t.text}`,
        t.conditions.length > 0 && `Sai nếu:\n${t.conditions.map((c, i) => `  (${i + 1}) ${c}`).join("\n")}`,
        t.reviewBy && `Hạn xem lại: ${formatDate(t.reviewBy)}`,
        t.detail && `Chi tiết: ${t.detail}`,
        s.sectorId !== undefined && `Ngành: ${name(s.sectorId)}`,
        `Bí danh: ${s.aliases.filter((a) => !a.retiredAt).map((a) => a.alias).join(", ")}`,
        "",
        saved(t.version, t.validFrom, t.source),
      ),
      createdAt: t.validFrom,
    })
  }
  for (const l of r.lessons()) {
    out.push({
      group: "lesson",
      id: l.id,
      version: l.version,
      title: l.title,
      text: l.title,
      detail: lines(
        `Tiêu đề: ${l.title}`,
        `Tóm tắt: ${l.summary}`,
        l.appliesTo.length > 0 && `Áp dụng cho: ${l.appliesTo.map(name).join(", ")}`,
        l.exceptions && `Ngoại lệ: ${l.exceptions}`,
        l.detail && `Chi tiết: ${l.detail}`,
        l.tags.length > 0 && `Tag: ${l.tags.join(", ")}`,
        "",
        saved(l.version, l.createdAt, l.source),
      ),
      createdAt: l.createdAt,
    })
  }
  for (const d of r.decisions()) {
    if ("deleted" in d) continue
    out.push({
      group: "decision",
      id: d.id,
      title: `D${d.id} ${firstLine(d.action)}`,
      detail: lines(
        `Mã: ${name(d.subjectId)}`,
        `Hành động: ${d.action}`,
        `Lý do: ${d.reason}`,
        d.expectation && `Kỳ vọng: ${d.expectation}`,
        d.confidence && `Độ tin: ${d.confidence}`,
        d.reviewOn && `Xem lại ngày: ${formatDate(d.reviewOn)}`,
        d.changeMind && `Đổi ý khi: ${d.changeMind}`,
        d.basis !== "none" && `Dựa trên luận điểm bản ${d.basis.version}${d.basis.deleted ? " (đã xoá)" : ""}`,
        "",
        saved(undefined, d.createdAt, d.source),
        "Quyết định chỉ nằm trên máy này; không bao giờ được gửi cho model.",
      ),
      createdAt: d.createdAt,
    })
  }
  return out
}

/**
 * Thông điệp của một lần xóa một mục có thể nằm trong lịch sử của một session. Các khối của nó bị che trong
 * cuộc hội thoại đang mở và trên mọi lần đọc một session; không hứa hẹn gì về đĩa hay bản sao của provider.
 */
const deletedFromHistory = (what: string) =>
  `Đã xoá ${what} khỏi ứng dụng. Từ lượt sau, model không còn nhận nội dung này, kể cả trong lịch sử hội thoại và khi mở lại phiên cũ. Câu trả lời trước đó của model có thể đã nhắc lại nội dung này. Bản đã gửi provider không thu hồi được.`
/** Ràng buộc và phong cách chỉ nằm trong phần system, không bao giờ trong lịch sử. */
const deletedFromSystem = (what: string, kind: string) =>
  `Đã xoá ${what} khỏi ứng dụng. Từ lượt sau, model không còn nhận ${kind} này. Bản đã gửi provider không thu hồi được.`

export function createNotebookAdmin(side: AdminSide): NotebookAdmin {
  let readProblem: string | undefined
  const unavailable = () =>
    side.closed()
      ? "Sổ ghi nhớ đã tắt."
      : side.problem()
        ? `Sổ ghi nhớ chưa mở được: ${side.problem()!.message}`
        : undefined

  const reading = <T>(fn: (r: MemoryReader) => T): Read<T> => {
    const reader = side.closed() ? undefined : side.reader()
    if (!reader) return { ok: false, message: unavailable() ?? "Sổ ghi nhớ chưa mở được." }
    try {
      return { ok: true, value: fn(reader) }
    } catch (error) {
      if (!(error instanceof MemoryStoreError)) throw error
      return { ok: false, message: error.message }
    }
  }
  // Việc ghi chỉ chạy khi nhấn phím xác nhận, không bao giờ trong lúc một màn hình đang được vẽ hay một request đang được dựng.
  const writing = (fn: (w: MemoryWriter, r: MemoryReader) => SaveResult): SaveResult => {
    const writer = side.closed() ? undefined : side.writer()
    const reader = side.closed() ? undefined : side.reader()
    if (!writer || !reader) {
      const message = side.closed()
        ? "Sổ ghi nhớ đã tắt; chưa lưu."
        : (unavailable() ?? "Sổ ghi nhớ chưa mở được.") + " Chưa lưu."
      return { ok: false, reason: "failed", message }
    }
    return fn(writer, reader)
  }

  return Object.freeze({
    path: side.path,
    problem: () => unavailable() ?? readProblem,
    entries(): NotebookEntry[] {
      const reader = side.closed() ? undefined : side.reader()
      if (!reader) return []
      try {
        const out = readEntries(reader)
        readProblem = undefined
        return out
      } catch (error) {
        if (!(error instanceof MemoryStoreError)) throw error
        readProblem = error.message
        return []
      }
    },
    remove(group: NotebookGroup, key: { id: number; version?: number }): RemoveResult {
      const writer = side.closed() ? undefined : side.writer()
      const reader = side.reader()
      if (!writer || !reader) {
        return { ok: false, reason: "failed", message: unavailable() ?? "Sổ ghi nhớ chưa mở được." }
      }
      try {
        // Quyết định không có phiên bản: chúng được thêm vào cuối, không bao giờ được sửa đổi.
        const version = key.version ?? 0
        let message: string
        switch (group) {
          case "constraint":
            writer.deleteConstraint(key.id, version)
            message = deletedFromSystem(`ràng buộc #${key.id}`, "ràng buộc")
            break
          case "style":
            writer.deleteConstraint(key.id, version)
            message = deletedFromSystem(`cách trình bày #${key.id}`, "cách trình bày")
            break
          case "thesis": {
            const display = reader.subject(key.id)?.display ?? `#${key.id}`
            writer.deleteThesis(key.id, version)
            message = deletedFromHistory(`luận điểm ${display}`)
            break
          }
          case "lesson":
            writer.deleteLesson(key.id, version)
            message = deletedFromHistory(`bài học #${key.id}`)
            break
          case "decision":
            writer.deleteDecision(key.id)
            message = `Đã xoá quyết định D${key.id} khỏi ứng dụng. Quyết định chưa bao giờ được gửi cho model.`
            break
        }
        return { ok: true, message }
      } catch (error) {
        // Nơi duy nhất mà lỗi store trở thành những gì màn hình hiển thị.
        if (!(error instanceof MemoryStoreError)) throw error
        const current = (error.current as { version?: number } | undefined)?.version
        if (error.kind === "conflict" && current !== undefined) {
          return {
            ok: false,
            reason: "conflict",
            currentVersion: current,
            message: `Mục này vừa được sửa ở nơi khác (đang là bản ${current}). Mở lại để xem bản mới.`,
          }
        }
        // Một luận điểm bị xóa ở nơi khác hiện ra như một xung đột không có bản hiện tại nào.
        if (error.kind === "conflict" || error.kind === "deleted" || error.kind === "not_found") {
          return { ok: false, reason: "deleted", message: "Mục này đã bị xoá ở nơi khác. Mở lại để xem danh sách mới." }
        }
        if (error.kind === "busy") {
          return { ok: false, reason: "busy", message: "Kho memory đang bận (cửa sổ OpenTrading khác đang ghi). Thử lại." }
        }
        return { ok: false, reason: "failed", message: error.message }
      }
    },

    lookupSubject(alias: string): Read<SubjectLookup> {
      return reading((r) => {
        const key = aliasKey(alias)
        if (!key) return {}
        const found = r.subjectByAlias(alias)
        if (found) return describe(r, found)
        for (const s of r.subjects()) {
          const old = s.aliases.find((a) => a.retiredAt && aliasKey(a.alias) === key)
          if (old) return { retired: { subjectId: s.id, display: s.display, retiredAt: old.retiredAt! } }
        }
        return {}
      })
    },

    subject(id: number): Read<SubjectLookup> {
      return reading((r) => {
        const found = r.subject(id)
        if (!found) throw new MemoryStoreError("not_found", `Không có chủ đề #${id}.`)
        return describe(r, found)
      })
    },

    sectors() {
      return reading((r) =>
        r
          .subjects()
          .filter((s) => s.kind === "sector")
          .map((s) => ({ id: s.id, display: s.display })),
      )
    },

    constraintDraft(id: number) {
      return reading((r) => {
        const c = r.constraint(id)
        if (!c) throw new MemoryStoreError("not_found", `Không có mục #${id}.`)
        if ("deleted" in c) throw new MemoryStoreError("deleted", `Mục #${id} đã bị xoá.`)
        return constraintToDraft(c)
      })
    },

    lessonDraft(id: number) {
      return reading((r) => {
        const l = r.lesson(id)
        if (!l) throw new MemoryStoreError("not_found", `Không có bài học #${id}.`)
        if ("deleted" in l) throw new MemoryStoreError("deleted", `Bài học #${id} đã bị xoá.`)
        return lessonToDraft(l, nameOf(r))
      })
    },

    activeConstraintChars(kind: ConstraintKind, except?: number) {
      return reading((r) =>
        r
          .constraints(kind)
          .filter((c) => c.id !== except)
          .reduce((sum, c) => sum + countChars(c.text), 0),
      )
    },

    saveConstraint(draft: ConstraintDraft, edit?: { id: number; expected: number }, from?: { card?: boolean }): SaveResult {
      const kind = draft.kind
      if (!kind) {
        return { ok: false, reason: "invalid", field: "ngăn", message: "Chọn ngăn: Ràng buộc hoặc Cách trình bày." }
      }
      return writing((w) => {
        try {
          const saved = edit
            ? w.reviseConstraint(edit.id, edit.expected, { text: draft.text })
            : w.addConstraint({ kind, text: draft.text, ...(from?.card ? { source: "card" as const } : {}) })
          const what = kind === "constraint" ? "ràng buộc" : "cách trình bày"
          return {
            ok: true,
            message: `Đã lưu ${what} #${saved.id} (bản ${saved.version}). Có hiệu lực từ lượt hỏi kế tiếp.`,
            saved,
          }
        } catch (error) {
          return failure(error, { current: (c) => constraintToDraft(c as ConstraintVersion) })
        }
      })
    },

    saveThesis(subject: SubjectTarget | NewSubjectDraft, expected: number | null, draft: ThesisDraft): SaveResult {
      return writing((w, r) => {
        const created: CreatedSubject[] = []
        try {
          const input = thesisInput(draft)
          if (!("id" in subject)) checkNewSubject(r, subject)
          const id = "id" in subject ? ensureAliases(w, subject) : createSubject(w, subject, created)
          const saved = w.saveThesis(id, expected, input)
          return {
            ok: true,
            message: `Đã lưu luận điểm ${r.subject(id)?.display ?? `#${id}`} bản ${saved.version}.`,
            saved,
          }
        } catch (error) {
          return failure(error, {
            current: (t) => thesisToDraft(t as ThesisVersion),
            created,
            reader: r,
            unsaved: "luận điểm chưa lưu",
          })
        }
      })
    },

    saveLesson(draft: LessonDraft, edit?: { id: number; expected: number }, from?: { card?: boolean }): SaveResult {
      return writing((w, r) => {
        const created: CreatedSubject[] = []
        try {
          const input = lessonInput(draft)
          checkAppliesTo(r, draft)
          // Cùng một tên mới hai lần là một đối tượng, được tạo một lần.
          const made = new Map<string, number>()
          const appliesTo = draft.appliesTo.map((ref, index) => {
            if ("id" in ref) return ref.id
            const alias = refAlias(ref)
            const again = made.get(aliasKey(alias))
            if (again !== undefined) return again
            const { id } = w.createSubject({ kind: ref.kind, alias })
            made.set(aliasKey(alias), id)
            created.push({ role: "applies_to", index, id, display: alias })
            return id
          })
          const saved = edit
            ? w.reviseLesson(edit.id, edit.expected, { ...input, appliesTo })
            : w.addLesson({ ...input, appliesTo, ...(from?.card ? { source: "card" as const } : {}) })
          return { ok: true, message: `Đã lưu bài học #${saved.id} (bản ${saved.version}).`, saved }
        } catch (error) {
          return failure(error, {
            current: (l) => lessonToDraft(l as LessonVersion, nameOf(r)),
            created,
            reader: r,
            unsaved: "bài học chưa lưu",
          })
        }
      })
    },

    saveDecision(subject: SubjectTarget | NewSubjectDraft, draft: DecisionDraft): SaveResult {
      return writing((w, r) => {
        const created: CreatedSubject[] = []
        const basis = draft.basis === "none" ? undefined : draft.basis.version
        let id = "id" in subject ? subject.id : undefined
        try {
          const input = decisionInput(draft)
          if ("id" in subject) ensureAliases(w, subject)
          else {
            checkNewSubject(r, subject)
            id = createSubject(w, subject, created)
          }
          const saved = w.addDecision({ ...input, subjectId: id!, thesisVersion: basis })
          const display = r.subject(id!)?.display ?? `#${id}`
          const rest = basis === undefined ? "không có luận điểm" : `luận điểm ${display} bản ${basis}`
          return { ok: true, message: `Đã ghi quyết định D${saved.id} (căn cứ: ${rest}).`, saved }
        } catch (error) {
          // Phiên bản luận điểm mà form đã hiển thị đã mất: nói rõ phiên bản nào, và đưa ra lựa chọn chưa có luận điểm.
          if (
            error instanceof MemoryStoreError &&
            basis !== undefined &&
            id !== undefined &&
            created.length === 0 &&
            (error.kind === "deleted" || error.kind === "not_found")
          ) {
            const display = r.subject(id)?.display ?? `#${id}`
            return {
              ok: false,
              reason: "deleted",
              message: `Luận điểm ${display} bản ${basis} vừa bị xoá. Ghi quyết định không gắn luận điểm, hoặc huỷ.`,
            }
          }
          return failure(error, { created, reader: r, unsaved: "quyết định chưa ghi" })
        }
      })
    },

    async exportMarkdown(opts: { decisions: boolean; folder?: boolean }) {
      const reader = side.closed() ? undefined : side.reader()
      if (!reader) return { ok: false as const, message: unavailable() ?? "Sổ ghi nhớ chưa mở được." }
      let entries: NotebookEntry[]
      try {
        entries = readEntries(reader)
      } catch (error) {
        if (!(error instanceof MemoryStoreError)) throw error
        return { ok: false as const, message: error.message }
      }
      const at = new Date()
      // Cạnh store: trong ứng dụng đó là thư mục dữ liệu (cùng exports/ như /export), không bao giờ là một
      // workspace; trong test, là thư mục tạm.
      const dir = path.join(path.dirname(side.path), "exports")
      try {
        const file = opts.folder
          ? await writeNotebookFolderExport(dir, renderNotebookFolder(entries, { decisions: opts.decisions, at }), at)
          : await writeNotebookExport(dir, renderNotebookMarkdown(entries, { decisions: opts.decisions, at }), at)
        return { ok: true as const, file }
      } catch (error) {
        const why = error instanceof Error ? error.message : String(error)
        return { ok: false as const, message: `Không xuất được sổ ghi nhớ: ${why}` }
      }
    },

    setThesisState(subjectId: number, expected: number, state: ThesisStateChoice): SaveResult {
      return writing((w, r) => {
        try {
          w.setThesisState(subjectId, expected, state)
          const display = r.subject(subjectId)?.display ?? `#${subjectId}`
          return {
            ok: true,
            message: `Đã đổi trạng thái luận điểm ${display} thành «${THESIS_STATE_LABEL[state]}».`,
            saved: { id: subjectId, version: expected },
          }
        } catch (error) {
          return failure(error, { current: (t) => thesisToDraft(t as ThesisVersion) })
        }
      })
    },
  })
}

const BUSY = "Kho memory đang bận (cửa sổ OpenTrading khác đang ghi). Thử lại."
const GONE = "Mục này đã bị xoá ở nơi khác."

const nameOf = (r: MemoryReader) => {
  const subjects = r.subjects()
  return (id: number) => subjects.find((s) => s.id === id)?.display ?? `#${id}`
}

function describe(r: MemoryReader, found: Subject): SubjectLookup {
  const thesis = r.thesis(found.id)
  if (thesis) return { found, thesis }
  return found.lastVersion > 0 ? { found, deletedUpTo: found.lastVersion } : { found }
}

// Mã của một mã cổ phiếu được lưu theo cách store đặt key cho bí danh: NFC, đã trim, viết hoa ("hpg" là HPG).
const refAlias = (ref: { newName: string; kind: "ticker" | "sector" }) =>
  ref.kind === "ticker" ? aliasKey(ref.newName) : ref.newName.trim()

function day(label: string, text: string | undefined) {
  const value = toStoreDay(text)
  if (value === "invalid") throw new MemoryStoreError("invalid", `«${label}» phải là ngày dạng DD/MM/YYYY.`)
  return value
}

/*
 * Các bước kiểm tra nội dung bên dưới là các hàm của chính store, chạy trước khi tạo bất kỳ đối tượng nào: một lần lưu
 * tạo một đối tượng rồi tới nội dung của nó là nhiều transaction, nên nội dung không được thất bại do đầu vào
 * một khi đối tượng đã tồn tại. Những gì vẫn có thể thất bại sau đó (store bận, một bí danh bị lấy trong lúc đó) được
 * báo là `partial`.
 */

function thesisInput(d: ThesisDraft): ThesisInput {
  return {
    text: requiredText("văn bản luận điểm", d.text, "thesisText"),
    detail: optionalText("chi tiết luận điểm", d.detail, "thesisDetail"),
    conditions: textList("điều kiện", d.conditions, "thesisConditions", "thesisCondition"),
    reviewBy: day("hạn xem lại", d.reviewBy),
  }
}

function lessonInput(d: LessonDraft): Omit<LessonInput, "appliesTo"> {
  checkCount("áp dụng cho", d.appliesTo.length, "lessonAppliesTo")
  return {
    title: requiredText("tiêu đề bài học", d.title, "lessonTitle"),
    summary: requiredText("tóm tắt bài học", d.summary, "lessonSummary"),
    exceptions: optionalText("ngoại lệ", d.exceptions, "lessonExceptions"),
    detail: optionalText("chi tiết bài học", d.detail, "lessonDetail"),
    tags: textList("tag", d.tags, "lessonTags", "lessonTag"),
  }
}

function decisionInput(d: DecisionDraft): Omit<DecisionInput, "subjectId" | "thesisVersion"> {
  return {
    action: requiredText("việc", d.action, "decisionAction"),
    reason: requiredText("lý do", d.reason, "decisionReason"),
    expectation: optionalText("kỳ vọng", d.expectation, "decisionExpectation"),
    confidence: d.confidence,
    reviewOn: day("ngày xem lại", d.reviewOn),
    changeMind: optionalText("điều gì làm đổi ý", d.changeMind, "decisionChangeMind"),
  }
}

/** Bị từ chối trước khi tạo bất cứ thứ gì; bí danh chỉ được trích dẫn sau khi nó qua các bước kiểm tra văn bản của store. */
function checkFreeAlias(r: MemoryReader, alias: string) {
  const text = requiredText("bí danh", alias, "alias")
  const owner = r.subjectByAlias(text)
  if (owner) throw new MemoryStoreError("alias_taken", `Bí danh «${text}» đang thuộc chủ đề ${owner.display}.`)
}

const mainAlias = (s: NewSubjectDraft) => (s.kind === "ticker" ? aliasKey(s.alias) : s.alias.trim())

/** Những gì store sẽ từ chối trong các đối tượng của một bài học, bị từ chối trước khi tạo một đối tượng mới. */
function checkAppliesTo(r: MemoryReader, d: LessonDraft) {
  for (const ref of d.appliesTo) {
    if ("newName" in ref) {
      checkFreeAlias(r, refAlias(ref))
      continue
    }
    const subject = r.subject(ref.id)
    if (!subject) throw new MemoryStoreError("not_found", `Không có chủ đề #${ref.id}.`)
    if (subject.kind === "market") {
      throw new MemoryStoreError("invalid", "Bài học chỉ áp dụng cho chủ đề loại mã hoặc ngành.")
    }
  }
}

/** Thêm các bí danh mà một lần lưu dở dang đã bỏ sót; một bí danh đã có trên đối tượng này là no-op trong store. */
function ensureAliases(w: MemoryWriter, target: SubjectTarget): number {
  for (const alias of target.aliases ?? []) w.addAlias(target.id, alias)
  return target.id
}

function checkNewSubject(r: MemoryReader, s: NewSubjectDraft) {
  checkFreeAlias(r, mainAlias(s))
  for (const a of s.otherAliases) checkFreeAlias(r, a)
  if (s.sector && "newName" in s.sector) checkFreeAlias(r, s.sector.newName)
}

/**
 * Đối tượng (và ngành mới của nó) cho một lần lưu; mỗi bước là một transaction của store và được ghi vào
 * `created` ngay khi nó commit. Bí danh chính được thêm cuối cùng: store hiển thị một đối tượng theo bí danh
 * được thêm cuối cùng, nên "FPT" (không phải "FPT Corp") là tên của nó.
 */
function createSubject(w: MemoryWriter, s: NewSubjectDraft, created: CreatedSubject[]): number {
  let sectorId = s.sector && "id" in s.sector ? s.sector.id : undefined
  if (s.sector && "newName" in s.sector) {
    const alias = s.sector.newName.trim()
    sectorId = w.createSubject({ kind: "sector", alias }).id
    created.push({ role: "sector", id: sectorId, display: alias })
  }
  const main = mainAlias(s)
  const others = s.otherAliases.map((a) => a.trim()).filter((a) => a && aliasKey(a) !== aliasKey(main))
  const aliases = [...others, main]
  const { id } = w.createSubject({
    kind: s.kind,
    alias: aliases[0]!,
    sectorId: s.kind === "ticker" ? sectorId : undefined,
    uppercaseOnly: s.uppercaseOnly,
  })
  created.push({ role: "subject", id, display: main, aliases })
  ensureAliases(w, { id, aliases: aliases.slice(1) })
  return id
}

interface FailureContext {
  /** Bản ghi hiện tại của store khi có xung đột, dưới dạng một bản nháp. */
  current?: (record: unknown) => AnyDraft & { version: number; id?: number }
  created?: CreatedSubject[]
  reader?: MemoryReader
  /** "luận điểm chưa lưu": thứ mà thông điệp dở dang nói là còn thiếu. */
  unsaved?: string
}

/**
 * Nơi duy nhất mà một lỗi store trở thành kết quả của một form. Các thông điệp là của store (vốn nêu tên trường và
 * không bao giờ trích dẫn văn bản chưa kiểm tra) hoặc các thông điệp cố định ở đây; không thêm gì người dùng đã gõ.
 */
function failure(error: unknown, ctx: FailureContext): SaveResult {
  if (!(error instanceof MemoryStoreError)) throw error
  let result: SaveResult
  switch (error.kind) {
    case "conflict": {
      // Một luận điểm bị xóa ở nơi khác hiện ra như một xung đột không có bản hiện tại nào.
      const current = error.current === undefined ? undefined : ctx.current?.(error.current)
      result = current
        ? {
            ok: false,
            reason: "conflict",
            message: `Mục này vừa được sửa ở nơi khác (đang là bản ${current.version}).`,
            current,
          }
        : { ok: false, reason: "deleted", message: GONE }
      break
    }
    case "deleted":
    case "not_found":
      result = { ok: false, reason: "deleted", message: GONE }
      break
    case "busy":
      result = { ok: false, reason: "busy", message: BUSY }
      break
    case "alias_taken":
      result = { ok: false, reason: "alias_taken", field: "bí danh", message: error.message }
      break
    case "invalid":
    case "limit":
    case "secret":
      result = { ok: false, reason: error.kind, field: /«([^»]+)»/.exec(error.message)?.[1], message: error.message }
      break
    default:
      result = { ok: false, reason: "failed", message: error.message }
  }
  const created = ctx.created ?? []
  if (created.length === 0) return result
  // Các đối tượng được giữ lại (chúng không chứa gì riêng tư ngoài một bí danh); form chuyển sang chúng theo id.
  const shown = created.map((c) => ({ ...c, display: ctx.reader?.subject(c.id)?.display || c.display }))
  return {
    ok: false,
    reason: result.reason === "conflict" ? "failed" : result.reason,
    message: result.message,
    partial: {
      message: `Đã tạo chủ đề ${shown.map((c) => c.display).join(", ")}; ${ctx.unsaved}: ${result.message}`,
      created: shown,
    },
  }
}
