import { lstat, readdir, rmdir, unlink } from "node:fs/promises"
import path from "node:path"
import type { Scratchpad } from "./scratch"

/**
 * Kích thước và tuổi của các thư mục scratchpad (scratch.ts). Claude Code không bao giờ dọn các thư mục temp
 * của nó, nên chúng phình ra không giới hạn; ở đây các session cũ bị xoá sau `keepDays` và người dùng
 * được báo khi các thư mục của project vượt quá một kích thước.
 *
 * Mọi lần duyệt đều dùng lstat và không bao giờ đi vào link: một junction trong thư mục session có thể trỏ về
 * home, và cả việc đếm lẫn việc xoá đều không được đi theo nó.
 */

export const SCRATCH_KEEP_DAYS = 30
export const SCRATCH_WARN_MB = 1024
/** Tối đa một lần duyệt kích thước trong khoảng thời gian này (nó chạy ở nền, sau khi một lượt bắt đầu). */
export const SCAN_INTERVAL_MS = 30 * 60_000
/** Số entry một lần duyệt xem xét; vượt quá thì kích thước là "ít nhất". */
const MAX_ENTRIES = 50_000

export interface TreeSize {
  bytes: number
  files: number
  /** mtime mới nhất thấy được (file và thư mục), ms. */
  newest: number
  /** Dừng ở MAX_ENTRIES: các con số là cận dưới. */
  partial: boolean
}

/** Số byte, số file và mtime mới nhất dưới `dir`, không đi theo link; bằng 0 khi thư mục không tồn tại. */
export async function treeSize(dir: string, maxEntries = MAX_ENTRIES): Promise<TreeSize> {
  const size: TreeSize = { bytes: 0, files: 0, newest: 0, partial: false }
  const stack = [dir]
  let seen = 0
  while (stack.length > 0) {
    const current = stack.pop()!
    if (++seen > maxEntries) {
      size.partial = true
      break
    }
    let info
    try {
      info = await lstat(current)
    } catch {
      continue
    }
    size.newest = Math.max(size.newest, info.mtimeMs)
    if (info.isSymbolicLink()) continue
    if (!info.isDirectory()) {
      size.bytes += info.size
      size.files++
      continue
    }
    try {
      for (const name of await readdir(current)) stack.push(path.join(current, name))
    } catch {
      // không đọc được: đếm những gì có thể
    }
  }
  return size
}

/** Xoá `p`; một link bị xoá như một link, đích của nó không bị đụng tới (junction cũng vậy). */
export async function removeTree(p: string): Promise<void> {
  let info
  try {
    info = await lstat(p)
  } catch {
    return
  }
  if (info.isSymbolicLink()) {
    // Windows: link thư mục hoặc junction xoá bằng rmdir, link file xoá bằng unlink.
    await unlink(p).catch(() => rmdir(p))
    return
  }
  if (!info.isDirectory()) return unlink(p)
  for (const name of await readdir(p)) await removeTree(path.join(p, name))
  await rmdir(p)
}

/** Một thư mục thật của chúng ta (POSIX: thuộc sở hữu của người dùng này), không bao giờ là link. */
async function ownedDir(p: string): Promise<boolean> {
  try {
    const info = await lstat(p)
    return !info.isSymbolicLink() && info.isDirectory() && (!process.getuid || info.uid === process.getuid())
  } catch {
    return false
  }
}

async function children(dir: string): Promise<string[]> {
  try {
    return (await readdir(dir)).map((name) => path.join(dir, name))
  } catch {
    return []
  }
}

/**
 * Xoá các thư mục session không bị đụng tới trong `days` ngày (mtime mới nhất ở bất kỳ đâu bên trong), trong mọi
 * project dưới `base`, rồi xoá các project còn trống. `skip`: các thư mục vẫn được giữ lại (session
 * hiện tại). Lần duyệt chạm giới hạn entry sẽ giữ thư mục của nó: file mới nhất có thể chưa được thấy.
 */
export async function pruneScratch(base: string, days = SCRATCH_KEEP_DAYS, opts: { now?: number; skip?: string[] } = {}): Promise<number> {
  const now = opts.now ?? Date.now()
  const skip = new Set((opts.skip ?? []).map((p) => path.resolve(p)))
  let removed = 0
  if (!(await ownedDir(base))) return 0
  for (const project of await children(base)) {
    if (!(await ownedDir(project))) continue
    for (const session of await children(project)) {
      if (skip.has(path.resolve(session)) || !(await ownedDir(session))) continue
      const size = await treeSize(session)
      if (size.partial || now - size.newest <= days * 86_400_000) continue
      try {
        await removeTree(session)
        removed++
      } catch {
        // đang được tiến trình khác sử dụng
      }
    }
    if ((await children(project)).length === 0) await rmdir(project).catch(() => {})
  }
  return removed
}

