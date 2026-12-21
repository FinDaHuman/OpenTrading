import { createHash } from "node:crypto"
import { appendFile, mkdir, open, readdir, readFile, writeFile } from "node:fs/promises"
import path from "node:path"
import type { DeskRunView } from "./types"

/**
 * Một lần chạy desk trên đĩa: `sessions/…/<session>/desk/<runId>/journal.jsonl` (mỗi agent
 * đã trả lời là một dòng) và `meta.json` (những gì /desk resume cần: playbook, version, args, kích thước).
 *
 * Resume phát lại các lời gọi agent() từ journal theo key. Claude Code khớp phần tiền tố không đổi
 * theo thứ tự bắt đầu; với các pipeline chạy đồng thời, thứ tự bắt đầu phụ thuộc vào agent nào
 * xong trước, nên ở đây key chính là lời gọi (version, prompt, danh tính) cộng với số
 * lời gọi giống hệt đã có trước nó. Một kết quả upstream thay đổi sẽ làm đổi các prompt downstream
 * trích dẫn nó, nên key của chúng cũng đổi theo.
 */
export interface JournalEntry {
  type: "result"
  key: string
  label: string
  phase: string
  /** Giá trị mà agent() resolve ra: dữ liệu có cấu trúc, hoặc văn bản báo cáo. */
  value: unknown
  requests: number
  tokens: { input: number; output: number }
  agentId?: string
  /** Các nguồn mà agent không lấy được (DeskAgentView.dataGaps), được giữ lại để lần chạy được resume vẫn báo cáo chúng. */
  dataGaps?: string[]
  ts: string
}

export interface DeskMeta {
  format: 1
  id: string
  playbook: string
  version: string
  args: unknown
  size: DeskRunView["size"]
  effort?: DeskRunView["effort"]
  /** `effort` được chọn riêng cho lần chạy này; nếu không thì nó lấy từ desk.effort và resume sẽ đọc lại. */
  effortOverride?: boolean
  status: DeskRunView["status"]
  cut?: DeskRunView["cut"]
  createdAt: string
  updatedAt: string
  counters: DeskRunView["counters"]
  sessionId?: string
}

export const deskDir = (sessionDir: string) => path.join(sessionDir, "desk")

/** Hash của một lời gọi agent(): version của playbook, prompt, và những gì làm thay đổi câu trả lời. */
export function callHash(version: string, prompt: string, identity: unknown): string {
  return createHash("sha256").update(JSON.stringify([version, prompt, identity])).digest("hex").slice(0, 16)
}

/** Key của journal: hash của lời gọi và số lời gọi giống hệt đã có trước nó trong lần chạy. */
export const agentKey = (hash: string, occurrence: number) => `${hash}#${occurrence}`

export class DeskJournal {
  private writing: Promise<void> = Promise.resolve()
  /** Đã kiểm tra cuối file xem có dòng nào bị crash cắt dở hay chưa (một lần cho mỗi instance). */
  private tailChecked = false
  readonly dir: string
  readonly file: string
  readonly metaFile: string

  constructor(sessionDir: string, runId: string) {
    this.dir = path.join(deskDir(sessionDir), runId)
    this.file = path.join(this.dir, "journal.jsonl")
    this.metaFile = path.join(this.dir, "meta.json")
  }

  /** Các kết quả đã ghi đến giờ, theo key; file bị thiếu hoặc hỏng được coi là journal rỗng. */
  async load(): Promise<Map<string, JournalEntry>> {
    const text = await readFile(this.file, "utf8").catch(() => "")
    const out = new Map<string, JournalEntry>()
    for (const line of text.split("\n")) {
      if (!line.trim()) continue
      try {
        const entry = JSON.parse(line) as JournalEntry
        if (entry.type === "result" && typeof entry.key === "string") out.set(entry.key, entry)
      } catch {
        // Một dòng bị cắt do crash: agent đó đơn giản là chạy lại.
      }
    }
    return out
  }

  /** meta.json của lần chạy, hoặc undefined khi nó bị thiếu, hỏng hoặc không phải loại /desk có thể hiển thị. */
  async readMeta(): Promise<DeskMeta | undefined> {
    try {
      const meta = JSON.parse(await readFile(this.metaFile, "utf8")) as DeskMeta
      return isMeta(meta) ? meta : undefined
    } catch {
      return undefined
    }
  }

  /** Ghi theo thứ tự; lỗi đĩa được chuyển cho `onError`, không bao giờ ném ra (lần chạy vẫn tiếp tục). */
  append(entry: JournalEntry, onError?: (error: unknown) => void) {
    return this.queue(async () => {
      await mkdir(this.dir, { recursive: true })
      // Crash giữa dòng sẽ không để lại ký tự xuống dòng: entry tiếp theo sẽ bị dính vào mảnh đó và
      // bị bỏ cùng nó khi load. Thay vào đó, bắt đầu entry trên một dòng riêng (mảnh dở không được đọc).
      const lead = this.tailChecked ? "" : await this.unterminatedTail()
      this.tailChecked = true
      await appendFile(this.file, lead + JSON.stringify(entry) + "\n", "utf8")
    }, onError)
  }

  /** "\n" khi journal kết thúc mà không có ký tự này (dòng cuối bị cắt), nếu không thì "". */
  private async unterminatedTail(): Promise<string> {
    let handle
    try {
      handle = await open(this.file, "r")
    } catch {
      return "" // chưa có journal
    }
    try {
      const { size } = await handle.stat()
      if (size === 0) return ""
      const last = new Uint8Array(1)
      await handle.read(last, 0, 1, size - 1)
      return last[0] === 0x0a ? "" : "\n"
    } finally {
      await handle.close()
    }
  }

  writeMeta(meta: DeskMeta, onError?: (error: unknown) => void) {
    return this.queue(async () => {
      await mkdir(this.dir, { recursive: true })
      await writeFile(this.metaFile, JSON.stringify(meta, null, 2) + "\n", "utf8")
    }, onError)
  }

  flush() {
    return this.writing
  }

  private queue(work: () => Promise<void>, onError?: (error: unknown) => void) {
    this.writing = this.writing.then(work).catch((error) => onError?.(error))
    return this.writing
  }
}

/**
 * Những gì /desk và resume đọc mà không kiểm tra thêm: id, ngày và bộ đếm. Một meta.json
 * bị sửa tay hoặc bị cắt dở sẽ bị bỏ qua riêng; nó không bao giờ làm hỏng danh sách các lần chạy khác.
 */
function isMeta(value: unknown): value is DeskMeta {
  if (!value || typeof value !== "object") return false
  const m = value as Record<string, unknown>
  const text = (v: unknown) => typeof v === "string" && v.length > 0
  const c = m.counters as Record<string, unknown> | undefined
  const counters = !!c && typeof c === "object" && ["agents", "cached", "requests", "input", "output"].every((k) => typeof c[k] === "number")
  return m.format === 1 && text(m.id) && text(m.playbook) && text(m.version) && text(m.status) && text(m.createdAt) && typeof m.updatedAt === "string" && counters
}

/** Các lần chạy được ghi trong một thư mục session, mới nhất trước. */
export async function listDeskRuns(sessionDir: string): Promise<DeskMeta[]> {
  const ids = await readdir(deskDir(sessionDir)).catch(() => [] as string[])
  const metas = await Promise.all(ids.map((id) => new DeskJournal(sessionDir, id).readMeta()))
  return metas.filter((m): m is DeskMeta => !!m).sort((a, b) => b.createdAt.localeCompare(a.createdAt))
}
