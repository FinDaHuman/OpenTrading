import { chmod, mkdir, readFile, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"

/**
 * `bun run install:global` — đưa `opentrading` và `ot` lên PATH để TUI mở ra ở bất kỳ
 * thư mục nào mà lệnh được gõ. Giống Claude Code và Codex, các launcher được đặt vào ~/.local/bin và
 * PATH không bao giờ bị sửa, chỉ được hướng dẫn. Chúng chạy source của checkout này (cập nhật = git pull),
 * với các flag giữ bunfig.toml riêng của thư mục (preload = code) và .env ở ngoài Bun.
 */

export const SHIM_MARK = "opentrading-shim"
export const SHIM_NAMES = ["opentrading", "ot"]

export interface ShimFile {
  file: string
  content: string
}

export interface InstallOptions {
  /** Checkout mà các shim chạy (chứa src/index.tsx). */
  root: string
  /** Nơi đặt các shim. */
  dir: string
  /** Bun dùng để chạy (mặc định: Bun đang chạy script này, để bỏ qua shim bun.cmd trên PATH); dùng `bun` trên PATH nếu nó không còn. */
  bun?: string
  platform?: NodeJS.Platform
}

/** Một từ được đặt trong dấu nháy đơn kiểu POSIX. */
const shQuote = (s: string) => `'${s.replaceAll("'", `'\\''`)}'`

export function shimFiles(opts: InstallOptions): ShimFile[] {
  const platform = opts.platform ?? process.platform
  const files: ShimFile[] = []
  const bun = opts.bun ?? process.execPath
  for (const name of SHIM_NAMES) {
    if (platform === "win32") {
      // `%` mở đầu một biến trong file .cmd, kể cả khi nằm trong dấu nháy.
      const root = path.win32.resolve(opts.root).replaceAll("%", "%%")
      files.push({
        file: path.join(opts.dir, `${name}.cmd`),
        content: [
          "@echo off",
          `rem ${SHIM_MARK}: written by "bun run install:global" in ${root}; run it again to update.`,
          "setlocal",
          `set "OT_BUN=${bun.replaceAll("%", "%%")}"`,
          `if not exist "%OT_BUN%" set "OT_BUN=bun"`,
          // Một commit cũ hơn được checkout ở đó chưa có launcher: source của nó sẽ chạy.
          `set "OT_ENTRY=${root}\\src\\cli\\dev-launch.ts"`,
          `if not exist "%OT_ENTRY%" set "OT_ENTRY=${root}\\src\\index.tsx"`,
          `"%OT_BUN%" --config="${root}\\src\\cli\\launcher.bunfig.toml" --no-env-file --no-install "%OT_ENTRY%" %*`,
          "",
        ].join("\r\n"),
      })
    }
    // Cả trên Windows: Git Bash tìm tên trần, không bao giờ tìm .cmd.
    const root = opts.root.replaceAll("\\", "/")
    files.push({
      file: path.join(opts.dir, name),
      content: [
        "#!/bin/sh",
        `# ${SHIM_MARK}: written by "bun run install:global" in ${root}; run it again to update.`,
        `b=${shQuote(bun.replaceAll("\\", "/"))}; [ -x "$b" ] || b=bun`,
        // Một commit cũ hơn được checkout ở đó chưa có launcher: source của nó sẽ chạy.
        `e=${shQuote(`${root}/src/cli/dev-launch.ts`)}; [ -f "$e" ] || e=${shQuote(`${root}/src/index.tsx`)}`,
        `exec "$b" --config=${shQuote(`${root}/src/cli/launcher.bunfig.toml`)} --no-env-file --no-install "$e" "$@"`,
        "",
      ].join("\n"),
    })
  }
  return files
}

async function ours(file: string) {
  const text = await readFile(file, "utf8").catch(() => undefined)
  if (text === undefined) return "missing" as const
  return text.includes(SHIM_MARK) ? ("ours" as const) : ("foreign" as const)
}

