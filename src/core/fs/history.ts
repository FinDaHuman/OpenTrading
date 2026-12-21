import { appendFile, copyFile, mkdir, readdir, rm, stat, unlink, writeFile } from "node:fs/promises"
import path from "node:path"
import { hashBytes } from "./file-state"
import { samePathKey } from "./path-safety"

/**
 * Bản sao của các file trước khi write_file / edit_file thay đổi chúng, để /undo có thể khôi phục lại
 * (file history của Claude Code; opencode giữ một git repo bóng). Thư mục của nhà đầu tư
 * hiếm khi nằm trong git, nên đây là cách duy nhất để quay lại. Mỗi lần chạy OpenTrading một thư mục:
 * `<data>/file-history/<run>/` chứa các bản sao và một `index.jsonl`; các lần chạy cũ hơn 30 ngày
 * bị xoá lúc khởi động. Chỉ các thay đổi do những tool này thực hiện được bao phủ, không gồm thay đổi của shell.
 */

export interface Change {
  /** 1 = thay đổi đầu tiên của lần chạy này. */
  n: number
  path: string
  tool: string
  at: string
  /** File chưa tồn tại: undo sẽ xoá nó. */
  created: boolean
  /** Bản sao của file trước khi thay đổi (không có khi `created`). */
  backup?: string
  /** sha1 của nội dung tool đã ghi: undo sẽ hỏi trước khi ghi đè một file đã thay đổi kể từ đó. */
  after: string
  /** Đã được /undo khôi phục. */
  undone?: boolean
}

export const HISTORY_KEEP_DAYS = 30

export class FileHistory {
  private changes: Change[] = []
  /** Các file mà cuộc hội thoại này đã tạo (auto mode coi chúng là của chính session). */
  private createdKeys = new Set<string>()
  readonly dir: string

  constructor(root: string, run = `${new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)}-${process.pid}`) {
    this.dir = path.join(root, run)
  }

  /**
   * Gọi trước khi ghi `abs` (có byte hiện tại là `before`, hoặc undefined khi nó chưa
   * tồn tại), rồi gọi `commit` với nội dung đã ghi. Sao chép byte cũ trước, nên nếu crash
   * giữa hai bước thì bản sao vẫn còn.
   */
  async before(abs: string, before: Uint8Array | undefined): Promise<{ commit: (after: Uint8Array, tool: string) => Promise<Change> }> {
    const n = this.changes.length + 1
    let backup: string | undefined
    if (before) {
      await mkdir(this.dir, { recursive: true })
      backup = path.join(this.dir, `${String(n).padStart(4, "0")}-${path.basename(abs)}`)
      await writeFile(backup, before)
    }
    return {
      commit: async (after, tool) => {
        const change: Change = { n, path: abs, tool, at: new Date().toISOString(), created: !before, ...(backup ? { backup } : {}), after: hashBytes(after) }
        this.changes.push(change)
        if (!before) this.createdKeys.add(samePathKey(abs))
        await mkdir(this.dir, { recursive: true })
        await appendFile(path.join(this.dir, "index.jsonl"), `${JSON.stringify(change)}\n`)
        return change
      },
    }
  }

  /** Mới nhất trước. */
  list(): Change[] {
    return [...this.changes].reverse()
  }

  /**
   * Một cuộc hội thoại mới (/new, /clear, resume): các file do cuộc hội thoại trước tạo không còn
   * là "của chính session" đối với auto mode nữa. /undo vẫn giữ chúng.
   */
  newConversation() {
    this.createdKeys.clear()
  }

  /** File được write_file tạo trong cuộc hội thoại này. */
  createdThisRun(abs: string) {
    return this.createdKeys.has(samePathKey(abs))
  }

  /**
   * Khôi phục thay đổi `n`: phục hồi bản sao, hoặc xoá file mà tool đã tạo. Từ chối (trừ khi
   * `force`) khi file đã thay đổi sau khi tool ghi nó, để các chỉnh sửa sau đó không bị mất.
   */
  async undo(n: number, force = false): Promise<{ ok: string } | { error: string }> {
    const change = this.changes.find((c) => c.n === n)
    if (!change) return { error: `Không có thay đổi số ${n}. Gõ /undo để xem danh sách.` }
    if (change.undone) return { error: `Thay đổi số ${n} đã được hoàn tác.` }
    let current: Uint8Array | undefined
    try {
      current = new Uint8Array(await Bun.file(change.path).arrayBuffer())
    } catch {
      current = undefined
    }
    if (!force && current && hashBytes(current) !== change.after) {
      return { error: `${change.path} đã thay đổi sau lần ${change.tool} này; hoàn tác sẽ mất các thay đổi đó. Gõ /undo ${n} --force nếu vẫn muốn.` }
    }
    if (change.created) {
      if (current) await unlink(change.path)
      change.undone = true
      return { ok: `Đã xoá ${change.path} (file do ${change.tool} tạo).` }
    }
    await mkdir(path.dirname(change.path), { recursive: true })
    await copyFile(change.backup!, change.path)
    change.undone = true
    return { ok: `Đã khôi phục ${change.path} về trước lần ${change.tool} lúc ${change.at.slice(11, 19)}.` }
  }
}

/** Xoá các mục (thư mục history, output tool đã lưu) cũ hơn `days` (cố gắng hết mức, lúc khởi động). */
export async function pruneHistory(root: string, days = HISTORY_KEEP_DAYS, now = Date.now()) {
  let entries: string[]
  try {
    entries = await readdir(root)
  } catch {
    return
  }
  for (const name of entries) {
    const dir = path.join(root, name)
    try {
      const info = await stat(dir)
      if (now - info.mtimeMs > days * 86_400_000) await rm(dir, { recursive: true, force: true })
    } catch {
      // có thể một tiến trình khác đang dùng nó
    }
  }
}
