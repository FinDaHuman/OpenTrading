/**
 * Kết quả thô của các tool call dữ liệu gần đây, theo một ref ngắn mà model có thể gọi tên (`r3`).
 *
 * Không phải model nào cũng thấy được ID lời gọi của provider (Gemini không có ID nào model đọc được), nên
 * harness đóng dấu `[ref rN]` ở đầu mỗi kết quả MCP có mang mảng dữ liệu và
 * giữ văn bản chưa bị cắt ở đây. Sau đó `chart_render({from_call: "r3"})` tự đọc các con số:
 * model không bao giờ phải gõ lại chúng, và biểu đồ có thể chứa nhiều điểm hơn phần
 * văn bản (đã bị cắt) mà model thấy. Dùng chung cho cả tiến trình, nên kết quả của subagent cũng truy cập được. RAM giữ
 * các kết quả gần đây; file bằng chứng của session (evidence.ts) trả lời cho phần còn lại, kể cả sau khi
 * khởi động lại.
 *
 * Mỗi kết quả thuộc về session đang mở lúc nó đến: lịch sử của một session được mở lại
 * có thể nhắc `r1` cho dữ liệu mà tiến trình này chưa từng thấy, và `r1` của session khác không được
 * trả lời thay cho nó.
 */

import { mkdirSync, writeFileSync } from "node:fs"
import path from "node:path"
import { appendEvidence, evidenceFile, readEvidence, type Evidence } from "./evidence"

const MAX_ENTRIES = 40
const MAX_BYTES = 8 * 1024 * 1024

export interface StoredResult {
  ref: string
  tool: string
  text: string
  callId?: string
  sourceInput?: unknown
  rawText?: string
  rawSha256?: string
  visibleSha256?: string
  at: number
  /** Session mà kết quả được lấy trong đó ("" khi ngoài session: chạy headless, test). */
  session: string
}

/** Một kết quả dữ liệu ghi thành <ref>.json có kích thước tối đa bằng này; kết quả lớn hơn chỉ nằm trong RAM và file bằng chứng. */
export const RESULT_FILE_MAX_BYTES = 5 * 1024 * 1024
/** Tổng tất cả file kết quả của một session. */
export const RESULT_FILES_MAX_BYTES = 50 * 1024 * 1024

const store = new Map<string, StoredResult>()
/**
 * Nơi mỗi kết quả dữ liệu cũng được ghi thành `<ref>.json` cho các script (issue #309 A2): một lệnh shell
 * không đọc được tool result mà model thấy, nên nếu không có file thì nó gõ lại các con số,
 * nguồn gây tính toán sai phổ biến nhất. undefined: không ghi.
 */
let exportDir: (() => string | undefined) | undefined
let exportedBytes = 0
let counter = 0
let bytes = 0
let session = ""
/** File bằng chứng của session đang mở; undefined khi không có thư mục session (chạy headless). */
let evidence: string | undefined

/**
 * Session mà các kết quả mới thuộc về và nơi các ref được tra cứu (start, /new, resume). `history`:
 * hội thoại được mở lại, để ref mới không bao giờ dùng lại số mà nó đã nhắc. `dir`: thư mục
 * của session, nơi file bằng chứng cũng giữ các ref mà subagent đã lấy.
 */
export function useResultSession(id: string, history?: string, dir?: string) {
  session = id
  exportedBytes = 0
  evidence = dir ? evidenceFile(dir) : undefined
  for (const m of history?.matchAll(/\[ref r(\d+)\]/g) ?? []) counter = Math.max(counter, Number(m[1]))
  for (const saved of evidence ? readEvidence(evidence) : []) counter = Math.max(counter, Number(saved.ref?.slice(1) ?? 0))
}

/** Giữ một kết quả đầy đủ cho session: thứ mà `recallResult` dùng làm fallback. */
export function keepEvidence(record: Omit<Evidence, "at">) {
  if (evidence) appendEvidence(evidence, { ...record, at: new Date().toISOString() })
}

/** Ghi kết quả dữ liệu thành `<ref>.json` vào thư mục này (là một hàm: thư mục tạm của session có thể đổi chỗ); undefined thì dừng ghi. */
export function exportResultsTo(dir: string | (() => string | undefined) | undefined) {
  exportDir = typeof dir === "string" ? () => dir : dir
}

/** Thư mục mà kết quả dữ liệu đang được ghi vào lúc này, nếu có. */
export function resultExportDir(): string | undefined {
  return exportDir?.()
}

/** JSON mà một kết quả mang theo (phần văn bản sau dòng nhãn nếu có), hoặc undefined khi không có. */
function resultJson(text: string): string | undefined {
  // Bản thân dòng nhãn có thể mở đầu bằng "[" ("[nguồn: …]"): thử từng dấu mở ngoặc trong phần đầu.
  for (let start = 0; start <= 200 && start < text.length; start++) {
    if (text[start] !== "[" && text[start] !== "{") continue
    const body = text.slice(start)
    try {
      JSON.parse(body)
      return body
    } catch {}
  }
  return undefined
}

