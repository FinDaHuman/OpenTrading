import { REF_PREFIX } from "./refs"

/**
 * Giới hạn output cho một kết quả dữ liệu. Cắt văn bản theo số ký tự để lại JSON hỏng và
 * mất các dòng mà không nói mất bao nhiêu, rồi model đọc một bảng thiếu như thể đầy đủ.
 * Thay vào đó, cách này bỏ các dòng ở giữa các mảng dài: mọi key được giữ lại, cùng các dòng đầu
 * và mới nhất, và một dòng thay cho phần còn lại cho biết bao nhiêu dòng đã bị bỏ và chúng ở đâu.
 *
 * Mỗi lần thử serialize toàn bộ kết quả, khoảng chục lần cho mỗi lần gọi bị giới hạn. Như vậy là ổn với
 * kích thước mà các tool trả về (dưới 5 MB, refs.ts từ chối lớn hơn).
 */

const MIN_ROWS = 8
const KEEP_AT_LEAST = 2
const MAX_DEPTH = 6
const STEPS = 12

interface Slot {
  owner: Record<string, unknown> | unknown[]
  key: string | number
  rows: unknown[]
}

/** Mọi mảng đủ dài để rút ngắn. */
function slots(value: unknown, depth = 0, out: Slot[] = []): Slot[] {
  if (depth > MAX_DEPTH || !value || typeof value !== "object") return out
  const entries: [string | number, unknown][] = Array.isArray(value) ? value.map((v, i) => [i, v]) : Object.entries(value)
  for (const [key, child] of entries) {
    if (Array.isArray(child) && child.length >= MIN_ROWS) out.push({ owner: value as Slot["owner"], key, rows: child })
    else slots(child, depth + 1, out)
  }
  return out
}

function shorten(rows: unknown[], keep: number, where: string) {
  const head = Math.ceil(keep / 2)
  const tail = keep - head
  return [...rows.slice(0, head), `[... ${rows.length - keep}/${rows.length} middle rows omitted; ${where} ...]`, ...rows.slice(rows.length - tail)]
}

/** Kết quả trong phạm vi `max` ký tự, hoặc undefined khi không phải các dòng làm nó dài. */
export function capTable(output: string, max: number): string | undefined {
  const ref = /^\[ref (r\d+)\] /.exec(output)
  const body = ref ? output.slice(ref[0].length) : output
  let parsed: unknown
  try {
    parsed = JSON.parse(body)
  } catch {
    return undefined
  }
  const prefix = ref ? `${REF_PREFIX}${ref[1]}] ` : ""
  const where = ref ? `full in ref ${ref[1]}: charts read it directly, read_result reads it verbatim` : "call the tool with a narrower range if needed"
  const room = max - prefix.length
  const list = slots(parsed)
  if (list.length === 0) return undefined
  // Cùng một phần chia cho mọi mảng: một lô mã giữ số dòng đều nhau cho mỗi mã, nên không
  // mã nào bị đọc như thể chỉ có hai cây nến.
  const at = (share: number) => {
    for (const slot of list) {
      const keep = Math.min(slot.rows.length - 1, Math.max(KEEP_AT_LEAST, Math.floor(slot.rows.length * share)))
      ;(slot.owner as Record<string | number, unknown>)[slot.key] = shorten(slot.rows, keep, where)
    }
    return JSON.stringify(parsed)
  }
  let low = 0
  let high = 1
  for (let step = 0; step < STEPS; step++) {
    const share = (low + high) / 2
    if (at(share).length <= room) low = share
    else high = share
  }
  const text = at(low)
  return text.length <= room ? `${prefix}${text}` : undefined
}
