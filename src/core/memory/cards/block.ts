/**
 * Khối thẻ gợi ý mà model có thể đặt ở cuối câu trả lời (spec 007, data-model §1):
 *
 *   <the_goi_y loai="bai_hoc">
 *   tieu_de: …
 *   tom_tat: …
 *   </the_goi_y>
 *
 * Mọi khối đều bị lấy ra khỏi câu trả lời, hợp lệ hay không, ở mọi lượt: một khối không bao giờ tới lịch sử hay
 * màn hình. Khối không có thẻ đóng (hoặc dài hơn MAX_BLOCK_CHARS trước khi đóng) chỉ mất dòng
 * mở đầu, nên một thẻ hỏng không bao giờ nuốt phần trả lời phía sau nó (design-v5 §6). Bộ lọc stream
 * (stream.ts) áp dụng cùng các quy tắc đó trong khi câu trả lời đang stream.
 */

export const OPEN_TAG = "<the_goi_y"
export const CLOSE_TAG = "</the_goi_y>"
/** Từ thẻ mở tới hết thẻ đóng; khối dài hơn được coi là chưa đóng. */
export const MAX_BLOCK_CHARS = 2_000

export interface RawCardBlock {
  /** Thuộc tính `loai` đúng như đã viết, undefined khi không có. */
  loai?: string
  /** Các dòng `name: value`; undefined khi có một dòng không đúng dạng đó (khối bị hỏng). */
  fields?: Record<string, string>
}

const ATTR = /loai\s*=\s*"([^"]*)"/

interface Found {
  start: number
  /** Vị trí kết thúc thẻ đóng; undefined với khối chưa đóng. */
  end?: number
}

function findBlocks(text: string): Found[] {
  const found: Found[] = []
  let from = 0
  for (;;) {
    const start = text.indexOf(OPEN_TAG, from)
    if (start < 0) return found
    const close = text.indexOf(CLOSE_TAG, start)
    const end = close < 0 ? undefined : close + CLOSE_TAG.length
    if (end !== undefined && end - start <= MAX_BLOCK_CHARS) {
      found.push({ start, end })
      from = end
    } else {
      found.push({ start })
      from = start + OPEN_TAG.length
    }
  }
}

/** Cuối dòng mà một khối chưa đóng mở ra: chỉ riêng dòng đó bị bỏ. */
const lineEnd = (text: string, start: number) => {
  const nl = text.indexOf("\n", start)
  return nl < 0 ? text.length : nl + 1
}

/** Đang ở trong một fence ``` chưa đóng tại `at`. */
const inFence = (text: string, at: number) => (text.slice(0, at).match(/```/g)?.length ?? 0) % 2 === 1

function parse(block: string): RawCardBlock {
  const headEnd = block.indexOf(">")
  const head = block.slice(0, headEnd + 1)
  const loai = ATTR.exec(head)?.[1]
  const body = block.slice(headEnd + 1, block.length - CLOSE_TAG.length)
  const fields: Record<string, string> = {}
  for (const raw of body.split("\n")) {
    const line = raw.trim()
    if (!line) continue
    const m = /^([a-z_]+)\s*:\s*(.*)$/.exec(line)
    if (!m || m[1]! in fields) return { loai }
    fields[m[1]!] = m[2]!.trim()
  }
  return { loai, fields }
}

/**
 * Câu trả lời không còn khối thẻ nào, và khối thẻ khi nó là khối duy nhất, đã đóng, nằm ở tận cuối
 * (sau nó chỉ có khoảng trắng), bắt đầu một dòng, ngoài code fence.
 */
export function stripCardBlocks(text: string): { text: string; last?: RawCardBlock } {
  if (!text.includes(OPEN_TAG)) return { text }
  const blocks = findBlocks(text)
  let out = ""
  let at = 0
  for (const b of blocks) {
    out += text.slice(at, b.start)
    at = b.end ?? lineEnd(text, b.start)
  }
  out += text.slice(at)
  const only = blocks.length === 1 ? blocks[0]! : undefined
  const last =
    only?.end !== undefined &&
    text.slice(only.end).trim() === "" &&
    (only.start === 0 || text[only.start - 1] === "\n") &&
    !inFence(text, only.start)
      ? parse(text.slice(only.start, only.end))
      : undefined
  return { text: out.replace(/\s+$/, ""), last }
}
