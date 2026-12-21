/**
 * Sandbox hệ điều hành tùy chọn cho shell tool (issue #352; config `shell.sandbox`, flag `--sandbox`).
 * Mặc định tắt. Khi bật, mọi lệnh mà shell tool chạy (kể cả lệnh số học và lệnh liệt kê,
 * cả trong subagent và các lần chạy desk) chạy không có mạng và chỉ được ghi trong các
 * thư mục workspace và thư mục temp; thư mục dữ liệu riêng của OpenTrading luôn chỉ đọc ngay cả khi
 * nó nằm bên trong một trong các thư mục đó. Các lời hỏi phê duyệt không đổi: sandbox là bức tường thứ hai,
 * không phải lý do để hỏi ít hơn.
 *
 * - Linux: bubblewrap (`bwrap`): toàn bộ filesystem chỉ đọc, các thư mục được ghi được bind lại
 *   ở chế độ đọc-ghi, namespace mạng và PID mới.
 * - macOS: `sandbox-exec` với một profile Seatbelt; các thư mục là tham số `-D`, không bao giờ được dán
 *   vào văn bản profile.
 * - Windows: không cô lập. Người dùng được cảnh báo; lệnh chạy như khi không có sandbox.
 *
 * Thất bại theo hướng đóng: trên Linux và macOS, một sandbox đang bật nhưng không chạy được (thiếu bwrap, không có user
 * namespace trong container) sẽ chặn mọi lệnh shell bằng một lỗi; không có gì chạy ngoài sandbox.
 * Việc đọc không bị giới hạn, và các file tool, MCP và web tool không chạy trong sandbox (docs/permissions.md).
 */

import { existsSync, realpathSync } from "node:fs"
import path from "node:path"

export type SandboxStatus =
  | { kind: "ready"; tool: "bwrap" | "sandbox-exec"; path: string }
  /** Tool chưa được cài đặt. */
  | { kind: "missing"; tool: "bwrap" | "sandbox-exec" }
  /** Đã cài đặt nhưng lần chạy thử thất bại (không có unprivileged user namespace, AppArmor): `detail` là stderr của nó. */
  | { kind: "broken"; tool: "bwrap" | "sandbox-exec"; path: string; detail: string }
  /** Windows, hoặc nền tảng khác không có sandbox ở đây: lệnh chạy không được cô lập. */
  | { kind: "unsupported"; platform: NodeJS.Platform }

/** Các thư mục mà lệnh được ghi vào, và các thư mục bên trong chúng vẫn giữ chỉ đọc. */
export interface SandboxPlan {
  writable: string[]
  readOnly: string[]
}

const SEATBELT = "/usr/bin/sandbox-exec"

let probed: SandboxStatus | undefined

/** Những gì `bwrap` cần để hoạt động ở đây: một lần chạy thử với cùng các namespace mà một lệnh nhận được. */
function probeBwrap(): SandboxStatus {
  const bwrap = Bun.which("bwrap")
  if (!bwrap) return { kind: "missing", tool: "bwrap" }
  try {
    const run = Bun.spawnSync([bwrap, ...BWRAP_BASE, "--", "/bin/sh", "-c", "true"], { stdout: "ignore", stderr: "pipe", stdin: "ignore", timeout: 10_000 })
    if (run.exitCode === 0) return { kind: "ready", tool: "bwrap", path: bwrap }
    return { kind: "broken", tool: "bwrap", path: bwrap, detail: run.stderr.toString().trim().split("\n")[0] || `exit ${run.exitCode}` }
  } catch (error) {
    return { kind: "broken", tool: "bwrap", path: bwrap, detail: error instanceof Error ? error.message : String(error) }
  }
}

function probeSeatbelt(): SandboxStatus {
  if (!existsSync(SEATBELT)) return { kind: "missing", tool: "sandbox-exec" }
  try {
    const run = Bun.spawnSync([SEATBELT, "-p", "(version 1)(allow default)", "/bin/sh", "-c", "true"], { stdout: "ignore", stderr: "pipe", stdin: "ignore", timeout: 10_000 })
    if (run.exitCode === 0) return { kind: "ready", tool: "sandbox-exec", path: SEATBELT }
    return { kind: "broken", tool: "sandbox-exec", path: SEATBELT, detail: run.stderr.toString().trim().split("\n")[0] || `exit ${run.exitCode}` }
  } catch (error) {
    return { kind: "broken", tool: "sandbox-exec", path: SEATBELT, detail: error instanceof Error ? error.message : String(error) }
  }
}

