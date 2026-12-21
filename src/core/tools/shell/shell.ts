import { stat } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { z } from "zod"
import type { Workspace } from "../../fs/workspace"
import type { PermissionMode } from "../../permission/mode"
import { LOCAL_SOURCE, type ToolDef } from "../types"
import { commandPrefix, criticalDelete, mentionsSensitive, readOnlyCommand, startsInterpreter } from "./command"
import { computeIntent, mathHint, mathOnlyCommand, rewriteAdvice } from "./math"
import { listingCommand } from "./read-only"
import { isUncPath, readScope } from "../../fs/path-safety"
import { realish } from "../../fs/workspace"
import { detectPython, detectShell, runShell, SPILL_CAP, type ShellInfo } from "./run"
import { probeSandbox, sandboxDescription, sandboxedArgv, type SandboxPlan, type SandboxStatus } from "./sandbox"

/**
 * shell: chạy một lệnh trên máy người dùng (một script Python xử lý file CSV, một
 * công cụ chuyển đổi, git). Mọi lần gọi đều hỏi ở ‖ và ▸ (permission mode), với phạm vi theo từng lần gọi:
 * - `cmd:<prefix>` cho một lệnh đơn: "this session" / "always" bao phủ prefix đó
 *   (`git status …`), và luật như vậy không bao giờ khớp với một lệnh nối chuỗi;
 * - `cmd!<command>` cho mọi trường hợp khác (chuỗi lệnh, pipe, interpreter): chỉ đúng lệnh đó;
 * - `outside:` (thư mục làm việc nằm ngoài workspace) và `protected:` (nhắc tới một file key,
 *   config của OpenTrading, autostart khi đăng nhập): hỏi mỗi lần, không gì phê duyệt trước được.
 * Một lệnh xóa đệ quy gốc ổ đĩa, thư mục home, thư mục hệ thống hoặc gốc workspace không bao giờ chạy.
 * Một lệnh chỉ tính số (math.ts) nhận `math:` và chạy không cần hỏi ở
 * mọi mode, kể cả headless: phép tính số học của model đi qua shell.
 */

export type ShellInput = { command: string; description?: string; timeout_ms?: number; workdir?: string }

/** Phần mở đầu của tool error cho phép tính số học ở dạng ngữ pháp không chấp nhận (eval trace đếm nó). */
export const MATH_NEAR_MISS_PREFIX = "This command is a calculation but not in the arithmetic-only form"

export const DEFAULT_TIMEOUT_MS = 120_000
/** Một lần liệt kê workspace chạy không cần hỏi (read-only.ts), nên nó nhận giới hạn ngắn. */
export const LISTING_TIMEOUT_MS = 20_000
export const MAX_TIMEOUT_MS = 600_000
/** Output vượt quá mức này được đưa vào một file mà model có thể đọc từng trang bằng read_file. */
export const SHELL_OUTPUT_CHARS = 30_000

/** Tool error cho phép tính số học mà ngữ pháp không chấp nhận: lý do, và dạng chạy được không cần hỏi. */
function nearMiss(command: string, shell: ShellInfo, workdir: boolean): string | undefined {
  if (typeof command !== "string") return undefined
  // Dạng đúng ở một thư mục khác: phép tính số học không cần thư mục nào.
  if (workdir && mathOnlyCommand(command, shell)) return `${MATH_NEAR_MISS_PREFIX} because it has a workdir, so it did not run; a calculation needs no folder: call again without workdir and it runs at once, with no approval.`
  const miss = computeIntent(command, shell)
  if (!miss) return undefined
  return [`${MATH_NEAR_MISS_PREFIX}, so it did not run; rewritten in that form it runs at once, with no approval.`, rewriteAdvice(miss, shell), mathHint(shell)].filter(Boolean).join(" ")
}

/** Các file tool mà mô tả shell hướng model dùng thay cho một lệnh. */
const FILE_TOOLS = ["read_file", "glob_files", "grep_files", "write_file", "edit_file"]

