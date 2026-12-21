/**
 * Chạy một lệnh shell: shell nào, output trả về thế nào, timeout hoặc Esc dừng nó
 * ra sao. Windows dùng PowerShell (pwsh, nếu không thì Windows PowerShell 5.1, máy nào cũng có);
 * nơi khác dùng bash, nếu không thì sh (opencode core/src/shell.ts, codex shell_detect.rs). Lệnh
 * được gửi tới PowerShell dưới dạng -EncodedCommand (UTF-16 base64), nên dấu nháy và văn bản tiếng Việt tới
 * nơi nguyên vẹn, và output console được chuyển sang UTF-8 trước.
 */

import { awkWithPrecision, mathOnlyCommand } from "./math"
import { mkdirSync } from "node:fs"
import path from "node:path"
import type { FileSink } from "bun"

export interface ShellInfo {
  kind: "pwsh" | "powershell" | "bash" | "sh"
  path: string
}

let cached: ShellInfo | undefined
let pythonChecked = false
let pythonCached: string | undefined

/**
 * Lệnh Python thực sự chạy được trên máy này (`python3`, rồi `python`), hoặc undefined.
 * Có trên PATH là chưa đủ: Windows kèm sẵn alias `python3`/`python` chỉ mở Microsoft
 * Store và thoát với 9009/49, nên mỗi ứng viên phải in ra đáp án của một script nhỏ (đo ngày 16/11:
 * 10 trong 33 lệnh dính alias đó). Chỉ kiểm tra một lần mỗi process, chỉ khi một mô tả cần đến.
 * `OPENTRADING_PYTHON` (một tên lệnh, hoặc "none") thay cho việc kiểm tra, dành cho host mà lệnh chạy trong
 * một môi trường khác với chính OT.
 */
export function detectPython(): string | undefined {
  if (pythonChecked) return pythonCached
  pythonChecked = true
  // Một host mà lệnh chạy ở nơi khác (Docker sandbox của một benchmark) cho biết ở đó có gì: một tên
  // lệnh, hoặc "none". Máy mà chính OT chạy có thể khác.
  const told = process.env.OPENTRADING_PYTHON?.trim()
  if (told) return (pythonCached = told === "none" ? undefined : told)
  for (const cmd of ["python3", "python"]) {
    if (!Bun.which(cmd)) continue
    try {
      const run = Bun.spawnSync([cmd, "-c", "print(6*7)"], { stdout: "pipe", stderr: "ignore", stdin: "ignore", timeout: 5_000 })
      if (run.exitCode === 0 && run.stdout.toString().trim() === "42") return (pythonCached = cmd)
    } catch {
      // không chạy được: thử cái tiếp theo
    }
  }
  return undefined
}

export function detectShell(platform: NodeJS.Platform = process.platform): ShellInfo {
  if (cached && platform === process.platform) return cached
  let info: ShellInfo
  if (platform === "win32") {
    const pwsh = Bun.which("pwsh")
    info = pwsh ? { kind: "pwsh", path: pwsh } : { kind: "powershell", path: Bun.which("powershell") ?? "powershell.exe" }
  } else {
    const bash = Bun.which("bash")
    info = bash ? { kind: "bash", path: bash } : { kind: "sh", path: "/bin/sh" }
  }
  if (platform === process.platform) cached = info
  return info
}

/**
 * Wrapper PowerShell. Khi stderr bị redirect, Windows PowerShell ghi lỗi (và
 * tiến trình) dưới dạng CLIXML, nên lệnh chạy trong một script block với error stream được gộp
 * vào stdout và mỗi bản ghi lỗi in thành một dòng "ERROR: …"; tắt hiển thị tiến trình; bảng
 * trở thành văn bản rộng 200 cột. Exit code: của chương trình native cuối cùng, nếu không thì 1 sau khi có lỗi.
 */
function psScript(command: string) {
  return [
    "$ProgressPreference='SilentlyContinue';$ErrorActionPreference='Continue'",
    // Phép tính in ra 1.5, không theo culture của người dùng (vi-VN: 1,5 bị đọc là dấu phân cách hàng nghìn).
    ...(mathOnlyCommand(command, { kind: "powershell" }) ? ["[System.Threading.Thread]::CurrentThread.CurrentCulture=[cultureinfo]::InvariantCulture"] : []),
    "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;$OutputEncoding=[System.Text.Encoding]::UTF8",
    "$__otErr = $false",
    "& {",
    command,
    '} 2>&1 | ForEach-Object { if ($_ -is [System.Management.Automation.ErrorRecord]) { $__otErr = $true; "ERROR: " + $_.ToString() } else { $_ } } | Out-String -Stream -Width 200',
    "if ($LASTEXITCODE) { exit $LASTEXITCODE } elseif ($__otErr) { exit 1 }",
  ].join("\n")
}

