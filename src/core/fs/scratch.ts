import { createHash } from "node:crypto"
import { lstatSync } from "node:fs"
import { lstat, mkdir } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { isInside } from "./path-safety"
import { realish } from "./workspace"

/**
 * Scratchpad của session: một thư mục trong thư mục temp của hệ thống, nơi agent giữ script,
 * kết quả trung gian và file xuất không thuộc về project của người dùng, và ghi vào đó
 * mà không cần hỏi (trừ khi ở ‖ read-only). Bố cục giống Claude Code:
 * `<tmp>/opentrading/<cwd>/<session id>/scratchpad`.
 *
 * Thư mục được bỏ qua phê duyệt là thư mục project (`<tmp>/opentrading/<cwd>`), cố định trong suốt
 * tiến trình, còn session id thay đổi khi /new, /clear và resume: một subagent chạy nền
 * đã bắt đầu trước /new vẫn tiếp tục ghi vào nơi nó được chỉ định.
 */

/** Phần cwd dài nhất trong đường dẫn: Windows vẫn vấp phải đường dẫn 260 ký tự (Python). */
const CWD_MAX = 60

/** cwd dưới dạng một tên thư mục, đặt tên giống Claude Code, nhưng ngắn hơn và có hash khi bị cắt. */
export function scratchFolderName(cwd: string): string {
  const name = cwd.replace(/[^a-zA-Z0-9]/g, "-")
  if (name.length <= CWD_MAX) return name
  return `${name.slice(0, CWD_MAX)}-${createHash("sha256").update(cwd).digest("hex").slice(0, 8)}`
}

/** `<tmp>/opentrading` (Windows: thư mục temp vốn đã riêng cho từng người dùng) hoặc `<tmp>/opentrading-<uid>`. */
export function scratchBase(tmp = process.env.OPENTRADING_TMPDIR || os.tmpdir(), platform: NodeJS.Platform = process.platform): string {
  const uid = platform === "win32" ? undefined : process.getuid?.()
  return path.join(tmp, uid === undefined ? "opentrading" : `opentrading-${uid}`)
}

export interface ScratchOptions {
  /** Thư mục temp để dựng bên dưới (cho test); mặc định là OPENTRADING_TMPDIR hoặc os.tmpdir(). */
  tmp?: string
  platform?: NodeJS.Platform
}

export class Scratchpad {
  /** `<tmp>/opentrading/<cwd>`, symlink và tên ngắn 8.3 được phân giải một lần. */
  readonly project: string
  /** Tắt trong /config: không thư mục, không dòng trong prompt, không lối tắt phê duyệt. */
  enabled = true
  private session?: string
  /** Như khi dựng, trước khi phân giải: bước kiểm tra quyền sở hữu nhìn vào đường dẫn này, không phải đích của link. */
  private readonly rawBase: string
  /** `<tmp>/opentrading`, đã phân giải: thư mục mà các session cũ được dọn khỏi đó. */
  readonly base: string
  private readonly platform: NodeJS.Platform
  /** Thư mục gốc không qua được kiểm tra quyền sở hữu (/tmp dùng chung trên POSIX): tắt trong suốt tiến trình. */
  private unsafe = false

  constructor(cwd: string, opts: ScratchOptions = {}) {
    this.platform = opts.platform ?? process.platform
    this.rawBase = scratchBase(opts.tmp, this.platform)
    try {
      this.unsafe = !this.owned(lstatSync(this.rawBase))
    } catch {
      // chưa có: ensure() sẽ tạo nó
    }
    this.base = realish(this.rawBase)
    this.project = path.join(this.base, scratchFolderName(path.resolve(cwd)))
  }

  /** POSIX: một thư mục thật của chúng ta (/tmp dùng chung cho phép bất kỳ ai cài sẵn một link ở đó trước). */
  private owned(info: { isSymbolicLink(): boolean; isDirectory(): boolean; uid: number }) {
    if (this.platform === "win32") return true
    return !info.isSymbolicLink() && info.isDirectory() && (!process.getuid || info.uid === process.getuid())
  }

  /** Cuộc hội thoại hiện đang ghi (khởi động, /new, /clear, resume). */
  attach(sessionId: string) {
    this.session = sessionId
  }

  get active() {
    return this.usable && this.session !== undefined
  }

  /** Đang bật, và thư mục gốc đã qua kiểm tra quyền sở hữu. */
  get usable() {
    return this.enabled && !this.unsafe
  }

  /** Thư mục của session này, hoặc undefined khi tắt. */
  dir(): string | undefined {
    return this.active ? path.join(this.project, this.session!, "scratchpad") : undefined
  }

  /** `abs` nằm trong các thư mục scratch của project (nơi gọi cũng kiểm tra cả đường dẫn đã phân giải). */
  contains(abs: string): boolean {
    return this.enabled && !this.unsafe && isInside(abs, this.project, this.platform) && isInside(realish(abs), this.project, this.platform)
  }

  /**
   * Tạo thư mục của session (mỗi lượt: rẻ, và tạo lại nó sau khi hệ điều hành đã dọn
   * thư mục temp). Trên POSIX, thư mục gốc phải là thư mục thật do chúng ta sở hữu, nếu không scratchpad vẫn tắt.
   */
  async ensure(): Promise<string | undefined> {
    const dir = this.dir()
    if (!dir) return undefined
    try {
      await mkdir(this.rawBase, { recursive: true, mode: 0o700 })
      if (!this.owned(await lstat(this.rawBase))) {
        this.unsafe = true
        return undefined
      }
      await mkdir(dir, { recursive: true, mode: 0o700 })
      return dir
    } catch {
      return undefined
    }
  }
}