/** Sandbox có chạy được trên máy này không; kiểm tra một lần mỗi process (một lần chạy thử, không chỉ xem PATH). */
export function probeSandbox(): SandboxStatus {
  if (probed) return probed
  const platform = process.platform
  probed = platform === "linux" ? probeBwrap() : platform === "darwin" ? probeSeatbelt() : { kind: "unsupported", platform }
  return probed
}

/**
 * Các namespace và mount mà mọi lệnh trong sandbox nhận được (probe dùng y như vậy). `/run` là một
 * tmpfs rỗng: namespace mạng mới không chặn `connect()` trên một socket file, và `/run`
 * chứa những socket vươn ra bên ngoài (Docker socket, D-Bus và systemd user bus, mà
 * `systemd-run --user` của nó khởi chạy một process không có sandbox). `/var/run` là symlink tới nó.
 */
const BWRAP_BASE = ["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/run", "--unshare-net", "--unshare-pid", "--unshare-ipc", "--die-with-parent"]

/** `/var/run` khi nó là một thư mục riêng thay vì symlink thông thường tới `/run`. */
function separateVarRun(): string[] {
  try {
    return realpathSync("/var/run") === "/run" ? [] : ["--tmpfs", "/var/run"]
  } catch {
    return []
  }
}

/** Các thư mục đang tồn tại, đã phân giải symlink, không lặp lại (bwrap từ chối một nguồn không tồn tại). */
function realDirs(dirs: string[]): string[] {
  const out: string[] = []
  for (const dir of dirs) {
    try {
      const real = realpathSync(dir)
      if (!out.includes(real)) out.push(real)
    } catch {
      // không có ở đó: không có gì để bind
    }
  }
  return out
}

const inside = (dir: string, root: string) => dir !== root && dir.startsWith(root.endsWith(path.sep) ? root : root + path.sep)

/**
 * Các thư mục theo thứ tự được áp dụng: có thể ghi, rồi chỉ đọc chồng lên trên, rồi các thư mục
 * có thể ghi nằm bên trong một thư mục chỉ đọc được mở lại (một workspace bên trong thư mục
 * dữ liệu, `<data>/workspace`, vẫn ghi được trong khi config bên cạnh nó thì không).
 */
export function sandboxLayers(plan: SandboxPlan): { writable: string[]; readOnly: string[]; reopened: string[] } {
  const writable = realDirs(plan.writable)
  const readOnly = realDirs(plan.readOnly)
  const reopened = writable.filter((dir) => readOnly.some((root) => inside(dir, root)))
  return { writable, readOnly, reopened }
}

/**
 * argv chạy `argv` dưới bubblewrap: filesystem chỉ đọc, các thư mục ghi được
 * bind lại ở chế độ đọc-ghi, các thư mục chỉ đọc chồng lên trên (bind sau thắng), không có mạng.
 */
export function bwrapArgv(bwrap: string, plan: SandboxPlan, argv: string[], cwd: string): string[] {
  const { writable, readOnly, reopened } = sandboxLayers(plan)
  const out = [bwrap, ...BWRAP_BASE, ...separateVarRun()]
  for (const dir of writable) out.push("--bind", dir, dir)
  // Socket của X server trong một thư mục temp ghi được: một client cửa sổ có thể gõ vào các cửa sổ khác.
  for (const dir of writable) if (existsSync(path.join(dir, ".X11-unix"))) out.push("--tmpfs", path.join(dir, ".X11-unix"))
  for (const dir of readOnly) out.push("--ro-bind", dir, dir)
  for (const dir of reopened) out.push("--bind", dir, dir)
  out.push("--chdir", cwd, "--")
  return [...out, ...argv]
}

const subpaths = (prefix: string, n: number) => Array.from({ length: n }, (_, i) => `(subpath (param "${prefix}${i}"))`).join(" ")

/**
 * Profile Seatbelt: cho phép mọi thứ trừ mạng và việc ghi; việc ghi được cho phép lại
 * trong các thư mục ghi được và vài file thiết bị mà chương trình ghi vào, bị cấm lại trong các
 * thư mục chỉ đọc, được cho phép lại trong các thư mục mở lại (luật khớp cuối cùng thắng). Đường dẫn được đưa
 * vào dưới dạng tham số `-D`, không bao giờ dưới dạng văn bản profile.
 */
