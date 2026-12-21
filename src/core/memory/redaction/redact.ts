import type { ModelMessage } from "ai"
import { memoryLines, type HistoryBlock } from "../notebook/history-blocks"
import { heldLesson, heldThesis, maskedLesson, maskedThesis } from "../notebook/render"
import type { RedactionCheck, StoreCheck } from "./check"

/**
 * Mask các khối memory trong một danh sách message. Có hai loại mask:
 * - vĩnh viễn ("đã bị người dùng xoá"): store đã chứng minh item không còn. Nó thay khối trong lịch sử
 *   mà session đang mở giữ, và các item đi vào một dòng redact của file session;
 * - tạm giữ ("tạm che"): store bị thiếu hoặc không đọc được, hoặc nội dung khối khác với version
 *   đã lưu. Chỉ những gì gửi đi bị mask; lịch sử và file giữ nguyên khối, nên nó trở lại như
 *   cũ khi store có thể xác nhận nó.
 * Chỉ các ký tự của chính khối thay đổi: mọi thứ khác trong message được chuyển tiếp nguyên từng byte.
 */

export type RedactItem =
  | { kind: "lesson"; id: number; versions: number[] }
  | { kind: "thesis"; name: string; versions: number[] }

export interface Redaction {
  /** Lịch sử đã áp dụng các mask vĩnh viễn: thứ mà session đang mở giữ. */
  kept: ModelMessage[]
  /** Những gì được gửi: `kept` cộng các mask tạm giữ (không có store hoặc không đọc được: mọi khối; đã kiểm tra: các khối "mismatch"). */
  sent: ModelMessage[]
  /** Các item mà store xác nhận đã xoá hoặc không có: một dòng redact trong file session. */
  record: RedactItem[]
  /** Chỉ có khi có khối nào đó bị tạm giữ. */
  temporary?: { state: "missing" | "failed" | "mismatch"; reason?: string; blocks: number }
}

const masked = (b: HistoryBlock) => (b.kind === "lesson" ? maskedLesson(b.ref as number) : maskedThesis(b.ref as string))
const held = (b: HistoryBlock) =>
  b.kind === "lesson" ? heldLesson(b.ref as number, b.version) : heldThesis(b.ref as string, b.version)

export type BlockEdit = { block: HistoryBlock; text: string }
type Edit = BlockEdit

/** Văn bản chứa một khối: một text part của lời nhắc, hoặc text output của kết quả memory_read. */
function textOf(part: unknown): string {
  const p = part as { type: string; text?: string; output?: { value: string } }
  return p.type === "text" ? p.text! : p.output!.value
}
function withText(part: unknown, text: string): unknown {
  const p = part as { type: string; output?: object }
  return p.type === "text" ? { ...p, text } : { ...p, output: { ...p.output, value: text } }
}

/** Áp dụng các chỉnh sửa; message và part không bị đụng tới vẫn là các object như trước. */
export function replaceBlocks(messages: readonly ModelMessage[], edits: readonly Edit[]): ModelMessage[] {
  if (edits.length === 0) return [...messages]
  const byPart = new Map<string, Edit[]>()
  for (const e of edits) {
    const key = `${e.block.at.message}:${e.block.at.part}`
    byPart.set(key, [...(byPart.get(key) ?? []), e])
  }
  return messages.map((m, message) => {
    if (typeof m.content === "string") return m
    let content: unknown[] | undefined
    m.content.forEach((part, index) => {
      const list = byPart.get(`${message}:${index}`)
      if (!list) return
      // Đi từ cuối, để các khoảng phía trước giữ nguyên offset.
      let text = textOf(part)
      for (const e of [...list].sort((a, b) => b.block.at.start - a.block.at.start)) {
        text = text.slice(0, e.block.at.start) + e.text + text.slice(e.block.at.end)
      }
      content ??= [...m.content]
      content[index] = withText(part, text)
    })
    return content ? ({ ...m, content } as ModelMessage) : m
  })
}

/** Mỗi item một mục, các version được sắp xếp, theo thứ tự xuất hiện đầu tiên. */
export function mergeItems(...lists: readonly RedactItem[][]): RedactItem[] {
  const items = new Map<string, RedactItem>()
  for (const i of lists.flat()) {
    const key = i.kind === "lesson" ? `lesson:${i.id}` : `thesis:${i.name}`
    const item = items.get(key) ?? { ...i, versions: [] }
    for (const v of i.versions) if (!item.versions.includes(v)) item.versions.push(v)
    items.set(key, item)
  }
  for (const item of items.values()) item.versions.sort((a, b) => a - b)
  return [...items.values()]
}

