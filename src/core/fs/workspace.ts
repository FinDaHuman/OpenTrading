import { existsSync, mkdirSync, realpathSync, statSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import { dataDir } from "../paths"
import { isInside, pathFor, resolveUserPath, samePathKey, type SafetyEnv } from "./path-safety"
import type { Scratchpad } from "./scratch"

/**
 * Nơi agent làm việc: thư mục mà OpenTrading được mở, cộng các thư mục người dùng thêm
 * bằng /add-dir. Đường dẫn tương đối được phân giải theo root đầu tiên, và (từ các tool chỉnh sửa trở đi)
 * việc ghi ra ngoài các root này luôn phải hỏi.
 *
 * Khi mở từ thư mục home, gốc ổ đĩa hoặc thư mục hệ thống, "workspace" sẽ là
 * cả ổ đĩa, nên một thư mục riêng `<data>/workspace` được dùng thay thế (Claude Code và
 * Codex tin cậy thư mục làm việc vì nó là một repo; cwd của nhà đầu tư thường không phải).
 */

export interface WorkspaceEnv {
  home?: string
  data?: string
  platform?: NodeJS.Platform
}

/** Đường dẫn thật của `p`, hoặc của thư mục tổ tiên gần nhất đang tồn tại cộng phần đuôi còn thiếu (đã phân giải symlink). */
export function realish(p: string): string {
  const abs = path.resolve(p)
  let current = abs
  const tail: string[] = []
  for (;;) {
    try {
      return path.join(realpathSync.native(current), ...tail)
    } catch {
      const parent = path.dirname(current)
      if (parent === current) return abs
      tail.unshift(path.basename(current))
      current = parent
    }
  }
}

/** Các thư mục cấp cao nhất trên Windows thuộc về hệ thống (trên mọi ổ đĩa). */
const WINDOWS_SYSTEM = new Set(["windows", "program files", "program files (x86)", "programdata", "users", "perflogs", "$recycle.bin", "system volume information", "recovery", "boot"])

/** Lý do `dir` quá rộng để làm workspace, hoặc undefined. */
export function unsafeRoot(dir: string, e: WorkspaceEnv = {}): string | undefined {
  const home = e.home ?? os.homedir()
  const data = e.data ?? dataDir()
  const platform = e.platform ?? process.platform
  const flavor = pathFor(platform)
  const abs = flavor.resolve(dir)
  const key = samePathKey(abs, platform)
  if (key === samePathKey(home, platform)) return "the home folder"
  const root = flavor.parse(abs).root
  if (key === samePathKey(root, platform)) return "a drive root"
  const topLevel = samePathKey(flavor.dirname(abs), platform) === samePathKey(root, platform)
  // Windows: D:\Dau-tu là một thư mục bình thường; chỉ các thư mục hệ thống là bị cấm.
  // POSIX: mọi thư mục con trực tiếp của / đều là thư mục hệ thống (/usr, /etc, /home, /tmp…).
  if (topLevel && (platform !== "win32" || WINDOWS_SYSTEM.has(flavor.basename(abs).toLowerCase()))) return "a top-level system folder"
  if (isInside(abs, data, platform)) return "OpenTrading's data folder"
  return undefined
}

const capitalize = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

export class Workspace {
  /** Đường dẫn tương đối được phân giải ở đây; artifact mặc định được đặt ở đây. */
  readonly primary: string
  /** Lý do cwd bị thay bằng `<data>/workspace`, hoặc undefined khi cwd chính là workspace. */
  readonly fallbackReason?: string
  /** Thư mục temp của session (scratch.ts), do runtime thiết lập; undefined trong test và eval. */
  scratch?: Scratchpad
  private extra: string[] = []
  private readonly platform: NodeJS.Platform
  private readonly home: string
  private readonly data: string

  constructor(cwd: string, opts: WorkspaceEnv & { dirs?: string[] } = {}) {
    this.platform = opts.platform ?? process.platform
    this.home = opts.home ?? os.homedir()
    this.data = opts.data ?? dataDir()
    const reason = unsafeRoot(cwd, { home: this.home, data: this.data, platform: this.platform })
    if (reason) {
      this.fallbackReason = reason
      this.primary = path.join(this.data, "workspace")
      try {
        mkdirSync(this.primary, { recursive: true })
      } catch {
        // thay vào đó được tạo ở lần ghi đầu tiên
      }
    } else this.primary = path.resolve(cwd)
    for (const dir of opts.dirs ?? []) {
      const added = this.validate(dir)
      if (typeof added === "string" && !this.extra.some((d) => samePathKey(d, this.platform) === samePathKey(added, this.platform))) this.extra.push(added)
    }
  }

  /** Home, data dir và platform cho các bước kiểm tra đường dẫn bí mật (test trỏ chúng tới các thư mục temp). */
  env(): SafetyEnv {
    return { home: this.home, data: this.data, platform: this.platform }
  }

  roots(): string[] {
    return [this.primary, ...this.extra]
  }

  /** Đường dẫn tuyệt đối cho thứ model hoặc người dùng gõ vào (dấu ngoặc kép, `~`, tương đối so với root chính). */
  resolve(raw: string): string {
    return resolveUserPath(raw, this.primary, this.home)
  }

  /** Nằm trong một trong các root, symlink được phân giải ở cả hai phía. */
  contains(abs: string): boolean {
    const real = realish(abs)
    return this.roots().some((root) => isInside(real, realish(root), this.platform))
  }

  /** Nằm trong thư mục project của scratchpad, symlink được phân giải ở cả hai phía (ghi vào đó bỏ qua phê duyệt). */
  inScratch(abs: string): boolean {
    return this.scratch?.contains(abs) ?? false
  }

  /** Thư mục cần thêm, hoặc một thông báo lỗi. */
  validate(raw: string): string | { error: string } {
    const dir = resolveUserPath(raw, this.primary, this.home)
    if (!existsSync(dir)) return { error: `Không có thư mục ${dir}.` }
    try {
      if (!statSync(dir).isDirectory()) return { error: `${dir} không phải thư mục.` }
    } catch (error) {
      return { error: `Không đọc được ${dir}: ${error instanceof Error ? error.message : String(error)}` }
    }
    const reason = unsafeRoot(dir, { home: this.home, data: this.data, platform: this.platform })
    if (reason) return { error: `Không thêm ${dir} (${reason}): quá rộng để agent ghi file. Chọn một thư mục con.` }
    return dir
  }

  /** Thêm một root cho session này. Trả về thư mục hoặc một thông báo lỗi. */
  add(raw: string): { dir: string } | { error: string } {
    const dir = this.validate(raw)
    if (typeof dir !== "string") return dir
    if (this.roots().some((r) => isInside(dir, r, this.platform))) return { error: `${dir} đã nằm trong workspace.` }
    this.extra.push(dir)
    return { dir }
  }

  /**
   * Lời nhắc `<quyen_tep>`: đường dẫn tương đối đi đâu và những thư mục nào là workspace.
   * `present`: các tool đã đăng ký; gợi ý read/find chỉ nêu tên các tool đó (không có: không gợi ý).
   */
  describe(present?: ReadonlySet<string>): string {
    const has = (name: string) => !present || present.has(name)
    const readHint = [
      has("read_file") && "Read files/folders the user gives (even outside the workspace) with read_file",
      has("glob_files") && "find files with glob_files",
      has("grep_files") && "search text in files with grep_files",
    ].filter(Boolean)
    const lines = [
      `Workspace: ${this.primary}${this.fallbackReason ? ` (the user opened OpenTrading in ${this.fallbackReason}, so this separate folder is used)` : ""}.`,
      ...(this.extra.length > 0 ? [`Extra folders: ${this.extra.join("; ")}.`] : []),
      readHint.length === 3
        ? "Relative paths are from the workspace. Read files/folders the user gives (even outside the workspace) with read_file; find files with glob_files, search text in files with grep_files."
        : `Relative paths are from the workspace.${readHint.length > 0 ? ` ${capitalize(readHint.join("; "))}.` : ""}`,
    ]
    const scratch = this.scratch?.dir()
    if (scratch) {
      lines.push(
        `Session temp folder: ${scratch}. Use it for temporary files (scripts, intermediate results, exports that are not part of the user's project) instead of %TEMP% or /tmp (files the user wants to keep still go in the workspace); writing here needs no approval (except in read-only mode), shell commands are approved as usual. Use another temp folder only if the user asks.`,
      )
    }
    return lines.join("\n")
  }
}