export function seatbeltProfile(writable: number, readOnly: number, reopened: number): string {
  return [
    "(version 1)",
    "(allow default)",
    "(deny network*)",
    "(deny file-write*)",
    `(allow file-write* ${subpaths("W", writable)} (literal "/dev/null") (literal "/dev/zero") (literal "/dev/dtracehelper") (regex #"^/dev/tty") (regex #"^/dev/fd/"))`,
    ...(readOnly > 0 ? [`(deny file-write* ${subpaths("R", readOnly)})`] : []),
    ...(reopened > 0 ? [`(allow file-write* ${subpaths("O", reopened)})`] : []),
  ].join("\n")
}

export function seatbeltArgv(path: string, plan: SandboxPlan, argv: string[]): string[] {
  const { writable, readOnly, reopened } = sandboxLayers(plan)
  const param = (prefix: string, dirs: string[]) => dirs.flatMap((dir, i) => ["-D", `${prefix}${i}=${dir}`])
  return [path, "-p", seatbeltProfile(writable.length, readOnly.length, reopened.length), ...param("W", writable), ...param("R", readOnly), ...param("O", reopened), ...argv]
}

/**
 * argv để spawn cho một lệnh trong sandbox, hoặc lỗi tiếng Anh mà model đọc khi
 * sandbox đang bật nhưng không chạy được (lệnh không chạy). Nền tảng không hỗ trợ nhận lại `argv`
 * không đổi: người dùng đã được cảnh báo lúc khởi động.
 */
export function sandboxedArgv(status: SandboxStatus, plan: SandboxPlan, argv: string[], cwd: string): string[] | { error: string } {
  if (status.kind === "unsupported") return argv
  if (status.kind === "ready") return status.tool === "bwrap" ? bwrapArgv(status.path, plan, argv, cwd) : seatbeltArgv(status.path, plan, argv)
  const why = status.kind === "missing" ? `${status.tool} is not installed` : `${status.tool} cannot run here (${status.detail})`
  return { error: `The command did not run: the shell sandbox is on but ${why}. No shell command can run until the user fixes the sandbox or turns it off; tell the user, do not retry.` }
}

/** Câu mà mô tả shell nhận được khi đang ở trong sandbox (model đọc, tiếng Anh). Undefined khi không có gì cô lập. */
export function sandboxDescription(enabled: boolean, status: SandboxStatus): string | undefined {
  if (!enabled || status.kind === "unsupported") return undefined
  return "Commands run in a sandbox: no network, and files can be written only in the workspace and the temp folder, so downloads and package installs fail. "
}

/**
 * Những gì người dùng được báo khi session bắt đầu (tiếng Việt), hoặc undefined khi không có
 * gì để nói. `level` "warning": lệnh chạy không được cô lập hoặc không chạy. `status` chỉ
 * cần thiết (và chỉ được probe, bằng một lần chạy thử) khi sandbox đang bật.
 */
export function sandboxNotice(
  enabled: boolean,
  status: SandboxStatus | undefined,
  opts: { bypass?: boolean; platform?: NodeJS.Platform } = {},
): { level: "info" | "warning"; text: string } | undefined {
  if (!enabled || !status) {
    // Khuyến nghị cho ▸▸▸: không có gì hỏi trước khi một lệnh chạy. Vô nghĩa ở nơi không có gì cô lập.
    const platform = opts.platform ?? process.platform
    if (opts.bypass && (platform === "linux" || platform === "darwin")) return { level: "info", text: "Khuyến nghị: chạy kèm --sandbox (hoặc shell.sandbox: true trong config) để lệnh shell không có mạng và chỉ ghi được trong workspace + thư mục tạm." }
    return undefined
  }
  if (status.kind === "unsupported") {
    return { level: "warning", text: "Sandbox shell đang bật nhưng Windows chưa có cách ly: lệnh shell vẫn chạy thẳng trên máy, có mạng và ghi được mọi nơi bạn ghi được." }
  }
  if (status.kind === "ready") return { level: "info", text: "Sandbox shell bật: lệnh shell không có mạng, chỉ ghi được trong workspace và thư mục tạm." }
  const fix = status.tool === "bwrap" ? "Cài bubblewrap (vd. sudo apt install bubblewrap)" : "Cần /usr/bin/sandbox-exec của macOS"
  const why = status.kind === "missing" ? `không tìm thấy ${status.tool}. ${fix}` : `${status.tool} không chạy được ở đây (${status.detail}); máy hoặc container có thể chặn user namespace`
  return { level: "warning", text: `Sandbox shell đang bật nhưng ${why}. Mọi lệnh shell (kể cả phép tính) sẽ bị từ chối cho tới khi sửa hoặc tắt shell.sandbox.` }
}
