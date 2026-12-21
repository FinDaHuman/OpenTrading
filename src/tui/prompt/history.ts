import { appendFile, chmod, mkdir, readFile, writeFile } from "node:fs/promises"
import path from "node:path"
import { dataDir } from "../../core/paths"

/**
 * Lịch sử prompt cho ↑/↓ và Ctrl+R, giống `~/.claude/history.jsonl` của Claude Code:
 * một file toàn cục chỉ ghi nối thêm, mọi dòng đã gửi (kể cả lệnh slash), mới nhất
 * ở cuối. Chỉ các mục gần đây nhất được giữ trong bộ nhớ và gọi lại.
 */
export type HistoryEntry = {
  text: string
  ts: number
  /** Nội dung của các pill `[Pasted text #N]` trong `text`, theo N (ảnh không được giữ). */
  pastes?: Record<string, string>
}

/** Các lần dán có tổng lớn hơn mức này không được ghi vào file; nhãn của chúng chỉ là văn bản thường. */
const MAX_PASTES_CHARS = 1_000_000

/** Số mục mà ↑ và Ctrl+R có thể tới được (Claude Code đọc lại 100). */
export const MAX_RECALL = 100
/** File được ghi lại còn MAX_RECALL dòng khi nó lớn quá mức này. */
const MAX_FILE_LINES = 500

export const historyFile = () => path.join(dataDir(), "prompt-history.jsonl")

let entries: HistoryEntry[] = []
let loaded: Promise<void> | undefined
let writing: Promise<void> = Promise.resolve()

function parse(raw: string): HistoryEntry[] {
  const out: HistoryEntry[] = []
  for (const line of raw.split("\n")) {
    if (!line.trim()) continue
    try {
      const value = JSON.parse(line) as Partial<HistoryEntry>
      if (typeof value.text !== "string" || !value.text.trim()) continue
      const pastes = value.pastes && typeof value.pastes === "object" ? value.pastes : undefined
      out.push({ text: value.text, ts: Number(value.ts) || 0, ...(pastes ? { pastes } : {}) })
    } catch {
      // Dòng cuối bị cụt (crash giữa lúc ghi) được bỏ qua, phần còn lại vẫn nạp.
    }
  }
  return out
}

/** Đọc file một lần mỗi process (và đọc lại sau `resetHistory`). */
export function loadHistory(): Promise<void> {
  loaded ??= (async () => {
    let raw = ""
    try {
      raw = await readFile(historyFile(), "utf8")
    } catch {
      return
    }
    const all = parse(raw)
    const recent = all.slice(-MAX_RECALL)
    // Những gì gõ trước khi nạp xong vẫn là mới nhất.
    entries = [...recent, ...entries]
    if (all.length > MAX_FILE_LINES) {
      writing = writing.then(() => write(recent.map((e) => JSON.stringify(e) + "\n").join(""), false)).catch(() => {})
    }
  })()
  return loaded
}

async function write(data: string, append: boolean) {
  const file = historyFile()
  await mkdir(path.dirname(file), { recursive: true })
  // Prompt có thể chứa ghi chú riêng tư: chỉ chủ sở hữu đọc được, giống mcp-auth.json.
  if (append) await appendFile(file, data, { encoding: "utf8", mode: 0o600 })
  else await writeFile(file, data, { encoding: "utf8", mode: 0o600 })
  if (process.platform !== "win32") await chmod(file, 0o600).catch(() => {})
}

/** Ghi nhớ một prompt đã gửi (hoặc đã xoá). Văn bản trống và lặp lại mục mới nhất được bỏ qua. */
export function addHistory(text: string, pastes?: Record<string, string>) {
  if (!text.trim()) return
  const size = Object.values(pastes ?? {}).reduce((n, p) => n + p.length, 0)
  const kept = size > 0 && size <= MAX_PASTES_CHARS ? pastes : undefined
  const last = entries.at(-1)
  if (last?.text === text && JSON.stringify(last.pastes) === JSON.stringify(kept)) return
  const entry: HistoryEntry = { text, ts: Date.now(), ...(kept ? { pastes: kept } : {}) }
  entries.push(entry)
  if (entries.length > MAX_RECALL) entries = entries.slice(-MAX_RECALL)
  writing = writing.then(() => write(JSON.stringify(entry) + "\n", true)).catch(() => {})
}

/** Mới nhất trước. */
export function historyEntries(): string[] {
  return entries.map((e) => e.text).reverse()
}

/** Nội dung đã dán đằng sau các pill của mục mới nhất có văn bản này. */
export function pastesFor(text: string): Record<string, string> | undefined {
  for (let i = entries.length - 1; i >= 0; i--) if (entries[i]!.text === text) return entries[i]!.pastes
  return undefined
}

/** Chờ các lần ghi đang treo (cho test, lúc thoát). */
export const historyFlushed = () => writing

/** Quên bản sao trong bộ nhớ để lần `loadHistory` tiếp theo đọc lại file (cho test). */
export function resetHistory() {
  entries = []
  loaded = undefined
}

/**
 * Ctrl+R: các mục chứa `query` (không phân biệt hoa thường), mới nhất trước, không
 * trùng lặp. Query rỗng khớp với mọi thứ.
 */
export function searchHistory(query: string): string[] {
  const q = query.toLowerCase()
  const seen = new Set<string>()
  const out: string[] = []
  for (const text of historyEntries()) {
    if (seen.has(text) || !text.toLowerCase().includes(q)) continue
    seen.add(text)
    out.push(text)
  }
  return out
}

/**
 * ↑/↓ duyệt qua lịch sử. Chỉ số -1 là bản nháp đang gõ, được lưu ở lần ↑ đầu tiên
 * và trả lại khi ↓ đi quá mục mới nhất.
 */
export class HistoryCursor {
  private index = -1
  private draft = ""

  /** Mục đang hiển thị, hoặc undefined khi đã quay về bản nháp. */
  get current(): string | undefined {
    return this.index < 0 ? undefined : historyEntries()[this.index]
  }

  /** Quên vị trí (sau khi gửi, hoặc khi văn bản gọi lại đã bị sửa). */
  reset() {
    this.index = -1
    this.draft = ""
  }

  /** Mục cũ hơn, hoặc undefined khi không còn. `value` là nội dung ô nhập đang giữ. */
  up(value: string): string | undefined {
    const list = historyEntries()
    // Gõ đè lên một mục đã gọi lại sẽ biến nó thành bản nháp mới.
    if (this.index >= 0 && value !== list[this.index]) this.reset()
    if (this.index + 1 >= list.length) return undefined
    if (this.index < 0) this.draft = value
    this.index++
    return list[this.index]
  }

  /** Mục mới hơn, bản nháp đã lưu khi vượt quá mục mới nhất, hoặc undefined khi đã ở bản nháp. */
  down(value: string): string | undefined {
    const list = historyEntries()
    if (this.index >= 0 && value !== list[this.index]) this.reset()
    if (this.index < 0) return undefined
    this.index--
    return this.index < 0 ? this.draft : list[this.index]
  }
}