/**
 * Cách tính toán trong ▸▸▸ bypass, cho máy này. Python chỉ được nêu tên khi `detectPython` thấy nó chạy:
 * nêu tên nó "nếu máy có" đã đưa model tới alias Windows Store, rồi tới một lệnh lồng
 * `powershell -Command "…$x…"` có các biến bị PowerShell bên ngoài xóa mất (16/11: 22 trong 33 lệnh
 * thất bại, 2.9 → 4.3 request mỗi lượt). PowerShell vốn đã chạy lệnh, nên nó không bao giờ bị bọc thêm lần nữa.
 */
function bypassMath(ps: boolean, python: string | undefined): string {
  const short = ps
    ? "Numbers: write PowerShell expressions directly; arrays and foreach work, e.g. `$p = 48.5, 50.2, 51.8; ($p | Measure-Object -Average).Average`; the command already runs in PowerShell, so never wrap it in another `powershell -Command`."
    : "Numbers: use awk; arrays and loops work, e.g. `awk 'BEGIN{ g = 128.4/112 - 1; printf \"%.15g\\n\", g*100 }'`."
  if (!python) return short
  return `${short} Multi-step calculations or work on a series of numbers can be written in Python: \`${python} -c\`${ps ? "" : " or a heredoc"}.`
}

/**
 * `present`: các tool mà registry đang giữ; mô tả chỉ nêu tên những tool đó (một host giữ
 * shell nhưng bỏ các file tool, như một benchmark runner, không được hướng model tới read_file).
 * Khi không có nó, mọi file tool đều được nêu tên.
 * `mode`: với ▸▸▸ bypass (`--yolo`) không có gì hỏi, nên lệnh chạy đúng như được viết: ngữ pháp
 * số học và gợi ý viết lại cho Python (chúng tồn tại để người dùng khỏi bị hỏi) không áp dụng, và
 * nói rằng chúng áp dụng đã khiến model tránh Python khi xử lý chuỗi số (issue #309). Các mode khác: không đổi.
 */
function describe(shell: ShellInfo, present?: ReadonlySet<string>, mode?: PermissionMode, python: () => string | undefined = detectPython, sandboxNote = ""): string {
  const has = (name: string) => !present || present.has(name)
  const fileTools = FILE_TOOLS.filter(has)
  const ps = shell.kind === "pwsh" || shell.kind === "powershell"
  const notes = ps
    ? shell.kind === "powershell"
      ? "Shell: Windows PowerShell 5.1. There is no && or ||: chain commands with ; or `if ($?) { … }`; read text files with Get-Content -Encoding UTF8; environment variables are $env:NAME; quote paths containing spaces."
      : "Shell: PowerShell 7 (pwsh). Chain commands with ; or &&; environment variables are $env:NAME; quote paths containing spaces."
    : `Shell: ${shell.kind}. Chain commands with && ; quote paths containing spaces.`
  return (
    "Runs one shell command on the user's machine, in the workspace by default; returns the output (stdout and stderr) and the exit code. " +
    `${notes} ` +
    sandboxNote +
    "Use it to run programs: scripts that read data files or draw charts to a file, format conversion, installing libraries the user agreed to. " +
    (fileTools.length > 0
      ? `Not for reading, finding or editing files (use ${fileTools.join(", ")}), and not for commands that wait for keyboard input or run forever (servers). `
      : "Not for commands that wait for keyboard input or run forever (servers). ") +
    (mode === "bypass"
      ? `Commands run immediately as written; nobody approves them. ${bypassMath(ps, python())} Keep all digits in intermediate steps; round only the final result. Write a short description of what the command does. Default timeout`
      : `${mathHint(shell)} ` +
        `Listing workspace directories (ls, dir, pwd) also runs at once. Any other command needs the user's approval; write a short description so the user knows what it does. Default timeout`) +
    ` ${DEFAULT_TIMEOUT_MS / 1000}s, max ${MAX_TIMEOUT_MS / 1000}s; long output is saved to a file${has("read_file") ? " to read on with read_file" : ""}.`
  )
}