export interface InstallResult {
  written: string[]
  /** Các file cùng tên thuộc về chương trình khác: không bao giờ bị ghi đè. */
  skipped: string[]
}

export async function installShims(opts: InstallOptions): Promise<InstallResult> {
  await mkdir(opts.dir, { recursive: true })
  const result: InstallResult = { written: [], skipped: [] }
  for (const shim of shimFiles(opts)) {
    if ((await ours(shim.file)) === "foreign") {
      result.skipped.push(shim.file)
      continue
    }
    await writeFile(shim.file, shim.content, "utf8")
    if (!shim.file.endsWith(".cmd")) await chmod(shim.file, 0o755)
    result.written.push(shim.file)
  }
  return result
}

/** Chỉ xóa các file do script này ghi; trả về danh sách các file đó. */
export async function uninstallShims(opts: InstallOptions): Promise<string[]> {
  const removed: string[] = []
  for (const shim of shimFiles(opts)) {
    if ((await ours(shim.file)) !== "ours") continue
    await rm(shim.file, { force: true })
    removed.push(shim.file)
  }
  return removed
}

export function onPath(dir: string, pathEnv = process.env.PATH ?? process.env.Path ?? "", platform = process.platform) {
  const norm = (p: string) => {
    const resolved = (platform === "win32" ? path.win32 : path.posix).resolve(p).replace(/[\\/]+$/, "")
    return platform === "win32" ? resolved.toLowerCase() : resolved
  }
  const target = norm(dir)
  return pathEnv
    .split(platform === "win32" ? ";" : ":")
    .filter(Boolean)
    .some((p) => norm(p) === target)
}

/** Cách đưa `dir` lên PATH, để người dùng tự chạy (chúng ta không bao giờ sửa profile của họ). */
export function pathHint(dir: string, platform = process.platform, shell = process.env.SHELL ?? "") {
  if (platform === "win32") {
    return [
      `${dir} chưa có trong PATH. Chạy trong PowerShell rồi mở terminal mới:`,
      `  [Environment]::SetEnvironmentVariable("Path", [Environment]::GetEnvironmentVariable("Path", "User") + ";${dir}", "User")`,
    ].join("\n")
  }
  if (shell.endsWith("fish")) return `${dir} chưa có trong PATH. Chạy: fish_add_path ${shQuote(dir)}`
  const rc = shell.endsWith("zsh") ? "~/.zshrc" : "~/.bashrc"
  return [`${dir} chưa có trong PATH. Chạy rồi mở terminal mới:`, `  echo 'export PATH="${dir}:$PATH"' >> ${rc}`].join("\n")
}

if (import.meta.main) {
  const argv = process.argv.slice(2)
  const i = argv.indexOf("--dir")
  const dir = path.resolve(i >= 0 && argv[i + 1] ? argv[i + 1]! : path.join(os.homedir(), ".local", "bin"))
  const opts = { root: path.resolve(import.meta.dir, "../.."), dir }

  if (argv.includes("--uninstall")) {
    const removed = await uninstallShims(opts)
    console.log(removed.length > 0 ? `Đã gỡ: ${removed.join(", ")}` : `Không có lệnh nào của OpenTrading trong ${dir}.`)
    process.exit(0)
  }

  const { written, skipped } = await installShims(opts)
  for (const file of written) console.log(`Đã ghi ${file}`)
  for (const file of skipped) console.log(`Bỏ qua ${file}: file này không phải của OpenTrading, không ghi đè.`)
  if (!Bun.which("bun")) console.log("Không thấy bun trong PATH: lệnh sẽ không chạy được cho tới khi thêm bun vào PATH.")
  if (!onPath(dir)) console.log(pathHint(dir))
  else console.log("Xong. Mở terminal ở thư mục bất kỳ và gõ: opentrading (hoặc ot)")
  process.exit(skipped.length > 0 && written.length === 0 ? 1 : 0)
}