export function shellArgs(shell: ShellInfo, command: string): string[] {
  if (shell.kind === "pwsh" || shell.kind === "powershell") {
    const encoded = Buffer.from(psScript(command), "utf16le").toString("base64")
    return [shell.path, "-NoLogo", "-NoProfile", "-NonInteractive", "-EncodedCommand", encoded]
  }
  // printf của awk có thể theo LC_NUMERIC (locale dùng dấu phẩy in ra 1,50): phép tính chạy với locale C,
  // và `print` giữ đủ chữ số của một giá trị.
  return [shell.path, "-c", mathOnlyCommand(command, shell) ? `LC_ALL=C ${awkWithPrecision(command)}` : command]
}

export interface RunResult {
  /** stdout và stderr theo thứ tự đến. */
  output: string
  exitCode: number | null
  timedOut: boolean
  aborted: boolean
  ms: number
  /** Số ký tự bị bỏ ở giữa `output` (giới hạn bộ nhớ). */
  dropped: number
  /** File spill, khi output vượt `spill.after`: mọi ký tự đúng như khi đến, trừ khi `cut`. */
  saved?: { file: string; chars: number; cut: boolean }
}

/** Kill process và mọi thứ nó đã khởi chạy. */
async function killTree(pid: number) {
  if (process.platform === "win32") {
    try {
      await Bun.spawn(["taskkill", "/pid", String(pid), "/T", "/F"], { stdout: "ignore", stderr: "ignore" }).exited
    } catch {
      // đã kết thúc rồi
    }
    return
  }
  try {
    process.kill(-pid, "SIGTERM")
  } catch {
    // không phải trưởng nhóm process hoặc đã kết thúc rồi
  }
  await new Promise((r) => setTimeout(r, 1500))
  try {
    process.kill(-pid, "SIGKILL")
  } catch {
    // đã kết thúc
  }
}

/** Các tên chứa key và token (GOOGLE_GENERATIVE_AI_API_KEY, GITHUB_TOKEN, AWS_SECRET_ACCESS_KEY…). */
const SECRET_ENV = /(API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIALS?)(_|$)|^OPENTRADING_/i

/** Biến môi trường của process cha, đã bỏ các bí mật. */
export function childEnv(env: NodeJS.ProcessEnv): Record<string, string> {
  const out: Record<string, string> = {}
  for (const [k, v] of Object.entries(env)) if (v !== undefined && !SECRET_ENV.test(k)) out[k] = v
  return out
}

/**
 * PATH POSIX không có mục rỗng hay tương đối (`PATH=:/usr/bin`, `.`, `bin`): những mục đó khiến
 * shell tìm trong thư mục làm việc, nên một `ls` hay `awk` trần (vốn chạy không cần hỏi: read-only.ts,
 * math.ts) sẽ chạy một file `ls` của một repo vừa clone. Review của #290.
 */
export function absolutePathOnly(value: string): string {
  return value.split(":").filter((entry) => entry.startsWith("/")).join(":")
}

/** Output thu được bị giới hạn trong bộ nhớ: vượt quá mức này, phần giữa bị bỏ. */
const MEMORY_CAP = 4 * 1024 * 1024
/** Một lệnh chạy mất kiểm soát không được làm đầy ổ đĩa: file spill dừng ở đây. */
export const SPILL_CAP = 64 * 1024 * 1024

/** PATH của process con trên POSIX: chỉ các mục tuyệt đối (Windows PowerShell không bao giờ tìm trong thư mục hiện tại). */
function posixPath(env: Record<string, string>): Record<string, string> {
  if (process.platform === "win32" || env.PATH === undefined) return env
  return { ...env, PATH: absolutePathOnly(env.PATH) }
}

