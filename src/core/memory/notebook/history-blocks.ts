import type { ModelMessage } from "ai"
import { fit, LEGACY_BUDGET_MARK } from "../../prompt/budget"
import { LEGACY_REMINDER_CAP_MARK, REMINDER_CAP_MARK, REMINDER_TAG } from "../../reminder-tag"
import { truncate } from "../../tools/wrap"
import { memoryReadTool } from "./read-tool"
import { labelOf, maskedLesson, maskedThesis, reminders, renderLessonBlock, renderThesisBlock } from "./render"

/**
 * Các khối memory và ghi chú memory một dòng trong một danh sách message, đọc từ đúng hai nơi mà
 * notebook ghi vào: phần `<memory_lien_quan>` trong phần reminder của một user message, và các kết quả
 * memory_read. Không gì khác được tính, nên một nhãn người dùng gõ, một tool khác trả về hoặc model viết ra không bao giờ
 * trở thành một khối. Văn bản được lưu không bao giờ bắt đầu một dòng (escape.ts), nên một dòng được parse thành nhãn ở
 * hai nơi đó là do provider viết.
 *
 * Mọi pattern đều được dựng từ chính render.ts, nên một thay đổi câu chữ ở đó không thể bỏ lại bộ đọc này phía sau.
 */

export type BlockKind = "thesis" | "lesson"

export interface HistoryBlock {
  kind: BlockKind
  /** Số bài học, hoặc tên luận điểm đúng như trong nhãn (đã escape). */
  ref: number | string
  version: number
  channel: "reminder" | "tool"
  label: string
  /** Các dòng của khối sau nhãn, như đã gửi. */
  lines: readonly string[]
  /** Chỉ số message, chỉ số content part, và khoảng ký tự của khối trong văn bản của part đó. */
  at: { message: number; part: number; start: number; end: number }
  /** False khi một trong các dấu cắt của core kết thúc khối sớm, hoặc khối bắt đầu ngay sau một dấu cắt. */
  complete: boolean
  /**
   * False với một khối bắt đầu ngay sau dấu cắt của giới hạn output: phần đuôi có thể bắt đầu giữa dòng, bên trong
   * văn bản được lưu trông như một nhãn. Một nhãn như vậy không chứng minh được gì, nên mục của nó không bao giờ bị coi là "đã xóa".
   */
  labelSure: boolean
}

export type HistoryLine =
  | { kind: "note"; key: string }
  | { kind: "pointer"; key: string }
  | { kind: "error"; reason: string }
  | { kind: "masked"; item: { kind: BlockKind; ref: number | string } }

/** Id của phần reminder mà agent loop đặt memory được gợi lại vào (prompt/assemble.ts). */
const MEMORY_SECTION = "memory_lien_quan"

// ── các pattern lấy từ render.ts ────────────────────────────────────────────

// Các placeholder mà render.ts cho đi qua nguyên vẹn: không entity, không xuống dòng, không phải ngày.
const NAME = "\u0001name\u0001"
const DATE = "\u0001date\u0001"
const STATE = "\u0001state\u0001"
const REASON = "\u0001reason\u0001"
const ID = 918_273_645
const VERSION = 918_273_646
const OLD = 918_273_647

const SLOTS: [string, string][] = [
  [NAME, "(?<name>.+?)"],
  [DATE, ".+?"],
  [STATE, "(?<state>.+?)"],
  [REASON, "(?<reason>.*)"],
  [String(ID), "(?<id>\\d+)"],
  [String(VERSION), "(?<version>\\d+)"],
  [String(OLD), "(?<old>\\d+)"],
]