export function shellTool(
  workspace: Workspace,
  opts: {
    shell?: ShellInfo
    python?: () => string | undefined
    /** Sandbox hệ điều hành (sandbox.ts): bật cho cả session (`--sandbox` hoặc config `shell.sandbox`). */
    sandbox?: boolean
    /** Thay cho lần chạy thử (test). */
    sandboxStatus?: () => SandboxStatus
  } = {},
): ToolDef<ShellInput> {
  const shell = opts.shell ?? detectShell()
  const sandboxStatus = opts.sandboxStatus ?? probeSandbox
  /**
   * Ghi được: các thư mục workspace và thư mục temp (scratchpad của session nằm trong đó).
   * Chỉ đọc ở lớp trên: thư mục dữ liệu của OpenTrading (config, session, memory), nên một lệnh
   * không bao giờ tắt được sandbox hay viết lại permission rule, dù workspace được mở ở đâu.
   */
  const plan = (): SandboxPlan => ({
    writable: [...workspace.roots(), os.tmpdir(), ...(process.env.OPENTRADING_TMPDIR ? [process.env.OPENTRADING_TMPDIR] : []), ...(workspace.scratch?.dir() ? [workspace.scratch.dir()!] : [])],
    readOnly: workspace.env().data ? [workspace.env().data!] : [],
  })
  const python = opts.python ?? detectPython
  const cwdOf = (input: ShellInput) => (input.workdir ? workspace.resolve(input.workdir) : workspace.primary)
  // Thư mục làm việc trên mạng (\\host\share, hoặc //host/share trên Windows): bị từ chối chỉ dựa trên chuỗi. Phân giải nó
  // (realpath trong workspace.contains) hoặc stat nó đã là lần tra cứu SMB có thể làm lộ hash NTLM.
  const networkDir = (input: ShellInput) => {
    const raw = input.workdir
    if (typeof raw !== "string" || !raw) return undefined
    const abs = cwdOf(input)
    const windows = process.platform === "win32"
    // Cả `\\?\UNC\host\share` và `\\.\…` nữa: isUncPath cố ý bỏ qua các prefix đó.
    const device = (p: string) => /^[\\/]{2}[?.][\\/]/.test(p)
    return [raw, abs].find((p) => device(p) || (isUncPath(p) && (windows || p.startsWith("\\\\"))))
  }
  // Cùng câu trả lời mà read_file đưa ra cho một đường dẫn: nằm trong workspace hoặc thư mục temp, và không
  // phải file key, đường dẫn mạng hay cách viết Windows lạ, đã đi theo symlink và junction.
  // readScope trước: các kiểm tra chuỗi của nó từ chối đường dẫn mạng trước khi có gì phân giải nó.
  const readable = (abs: string) => readScope(abs, workspace.env(), realish) === undefined && (workspace.contains(abs) || workspace.inScratch(abs))
  const lists = (command: string, cwd: string) => listingCommand(command, { shell, readable, resolve: (raw) => path.resolve(cwd, raw) })
  const critical = (input: ShellInput) => criticalDelete(input.command, { roots: [os.homedir(), ...workspace.roots()] })
  const def: ToolDef<ShellInput> = {
    name: "shell",
    description: describe(shell),
    descriptionFor: (present, mode) => describe(shell, present, mode, python, (opts.sandbox && sandboxDescription(true, sandboxStatus())) || ""),
    input: z.object({
      command: z.string().min(1).describe("Command to run"),
      description: z.string().max(200).optional().describe("What this command does, 5–10 Vietnamese words shown to the user, e.g.: Vẽ biểu đồ giá FPT ra file PNG"),
      timeout_ms: z.number().int().min(1000).max(MAX_TIMEOUT_MS).optional().describe(`Maximum time (ms, default ${DEFAULT_TIMEOUT_MS})`),
      workdir: z.string().optional().describe("Working directory (default: the workspace)"),
    }),
    readOnly: false,
    effect: "shell",
    approvalGroup: "shell",
    // Luôn được khai báo: phép tính số học của model đi qua nó (không cần request tool_search trước).
    source: LOCAL_SOURCE,
    // Tool tự giữ thời gian: timeout kill toàn bộ cây process, không chỉ việc chờ.
    timeoutMs: MAX_TIMEOUT_MS + 15_000,
    maxOutputChars: SHELL_OUTPUT_CHARS + 2_000,
    blockFor: (input) => {
      const network = networkDir(input)
      if (network) return `workdir ${network} is a network path: commands do not run there. Copy the data into the workspace and run it there`
      const why = critical(input)
      return why ? `${why}. Delete exactly the subfolder you mean, by its specific path` : undefined
    },
    askFor: (input) => {
      const { command } = input as ShellInput
      if (typeof command !== "string") return undefined
      // Chỉ số học, trong workspace: chạy ở mọi mode (permission/index.ts `math:`).
      if (!(input as ShellInput).workdir && mathOnlyCommand(command, shell)) return `math:${command.trim()}`
      // Trước khi có gì phân giải thư mục (cổng hỏi askFor trước khi blockFor từ chối).
      const network = networkDir(input as ShellInput)
      if (network) return `outside:${network}`
      const cwd = cwdOf(input as ShellInput)
      // Thư mục temp của session là nơi phù hợp để chạy script; lệnh vẫn phải hỏi.
      if (!workspace.contains(cwd) && !workspace.inScratch(cwd)) return `outside:${cwd}`
      if (mentionsSensitive(command)) return `protected:${command.trim()}`
      // Liệt kê một thư mục của workspace và không gì khác (read-only.ts): mọi mode, giống `math:`.
      if (lists(command, cwd)) return `read:${command.trim()}`
      const prefix = commandPrefix(command)
      return prefix && !startsInterpreter(command) ? `cmd:${prefix}` : `cmd!${command.trim()}`
    },
    subject: (input) => input.command,
    // ▸▸: một lệnh chỉ liệt kê hoặc in state không cần request tới classifier.
    autoSafe: async (input) => typeof input.command === "string" && readOnlyCommand(input.command),
    // Phép tính số học ở dạng ngữ pháp không chấp nhận: nói dạng đúng (một tool error mà model
    // sửa được) thay vì hỏi, hoặc thay vì một lần từ chối bảo nó dừng lại. Chỉ ở nơi lần gọi lẽ ra
    // phải hỏi: một lệnh người dùng đã cho phép (một rule, ▸▸▸) chạy đúng như được viết.
    rewrite: (input) => nearMiss(input.command, shell, !!input.workdir),
    async validate(input) {
      const cwd = cwdOf(input)
      try {
        if (!(await stat(cwd)).isDirectory()) return `${cwd} is not a directory.`
      } catch {
        return `No directory ${cwd}.`
      }
      return undefined
    },
    async preview(input) {
      const lines = input.command.split(/\r?\n/).map((text) => ({ kind: " " as const, text }))
      const note = input.description ? [{ kind: "…" as const, text: "" }, { kind: " " as const, text: `# ${input.description}` }] : []
      return { title: `trong ${cwdOf(input)} · tối đa ${Math.round((input.timeout_ms ?? DEFAULT_TIMEOUT_MS) / 1000)}s`, diff: [...lines, ...note] }
    },
    summarize: (input) => `shell ${input.description ? `${input.description} · ` : ""}${input.command.replace(/\s+/g, " ")}`,
    async execute(input, ctx) {
      const cwd = cwdOf(input)
      // Một lần liệt kê chạy không cần hỏi nhận giới hạn ngắn: nó không bao giờ cần dài, và không ai đã phê duyệt nó.
      const timeoutMs = lists(input.command, cwd) ? LISTING_TIMEOUT_MS : Math.min(MAX_TIMEOUT_MS, input.timeout_ms ?? DEFAULT_TIMEOUT_MS)
      // Output dài được đưa vào file này khi đang stream, trước khi giới hạn bộ nhớ bỏ phần giữa.
      const file = path.join(workspace.env().data!, "tool-output", `${ctx.callId.replace(/[^\w-]/g, "_")}.txt`)
      let wrap: ((argv: string[]) => string[]) | undefined
      if (opts.sandbox) {
        const sandbox = sandboxStatus()
        const sandboxPlan = plan()
        // Thất bại theo hướng đóng: lỗi được ném ra trước khi có gì được spawn.
        const probe = sandboxedArgv(sandbox, sandboxPlan, [], cwd)
        if (!Array.isArray(probe)) throw new Error(probe.error)
        wrap = (argv) => sandboxedArgv(sandbox, sandboxPlan, argv, cwd) as string[]
      }
      const result = await runShell(input.command, { cwd, timeoutMs, signal: ctx.signal, shell, spill: { file, after: SHELL_OUTPUT_CHARS }, wrap })
      const status = result.timedOut
        ? `stopped after ${Math.round(timeoutMs / 1000)}s (child processes killed too); raise timeout_ms for longer commands; commands waiting for input cannot run`
        : result.aborted
          ? "cancelled"
          : `exit code ${result.exitCode ?? "?"}`
      const meta = `[${status} · ${(result.ms / 1000).toFixed(1)}s · ${cwd}]`
      const output = result.output.trimEnd()
      if (output.length <= SHELL_OUTPUT_CHARS && !result.dropped) return `${meta}\n${output || "(no output)"}`
      // Output dài: nằm trong file đúng như khi đến, phần đầu và phần đuôi ở đây (wrap.ts cắt phần giữa).
      const saved = result.saved
      const where = !saved
        ? `could not be saved to a file${result.dropped ? `; the middle (${result.dropped} characters) is lost` : ""}`
        : saved.cut
          ? `file ${saved.file} keeps only the first ${saved.chars} characters (limit ${SPILL_CAP / 1024 / 1024} MB), the rest was not saved; read it with read_file and offset or search it with grep_files`
          : `the full output (${saved.chars} characters) is in ${saved.file}; read on with read_file and offset or search it with grep_files`
      return `${meta}\n(Long output${result.dropped ? "" : ` of ${output.length} characters`}; ${where}.)\n${output}`
    },
  }
  return { ...def, readOnlyVariant: mathShellTool(def, shell) }
}