export async function runShell(
  command: string,
  opts: {
    cwd: string
    timeoutMs: number
    signal: AbortSignal
    shell?: ShellInfo
    env?: Record<string, string>
    /** Vượt quá `after` ký tự, stream mọi thứ (từ byte đầu tiên) vào `file`, trước khi giới hạn bộ nhớ cắt phần giữa. */
    spill?: { file: string; after: number }
    /** Biến argv của shell thành argv được spawn (sandbox của hệ điều hành, sandbox.ts). */
    wrap?: (argv: string[]) => string[]
  },
): Promise<RunResult> {
  const shell = opts.shell ?? detectShell()
  const started = Date.now()
  const argv = shellArgs(shell, command)
  const proc = Bun.spawn(opts.wrap ? opts.wrap(argv) : argv, {
    cwd: opts.cwd,
    stdin: "ignore",
    stdout: "pipe",
    stderr: "pipe",
    // Python in tiếng Việt dạng UTF-8 ngay cả trên code page của console Windows. Các key của provider
    // đặt dưới dạng biến môi trường được giữ ngoài process con: `printenv` sẽ đưa chúng vào
    // transcript mà provider của model nhận được.
    env: posixPath({ ...childEnv(process.env), PYTHONIOENCODING: "utf-8", PYTHONUTF8: "1", ...opts.env }),
    windowsHide: true,
    // POSIX: process group riêng, nên timeout cũng kill cả các process con.
    detached: process.platform !== "win32",
  })
  // Nửa đầu của giới hạn được giữ nguyên như khi đến, sau đó là một phần đuôi cuộn: log build dài giữ được
  // phần đầu và phần cuối, và bộ nhớ luôn có giới hạn.
  let head = ""
  let tail = ""
  let dropped = 0
  // File spill mở ra một lần khi output vượt `spill.after` (thấp hơn nhiều so với MEMORY_CAP / 2, nên
  // chưa có gì bị bỏ) với tất cả những gì đã đến, sau đó nhận mọi chunk.
  let total = 0
  let sink: FileSink | undefined
  let spillTried = false
  let saved: RunResult["saved"]
  const spill = (text: string) => {
    if (!saved || saved.cut || !sink) return
    const room = SPILL_CAP - saved.chars
    const part = text.length > room ? text.slice(0, room) : text
    try {
      sink.write(part)
      saved.chars += part.length
      if (part.length < text.length) saved.cut = true
    } catch {
      saved = undefined
    }
  }
  const append = (raw: string) => {
    let text = raw.replace(/\r\n/g, "\n")
    total += text.length
    if (opts.spill && !spillTried && total > opts.spill.after) {
      spillTried = true
      try {
        mkdirSync(path.dirname(opts.spill.file), { recursive: true })
        sink = Bun.file(opts.spill.file).writer()
        saved = { file: opts.spill.file, chars: 0, cut: false }
        spill(head + tail)
      } catch {
        sink = undefined
      }
    }
    spill(text)
    if (head.length < MEMORY_CAP / 2) {
      const room = MEMORY_CAP / 2 - head.length
      head += text.slice(0, room)
      text = text.slice(room)
    }
    tail += text
    if (tail.length > MEMORY_CAP / 2) {
      dropped += tail.length - MEMORY_CAP / 2
      tail = tail.slice(tail.length - MEMORY_CAP / 2)
    }
  }
  const pump = async (stream: ReadableStream<Uint8Array>) => {
    const decoder = new TextDecoder("utf-8")
    const reader = stream.getReader()
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      append(decoder.decode(value, { stream: true }))
    }
    append(decoder.decode())
  }
  let timedOut = false
  let aborted = false
  const stop = (why: "timeout" | "abort") => {
    if (why === "timeout") timedOut = true
    else aborted = true
    void killTree(proc.pid)
  }
  const timer = setTimeout(() => stop("timeout"), opts.timeoutMs)
  const onAbort = () => stop("abort")
  if (opts.signal.aborted) onAbort()
  else opts.signal.addEventListener("abort", onAbort, { once: true })
  try {
    await Promise.all([pump(proc.stdout), pump(proc.stderr), proc.exited])
  } finally {
    clearTimeout(timer)
    opts.signal.removeEventListener("abort", onAbort)
    try {
      await sink?.end()
    } catch {
      saved = undefined
    }
  }
  const output = dropped > 0 ? `${head}\n[... ${dropped} characters dropped from the middle ...]\n${tail}` : head + tail
  // Các chunk được chuẩn hóa khi đến; một \r\n bị tách qua hai chunk được nối lại ở đây.
  return { output: output.replace(/\r\n/g, "\n"), exitCode: proc.exitCode, timedOut, aborted, ms: Date.now() - started, dropped, ...(saved ? { saved } : {}) }
}