function writeResultFile(ref: string, text: string) {
  const dir = resultExportDir()
  if (!dir || text.length > RESULT_FILE_MAX_BYTES) return
  const body = resultJson(text)
  if (body === undefined) return
  const size = Buffer.byteLength(body)
  if (size > RESULT_FILE_MAX_BYTES || exportedBytes + size > RESULT_FILES_MAX_BYTES) return
  try {
    mkdirSync(dir, { recursive: true })
    writeFileSync(path.join(dir, `${ref}.json`), body)
    exportedBytes += size
  } catch {
    // Ổ đĩa đầy hoặc thư mục chỉ đọc chỉ làm mất bản sao; bản thân kết quả không bị ảnh hưởng.
  }
}

/**
 * Dung lượng một kết quả đã lưu chiếm, tính bằng byte UTF-8: văn bản model đã đọc và phản hồi thô được giữ
 * bên cạnh (#336). Đây là ngân sách lưu trữ, không phải số đo bộ nhớ JS heap.
 */
const storedBytes = (r: Pick<StoredResult, "text" | "rawText">) => Buffer.byteLength(r.text) + (r.rawText ? Buffer.byteLength(r.rawText) : 0)

export function rememberResult(tool: string, text: string, source: Partial<Pick<StoredResult, "callId" | "sourceInput" | "rawText" | "rawSha256" | "visibleSha256">> = {}): string {
  const ref = `r${++counter}`
  store.set(ref, { ref, tool, text, at: Date.now(), session, ...source })
  // Văn bản model đã đọc (ngày đã ở dạng ISO, normalizeNetDates trong wrap.ts; chưa bị giới hạn độ dài), không phải phản hồi
  // thô: script phải thấy cùng các ngày như model. sha256 của nó là `visibleSha256` của dòng bằng chứng
  // khi kết quả là JSON thuần (#311 review F5).
  writeResultFile(ref, text)
  bytes += storedBytes(store.get(ref)!)
  while (store.size > MAX_ENTRIES || bytes > MAX_BYTES) {
    const oldest = store.keys().next().value
    if (oldest === undefined) break
    bytes -= storedBytes(store.get(oldest)!)
    store.delete(oldest)
  }
  return ref
}

/** Một ref của session hiện tại; kết quả của session khác coi như đã mất, giống kết quả đã bị loại khỏi bộ nhớ. */
export function recallResult(ref: string): StoredResult | undefined {
  const id = ref.trim().replace(/^\[?ref\s+/i, "").replace(/\]$/, "")
  const stored = store.get(id)
  if (stored?.session === session) return stored
  const saved = evidence ? readEvidence(evidence).find((e) => e.ref === id) : undefined
  return saved && { ref: id, tool: saved.tool, text: saved.text, at: Date.parse(saved.at), session, callId: saved.callId, sourceInput: saved.sourceInput ?? saved.input, rawText: saved.rawText, rawSha256: saved.rawSha256, visibleSha256: saved.visibleSha256 }
}

/** Một kết quả của session đang mở theo ref hoặc call id: từ file bằng chứng, hoặc RAM khi chạy headless. */
export function findResult(id: string): Pick<Evidence, "ref" | "tool" | "text" | "at"> | undefined {
  const saved = evidence ? readEvidence(evidence).find((e) => e.ref === id || e.callId === id) : undefined
  if (saved) return saved
  const stored = recallResult(id)
  return stored && { ref: stored.ref, tool: stored.tool, text: stored.text, at: new Date(stored.at).toISOString() }
}

/** Các ref của session hiện tại còn được lưu, cũ nhất trước. */
export function storedResults(): StoredResult[] {
  return [...store.values()].filter((r) => r.session === session)
}

/** Chỉ dùng cho test. */
export function clearResults() {
  store.clear()
  counter = 0
  bytes = 0
  exportDir = undefined
  exportedBytes = 0
  session = ""
  evidence = undefined
}

/** Parse một tool result dạng JSON; văn bản không phải JSON (hoặc chỉ có dòng tiền tố JSON) cho ra undefined. */
export function parseResult(text: string): unknown {
  const start = text.search(/[[{]/)
  if (start < 0 || start > 200) return undefined
  try {
    return JSON.parse(text.slice(start))
  } catch {
    return undefined
  }
}

/** Kết quả đã parse có chứa mảng đáng vẽ biểu đồ hay không: ≥3 số, hoặc ≥2 object có một số. */
export function hasDataArray(value: unknown, depth = 0): boolean {
  if (depth > 5 || value === null || typeof value !== "object") return false
  if (Array.isArray(value)) {
    if (value.length >= 3 && value.every((v) => typeof v === "number")) return true
    if (value.length >= 2 && value.some((v) => v && typeof v === "object" && !Array.isArray(v) && Object.values(v).some((x) => typeof x === "number"))) {
      return true
    }
    return value.slice(0, 20).some((v) => hasDataArray(v, depth + 1))
  }
  return Object.values(value).some((v) => hasDataArray(v, depth + 1))
}

export const REF_PREFIX = "[ref "