/** Một cửa sổ OpenTrading khác trong cùng thư mục có thể đang dùng thư mục session thay đổi gần đây như thế này. */
export const CLEAR_SPARE_MS = 60 * 60_000

/**
 * /scratch clear: xoá các thư mục session khác của project không thay đổi trong giờ vừa qua
 * (một cửa sổ khác trong cùng thư mục có thể đang chạy); `current` xoá luôn cả thư mục của session này.
 */
export async function clearScratch(pad: Scratchpad, opts: { current?: boolean; now?: number } = {}): Promise<{ removed: number; spared: number }> {
  const now = opts.now ?? Date.now()
  const mine = pad.dir() ? path.resolve(path.dirname(pad.dir()!)) : undefined
  let removed = 0
  let spared = 0
  if (!(await ownedDir(pad.project))) return { removed, spared }
  for (const session of await children(pad.project)) {
    const isMine = path.resolve(session) === mine
    if ((isMine && !opts.current) || !(await ownedDir(session))) continue
    if (!isMine) {
      const size = await treeSize(session)
      if (size.partial || now - size.newest < CLEAR_SPARE_MS) {
        spared++
        continue
      }
    }
    try {
      await removeTree(session)
      removed++
    } catch {
      spared++
    }
  }
  return { removed, spared }
}

/** "820 MB", "1,3 GB" (dấu phẩy thập phân kiểu Việt Nam). */
export function formatSize(bytes: number): string {
  const mb = bytes / 1024 / 1024
  if (mb < 1) return `${Math.max(0, Math.round(bytes / 1024))} KB`
  if (mb < 1024) return `${Math.round(mb)} MB`
  return `${(mb / 1024).toFixed(1).replace(".", ",")} GB`
}

export interface ScratchUsage {
  project: TreeSize
  session: TreeSize
  /** Các thư mục session trong project. */
  sessions: number
}

/** Các thư mục của project và của session này, cho /scratch và cảnh báo kích thước. */
export async function scratchUsage(pad: Scratchpad): Promise<ScratchUsage> {
  const dir = pad.dir()
  const [project, session, sessions] = await Promise.all([
    treeSize(pad.project),
    dir ? treeSize(path.dirname(dir)) : Promise.resolve({ bytes: 0, files: 0, newest: 0, partial: false }),
    children(pad.project).then((c) => c.length),
  ])
  return { project, session, sessions }
}

/**
 * Cảnh báo kích thước dưới câu trả lời: một lần duyệt ở nền khi một lượt bắt đầu (tối đa một lần mỗi
 * SCAN_INTERVAL_MS), được đọc khi lượt kết thúc. Mỗi bậc của `warnBytes` được báo một lần
 * (1 GB, rồi 2 GB…); giảm xuống dưới bậc đầu tiên thì reset lại.
 */
export class ScratchMonitor {
  private lastStart = Number.NEGATIVE_INFINITY
  private pending?: Promise<void>
  private latest?: ScratchUsage
  private step = 0
  private reported = 0

  constructor(
    private readonly pad: Scratchpad,
    private readonly opts: { warnBytes: () => number | Promise<number>; intervalMs?: number; now?: () => number; usage?: (pad: Scratchpad) => Promise<ScratchUsage> } = {
      warnBytes: () => SCRATCH_WARN_MB * 1024 * 1024,
    },
  ) {}

  /** Một lượt đã bắt đầu: duyệt các thư mục ở nền nếu lần duyệt trước đã đủ cũ. */
  start(): void {
    const now = this.opts.now?.() ?? Date.now()
    if (!this.pad.active || this.pending || now - this.lastStart < (this.opts.intervalMs ?? SCAN_INTERVAL_MS)) return
    this.lastStart = now
    this.pending = Promise.all([this.opts.warnBytes(), (this.opts.usage ?? scratchUsage)(this.pad)])
      .then(([step, usage]) => {
        this.step = step
        this.latest = usage
      })
      .catch(() => {})
      .finally(() => (this.pending = undefined))
  }

  /** Chờ một lần duyệt đang chạy (cho test). */
  async settled(): Promise<void> {
    await this.pending
  }

  /** Cảnh báo hiển thị dưới câu trả lời của lượt này, một lần cho mỗi bậc vượt qua; nếu không thì undefined. */
  takeWarning(): string | undefined {
    const usage = this.latest
    if (!usage) return undefined
    this.latest = undefined
    if (this.step <= 0) return undefined
    const level = Math.floor(usage.project.bytes / this.step)
    if (level === 0) this.reported = 0
    if (level <= this.reported) return undefined
    this.reported = level
    const atLeast = usage.project.partial ? "hơn " : ""
    return `Thư mục tạm của dự án đã ${atLeast}${formatSize(usage.project.bytes)} (phiên này ${formatSize(usage.session.bytes)}, ${usage.sessions} phiên): ${this.pad.project} · /scratch để xem, /scratch clear để xoá các phiên khác`
  }
}