const group = (blocks: readonly HistoryBlock[]) =>
  mergeItems(
    blocks.map((b): RedactItem =>
      b.kind === "lesson"
        ? { kind: "lesson", id: b.ref as number, versions: [b.version] }
        : { kind: "thesis", name: b.ref as string, versions: [b.version] },
    ),
  )

export async function redactHistory(
  messages: readonly ModelMessage[],
  check: RedactionCheck | undefined,
): Promise<Redaction> {
  const unchanged = (): Redaction => ({ kept: [...messages], sent: [...messages], record: [] })
  if (!check) return unchanged()
  const { blocks } = memoryLines(messages)
  // Không có khối: store không bao giờ được mở và không nói gì (người dùng chưa từng dùng notebook).
  if (blocks.length === 0) return unchanged()
  return applyCheck(messages, blocks, await check.check(blocks))
}

/**
 * Các mask mà câu trả lời của một lần kiểm tra yêu cầu. `blocks` phải chính là các object mà lần kiểm tra được hỏi tới
 * (memoryLines của các message này): khối không được hỏi tới được tính là còn sống.
 */
export function applyCheck(messages: readonly ModelMessage[], blocks: readonly HistoryBlock[], result: StoreCheck): Redaction {
  if (blocks.length === 0) return { kept: [...messages], sent: [...messages], record: [] }
  if (result.state !== "checked") {
    return {
      kept: [...messages],
      sent: replaceBlocks(
        messages,
        blocks.map((block) => ({ block, text: held(block) })),
      ),
      record: [],
      temporary: { state: result.state, ...(result.state === "failed" ? { reason: result.reason } : {}), blocks: blocks.length },
    }
  }
  const deleted = blocks.filter((b) => result.verdict(b) === "deleted")
  const differ = blocks.filter((b) => result.verdict(b) === "mismatch")
  const forGood = deleted.map((block) => ({ block, text: masked(block) }))
  return {
    kept: replaceBlocks(messages, forGood),
    sent: replaceBlocks(messages, [...forGood, ...differ.map((block) => ({ block, text: held(block) }))]),
    record: group(deleted),
    ...(differ.length > 0 ? { temporary: { state: "mismatch" as const, blocks: differ.length } } : {}),
  }
}

/**
 * Một dòng redact của file session được áp dụng cho các message trước nó: các khối của item và
 * version được liệt kê bị mask vĩnh viễn. Nơi gọi áp dụng mỗi dòng tại đúng vị trí của nó trong file, nên khối
 * được ghi sau dòng đó không bị đụng tới.
 */
export function applyRedactLines(messages: readonly ModelMessage[], items: readonly RedactItem[]): ModelMessage[] {
  // Nhãn ngay sau dấu giới hạn output có thể là văn bản đã lưu: một dòng không bao giờ mask nó (lần kiểm tra
  // trực tiếp cũng không bao giờ gọi nó là đã xoá), nên session được tải lại khớp với những gì đã gửi.
  const hit = (b: HistoryBlock) =>
    b.labelSure &&
    items.some(
      (i) =>
        i.kind === b.kind && (i.kind === "lesson" ? i.id === b.ref : i.name === b.ref) && i.versions.includes(b.version),
    )
  const blocks = memoryLines(messages).blocks.filter(hit)
  return replaceBlocks(
    messages,
    blocks.map((block) => ({ block, text: masked(block) })),
  )
}

/** Điều người dùng được báo, mỗi state một lần, khi có khối bị tạm giữ. */
export function temporaryNotice(t: NonNullable<Redaction["temporary"]>): string {
  if (t.state === "missing") return "Không tìm thấy kho memory; các khối memory trong phiên này tạm được che cho tới khi có lại kho."
  if (t.state === "failed") return `Kho memory không đọc được: ${t.reason}; các khối memory trong phiên này tạm được che.`
  return "Một số khối memory trong phiên này khác bản đang có trong kho (có thể kho đã được tạo lại); các khối đó tạm được che."
}
