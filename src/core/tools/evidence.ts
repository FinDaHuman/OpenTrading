import { appendFileSync, closeSync, mkdirSync, openSync, readSync, statSync } from "node:fs"
import path from "node:path"

/**
 * Mọi kết quả MCP của một session, đầy đủ, nằm cạnh file session. Dữ liệu thị trường lấy lại
 * sẽ khác với những gì một câu trả lời đã trích dẫn, nên các con số mà câu trả lời dựa vào phải
 * đọc được sau khi khởi động lại hoặc sau compaction. Nằm ngoài JSONL riêng của session, nơi giữ
 * văn bản đã cắt bớt, và mỗi kết quả một dòng JSON, để một process bị kill vẫn giữ những gì nó đã ghi.
 */
export interface Evidence {
  /** `rN` khi kết quả có một ref; kết quả chỉ một dòng thì không có. */
  ref?: string
  callId: string
  tool: string
  input: unknown
  /** Thời điểm nó được lấy về. Envelope trong `text` cho biết dữ liệu cũ đến mức nào. */
  at: string
  text: string
  sourceInput?: unknown
  rawText?: string
  rawSha256?: string
  visibleSha256?: string
}

/** Một session vượt mức này vẫn tiếp tục làm việc với những gì nó có; các ref mới hơn giới hạn chỉ nằm trong RAM. */
const MAX_BYTES = 64 * 1024 * 1024

export const evidenceFile = (sessionDir: string) => path.join(sessionDir, "evidence", "results.jsonl")

/**
 * Đồng bộ, vì một lượt có thể kết thúc ngay sau đó: một tool result là hiếm so với lời gọi mạng
 * đã tạo ra nó. Không bao giờ throw: mất một bản sao không được làm tool call thất bại.
 */
export function appendEvidence(file: string, record: Evidence) {
  try {
    if ((statSync(file, { throwIfNoEntry: false })?.size ?? 0) > MAX_BYTES) return
    mkdirSync(path.dirname(file), { recursive: true })
    appendFileSync(file, `${JSON.stringify(record)}\n`)
  } catch {}
}

/**
 * Những gì của file đã được parse cho tới giờ: `end` là byte ngay sau dòng hoàn chỉnh cuối cùng.
 * File chỉ lớn lên bằng cách ghi nối, nên một lần đọc sau chỉ parse các byte sau `end` thay vì
 * toàn bộ file (tới 64 MB) trên UI thread sau mỗi kết quả mới.
 */
let cached: { file: string; end: number; records: Evidence[] } | undefined

const parseLines = (text: string): Evidence[] =>
  text.split("\n").flatMap((line) => {
    if (!line) return []
    try {
      return [JSON.parse(line) as Evidence]
    } catch {
      return []
    }
  })

/** Một dòng bị cắt do crash sẽ bị bỏ qua; các dòng trước nó vẫn tốt. */
export function readEvidence(file: string): Evidence[] {
  let size: number
  let fd: number | undefined
  try {
    // ENOTDIR trên Linux khi một thư mục cha là file: điều này không được ngăn một session mở ra.
    size = statSync(file).size
    // Một file khác, hoặc một file đã ngắn đi (không phải ghi nối): parse nó từ đầu.
    if (cached?.file !== file || size < cached.end) cached = { file, end: 0, records: [] }
    if (size === cached.end) return cached.records
    const bytes = Buffer.alloc(size - cached.end)
    fd = openSync(file, "r")
    const read = readSync(fd, bytes, 0, bytes.length, cached.end)
    const chunk = bytes.subarray(0, read)
    // 0x0A không bao giờ xuất hiện bên trong một ký tự UTF-8 nhiều byte, nên cắt ở đó là an toàn.
    const complete = chunk.lastIndexOf(0x0a) + 1
    cached.records = [...cached.records, ...parseLines(chunk.subarray(0, complete).toString("utf8"))]
    cached.end += complete
    // Dòng cuối chưa có ký tự xuống dòng (đang được ghi, hoặc bị cắt do crash) được đọc mỗi lần
    // và chỉ được giữ khi nó đã hoàn chỉnh.
    const tail = parseLines(chunk.subarray(complete).toString("utf8"))
    return tail.length > 0 ? [...cached.records, ...tail] : cached.records
  } catch {
    return []
  } finally {
    if (fd !== undefined) closeSync(fd)
  }
}