/**
 * shell cho các agent bị giới hạn ở tool chỉ đọc (subagent `@chi-doc`, ultradesk): chỉ
 * số học (math.ts), trong workspace. Mọi thứ khác bị từ chối ngay, không bao giờ đưa tới người dùng.
 */
function mathShellTool(full: ToolDef<ShellInput>, shell: ShellInfo): ToolDef<ShellInput> {
  // Một tool error, không phải permission denial: model nên retry dưới dạng số học, không dừng lại.
  const refusal = `This command is not pure arithmetic, so it did not run (this agent uses the shell only to compute numbers). Rewrite it as a numeric expression. ${mathHint(shell)}`
  return {
    name: "shell",
    description:
      "Calculator: runs one command made only of arithmetic and returns the result. " +
      "Use when: you need a figure computed from figures you have (ratios, % change, CAGR, P/E, unit conversion); put several operations in one command. " +
      `Do not use for: running programs, reading or writing files (refused). ${mathHint(shell)}`,
    input: z.object({
      command: z.string().min(1).describe("Expression to compute"),
      description: z.string().max(200).optional().describe("What this calculation is for, 5–10 Vietnamese words"),
    }),
    readOnly: true,
    source: LOCAL_SOURCE,
    timeoutMs: 30_000,
    maxOutputChars: 4_000,
    // Phép tính số học đi qua cổng dưới dạng `math:` (luật deny/ask áp dụng); mọi thứ khác không bao giờ
    // tới được người dùng: execute từ chối nó.
    askFor: (input) => {
      const { command } = input as ShellInput
      return typeof command === "string" && mathOnlyCommand(command, shell) ? `math:${command.trim()}` : undefined
    },
    subject: (input) => input.command,
    summarize: full.summarize,
    async execute(input, ctx) {
      // Cả khi không có cổng (test, script): không bao giờ chạy gì ngoài số học.
      if (!mathOnlyCommand(input.command, shell)) throw new Error(nearMiss(input.command, shell, false) ?? refusal)
      return full.execute({ command: input.command, ...(input.description ? { description: input.description } : {}), timeout_ms: 20_000 }, ctx)
    },
  }
}

/**
 * Một chương trình gọi (`--profile machine`) không có ai phê duyệt gì: shell trở thành
 * máy tính của các agent chỉ đọc (chỉ số học, mô tả ngắn). Mọi lệnh khác vốn đã bị
 * từ chối; mô tả dài hơn của nó chỉ tốn input token. Trả về cách khôi phục lại.
 */
export function useCalculatorShell(registry: { get(name: string): ToolDef | undefined; register(def: ToolDef): void }): () => void {
  const full = registry.get("shell")
  if (!full?.readOnlyVariant) return () => {}
  registry.register(full.readOnlyVariant)
  return () => registry.register(full)
}