function pattern(sample: string): RegExp {
  let source = sample.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
  for (const [slot, group] of SLOTS) {
    const [first, ...rest] = source.split(slot)
    // Một slot được in hai lần (số bài học trong "#7 … #7") phải giữ cùng một giá trị cả hai lần.
    const again = group.match(/^\(\?<(\w+)>/)?.[1]
    source = rest.reduce((acc, piece, i) => acc + (i === 0 || !again ? group : `\\k<${again}>`) + piece, first!)
  }
  return new RegExp(`^${source}$`, "u")
}

/** Được dựng ở lần dùng đầu tiên: render.ts có thể vẫn đang được nạp khi module này được đánh giá. */
let compiled: ReturnType<typeof compile> | undefined
function compile() {
  const thesis = { subjectId: 0, display: NAME, version: VERSION, text: "x", conditions: [], state: "watching", validFrom: DATE }
  const lesson = { id: ID, version: VERSION, title: "x", summary: "x", appliesToDisplay: [], tags: [], createdAt: DATE }
  const labels: { kind: BlockKind; re: RegExp }[] = [
    { kind: "thesis", re: pattern(labelOf(renderThesisBlock(thesis, {}))) },
    { kind: "thesis", re: pattern(labelOf(renderThesisBlock(thesis, { replaces: OLD }))) },
    { kind: "lesson", re: pattern(labelOf(renderLessonBlock(lesson))) },
  ]
  // Key = tên của template và các slot của nó theo thứ tự cố định, nên một key không bao giờ phụ thuộc vào câu chữ.
  const one = (kind: "note" | "pointer", name: string, sample: string, slots: string[]) => ({
    kind,
    name,
    re: pattern(sample),
    slots,
  })
  const singles = [
    one("note", "lessonDeleted", reminders.lessonDeleted(ID), ["id"]),
    one("note", "lessonNewVersion", reminders.lessonNewVersion(ID, VERSION, OLD), ["id", "version", "old"]),
    one("note", "thesisDeleted", reminders.thesisDeleted(NAME), ["name"]),
    one("note", "thesisNewVersion", reminders.thesisNewVersion(NAME, VERSION, OLD), ["name", "version", "old"]),
    one("note", "thesisState", reminders.thesisState(NAME, VERSION, STATE), ["name", "version", "state"]),
    one("note", "indexThesisAdded", reminders.indexThesisAdded(NAME), ["name"]),
    one("note", "indexLessonAdded", reminders.indexLessonAdded(ID), ["id"]),
    one("note", "compacted", reminders.compacted(NAME), ["name"]),
    // Key chỉ theo id của thẻ: mỗi thẻ và state một ghi chú, bất kể nó đã được lưu dưới dạng gì.
    one("note", "cardPending", reminders.cardPending(NAME, STATE), ["name"]),
    one("note", "cardSaved", reminders.cardSaved(NAME, STATE, ID), ["name"]),
    one("note", "cardDismissed", reminders.cardDismissed(NAME), ["name"]),
    one("pointer", "roomless", reminders.roomless(NAME, VERSION), ["name", "version"]),
    one("pointer", "tooLong", reminders.tooLong(NAME, VERSION), ["name", "version"]),
  ]
  // Các dòng dấu cắt mà core thêm vào khi cắt: lấy từ các hàm viết ra chúng.
  const truncated = truncate("a".repeat(40), 10).split("\n").find((l) => l.startsWith("["))!
  const budget = fit("a ".repeat(400), 10).text.split("\n").at(-1)!
  return {
    labels,
    singles,
    error: pattern(reminders.storeError(REASON)),
    maskedLesson: pattern(maskedLesson(ID)),
    maskedThesis: pattern(maskedThesis(NAME)),
    truncateMark: pattern(truncated.replace(/\d+/, String(ID))),
    budgetMark: budget,
    tool: memoryReadTool({ readSubject: () => "", readLesson: () => "", search: () => "" }).name,
  }
}
const patterns = () => (compiled ??= compile())

/** Một tên ngắn cho dòng nhãn của một khối, dùng cho thông báo "Dùng N memory" của người dùng: "HPG bản 3", "bài học #7 bản 2". */
export function labelTitle(text: string): string | undefined {
  const label = parseLabel(text.split("\n", 1)[0] ?? "")
  if (!label) return undefined
  if (label.kind === "lesson") return `bài học #${label.ref} bản ${label.version}`
  // Nhãn in tên ở dạng đã escape (escape.ts); người dùng đọc ở dạng thường.
  const name = (label.ref as string).replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&")
  return `${name} bản ${label.version}`
}

function parseLabel(line: string): { kind: BlockKind; ref: number | string; version: number } | undefined {
  for (const { kind, re } of patterns().labels) {
    const m = re.exec(line)
    if (!m) continue
    const g = m.groups!
    return { kind, ref: kind === "lesson" ? Number(g.id) : g.name!, version: Number(g.version) }
  }
  return undefined
}

function parseSingle(line: string): HistoryLine | undefined {
  const p = patterns()
  for (const s of p.singles) {
    const m = s.re.exec(line)
    if (m) return { kind: s.kind, key: [s.name, ...s.slots.map((k) => m.groups![k])].join(":") }
  }
  const error = p.error.exec(line)
  if (error) return { kind: "error", reason: error.groups!.reason! }
  return parseMasked(line)
}

function parseMasked(line: string): HistoryLine | undefined {
  const p = patterns()
  const lesson = p.maskedLesson.exec(line)
  if (lesson) return { kind: "masked", item: { kind: "lesson", ref: Number(lesson.groups!.id) } }
  const thesis = p.maskedThesis.exec(line)
  if (thesis) return { kind: "masked", item: { kind: "thesis", ref: thesis.groups!.name! } }
  return undefined
}

type CutMark = "truncate" | "cap" | "budget"
/** Dấu cắt của truncate() trước 16/11/2026 (tiếng Việt), vẫn còn trong các session đã lưu. */
const LEGACY_TRUNCATE_MARK = /^\[\.\.\. đã lược \d+ ký tự \.\.\.\]$/u
function cutMark(line: string): CutMark | undefined {
  const p = patterns()
  if (p.truncateMark.test(line) || LEGACY_TRUNCATE_MARK.test(line)) return "truncate"
  if (line === REMINDER_CAP_MARK || line === LEGACY_REMINDER_CAP_MARK) return "cap"
  if (line === p.budgetMark || line === LEGACY_BUDGET_MARK) return "budget"
  return undefined
}

// ── quét ─────────────────────────────────────────────────────────────────────

interface Where {
  message: number
  part: number
}

/** Tách `text[from, to)` thành các dòng cùng offset bắt đầu của chúng. */
function linesOf(text: string, from: number, to: number) {
  const out: { line: string; start: number }[] = []
  let start = from
  while (start <= to) {
    const nl = text.indexOf("\n", start)
    const end = nl < 0 || nl > to ? to : nl
    out.push({ line: text.slice(start, end), start })
    start = end + 1
  }
  return out
}

class Collector {
  readonly blocks: HistoryBlock[] = []
  readonly lines: HistoryLine[] = []
  private open?: HistoryBlock

  start(where: Where, channel: HistoryBlock["channel"], label: string, start: number, sure: boolean) {
    this.close()
    const parsed = parseLabel(label)!
    const at = { ...where, start, end: start + label.length }
    this.open = { ...parsed, channel, label, lines: [], at, complete: sure, labelSure: sure }
  }
  add(line: string, start: number) {
    if (!this.open) return
    ;(this.open.lines as string[]).push(line)
    this.open.at.end = start + line.length
  }
  cut() {
    if (this.open) this.open.complete = false
    this.close()
  }
  close() {
    if (this.open) this.blocks.push(this.open)
    this.open = undefined
  }
  get inBlock() {
    return this.open !== undefined
  }
}

/** Phần memory của một reminder part: mỗi dòng "- " là một mục, các dòng tiếp theo của một khối nằm sau nó. */
function scanReminder(text: string, where: Where, out: Collector) {
  const open = `<${MEMORY_SECTION}>\n`
  let from = text.indexOf(`\n${open}`)
  if (from < 0) return
  from += 1 + open.length
  const close = text.indexOf(`\n</${MEMORY_SECTION}>`, from)
  const to = close < 0 ? text.length : close
  for (const { line, start } of linesOf(text, from, to)) {
    if (cutMark(line)) {
      out.cut()
      continue
    }
    if (line.startsWith("- ")) {
      const item = line.slice(2)
      if (parseLabel(item)) out.start(where, "reminder", item, start + 2, true)
      else {
        out.close()
        const single = parseSingle(item)
        if (single) out.lines.push(single)
      }
      continue
    }
    // pack.ts đặt mọi ghi chú vào một mục, một "- " cho tất cả: các dòng sau dòng đầu không mang "- ".
    if (out.inBlock) out.add(line, start)
    else {
      const single = parseSingle(line)
      if (single) out.lines.push(single)
    }
  }
  out.close()
}

/**
 * Một kết quả memory_read: khối bắt đầu ở một dòng nhãn và kết thúc ở một dòng trống. Giới hạn output giữ
 * phần đầu và phần đuôi với một dấu cắt ở giữa; phần đuôi bắt đầu ở bất kỳ đâu trong văn bản, nên bất cứ thứ gì theo sau
 * dấu cắt không bao giờ được tin là trọn vẹn.
 */
function scanTool(text: string, where: Where, out: Collector) {
  let afterMark = false
  // Một dòng trống kết thúc khối đang mở, nhưng giới hạn output viết "\n\n<mark>": chỉ trọn vẹn nếu không có dấu cắt theo sau.
  let ended = false
  for (const { line, start } of linesOf(text, 0, text.length)) {
    const mark = cutMark(line)
    if (mark) {
      out.cut()
      ended = false
      if (mark === "truncate") afterMark = true
      continue
    }
    if (line === "") {
      ended = out.inBlock
      continue
    }
    if (ended) {
      out.close()
      ended = false
    }
    if (parseLabel(line)) {
      out.start(where, "tool", line, start, !afterMark)
      afterMark = false
      continue
    }
    // Dòng đầu của phần đuôi là một mảnh của thứ bị cắt: không bao giờ là một phần của khối.
    if (afterMark) {
      afterMark = false
      continue
    }
    if (out.inBlock) out.add(line, start)
    else {
      const masked = parseMasked(line)
      if (masked) out.lines.push(masked)
    }
  }
  out.close()
}

export function memoryLines(messages: readonly ModelMessage[]): { blocks: HistoryBlock[]; lines: HistoryLine[] } {
  const out = new Collector()
  const reminderOpen = `<${REMINDER_TAG}>`
  const tool = patterns().tool
  messages.forEach((m, message) => {
    if (m.role === "user" && typeof m.content !== "string") {
      // Agent loop đặt reminder đầu tiên (agent.ts userMessage); một part sau đó là thứ người dùng gõ hoặc đính kèm.
      const first = m.content[0]
      if (first?.type === "text" && first.text.startsWith(reminderOpen)) scanReminder(first.text, { message, part: 0 }, out)
    } else if (m.role === "tool") {
      m.content.forEach((p, part) => {
        if (p.type !== "tool-result" || p.toolName !== tool) return
        const output = p.output as { type?: string; value?: unknown }
        if (output?.type === "text" && typeof output.value === "string") scanTool(output.value, { message, part }, out)
      })
    }
  })
  return { blocks: out.blocks, lines: out.lines }
}
