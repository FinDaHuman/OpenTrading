import { namesProtected } from "../../fs/path-safety"

/**
 * Những gì cổng quyền cần biết về một lệnh shell trước khi chạy, chỉ bằng phân tích
 * chuỗi (cố gắng hết mức — không có parser shell; kế hoạch dựa vào người dùng, và sau này là
 * bộ phân loại, cho mọi thứ phần này không bắt được):
 * - nó có phải một lệnh đơn giản không (không nối lệnh, pipe, chuyển hướng, thay thế lệnh), để một
 *   quy tắc "luôn cho phép `git status …`" không bao giờ khớp với `git status; Remove-Item …`;
 * - tiền tố của nó cho các quy tắc như vậy (opencode permission/arity.ts);
 * - nó có khởi động một trình thông dịch không (`python x.py`, `node -e`) — không bao giờ đề xuất "luôn cho phép";
 * - lệnh xóa đệ quy nhắm vào gốc ổ đĩa, thư mục home, thư mục hệ thống hoặc gốc workspace
 *   ("critical paths" của Claude Code; codex is_dangerous_command.rs) — không bao giờ chạy;
 * - nó có nhắc tên một file khóa bí mật hoặc config riêng của OpenTrading không (lần nào cũng hỏi).
 */

/** Các ký tự dùng để nối lệnh, pipe, chuyển hướng hoặc thay thế: lệnh có chúng không phải lệnh "đơn giản". */
const COMPOUND = /[;&|<>`\n\r]|\$\(|@\(|\$\{/

export function isSimpleCommand(command: string) {
  return command.trim() !== "" && !COMPOUND.test(command)
}

/** Các từ của một lệnh đơn giản, đã bỏ dấu nháy (đủ dùng cho tiền tố và đối tượng lệnh). */
export function words(command: string): string[] {
  const out: string[] = []
  for (const m of command.matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)) out.push(m[1] ?? m[2] ?? m[3]!)
  return out
}

/** Số từ tạo nên danh tính của một lệnh (git status, npm run build). Mặc định 1. */
const ARITY: Record<string, number> = {
  git: 2,
  npm: 2,
  "npm run": 3,
  pnpm: 2,
  "pnpm run": 3,
  yarn: 2,
  "yarn run": 3,
  bun: 2,
  "bun run": 3,
  pip: 2,
  pip3: 2,
  uv: 2,
  "uv pip": 3,
  conda: 2,
  docker: 2,
  "docker compose": 3,
  gh: 3,
  kubectl: 2,
  cargo: 2,
  go: 2,
  dotnet: 2,
  winget: 2,
  choco: 2,
}

/** Các chương trình chạy mã tùy ý từ đối số của chúng: không có quy tắc "luôn cho phép" cho chúng. */
const INTERPRETERS = new Set([
  "python", "python3", "python2", "py", "node", "deno", "bun", "bunx", "npx", "tsx", "ts-node", "ruby", "perl", "php", "lua", "rscript",
  "bash", "sh", "zsh", "fish", "pwsh", "powershell", "cmd", "wsl", "env", "sudo", "su", "runas", "xargs", "eval", "exec", "ssh",
  "iex", "invoke-expression", "invoke-command", "icm", "start-process", "saps", "start", "start-job", "add-type", "new-object",
  "uv", "uvx", "pipx", "conda",
])

const bare = (w: string) => w.toLowerCase().replace(/\.(exe|cmd|bat|ps1)$/, "").replace(/^.*[\\/]/, "")

/**
 * Các lệnh thay đổi hoặc xóa file, tiến trình, thiết lập hoặc state từ xa: phê duyệt một lệnh
 * chỉ áp dụng cho đúng lệnh đó, không bao giờ cho tiền tố của nó (`Remove-Item x` không được phê duyệt
 * `Remove-Item -Recurse D:\BCTC`; `Set-Content` ghi mà không sao lưu hay kiểm tra vùng được bảo vệ).
 */
const MUTATING = new Set([
  "rm", "rmdir", "rd", "del", "erase", "remove-item", "ri", "mv", "move", "move-item", "mi", "cp", "copy", "copy-item", "cpi", "xcopy", "robocopy",
  "ren", "rename", "rename-item", "rni", "set-content", "sc", "add-content", "ac", "out-file", "clear-content", "clc", "new-item", "ni", "tee", "tee-object",
  "truncate", "dd", "sed", "chmod", "chown", "icacls", "takeown", "attrib", "set-acl", "set-itemproperty", "sp", "new-itemproperty", "remove-itemproperty",
  "reg", "setx", "stop-process", "kill", "taskkill", "pkill", "killall", "shutdown", "restart-computer", "stop-computer", "format", "format-volume", "diskpart",
  "set-executionpolicy", "curl", "wget", "invoke-webrequest", "iwr", "invoke-restmethod", "irm", "scp", "rsync", "ftp", "mklink", "new-psdrive",
])

/** Các từ thứ hai khiến một lệnh git / trình quản lý package thay đổi gì đó. */
const MUTATING_SUB: Record<string, Set<string>> = {
  git: new Set(["push", "reset", "clean", "checkout", "switch", "restore", "rebase", "merge", "commit", "rm", "mv", "am", "apply", "cherry-pick", "revert", "stash", "tag", "branch", "remote", "config", "submodule", "gc", "prune", "filter-branch", "update-ref", "pull", "fetch", "clone", "init", "worktree"]),
  npm: new Set(["install", "i", "add", "uninstall", "remove", "rm", "update", "publish", "ci", "link", "exec", "run", "init"]),
  pnpm: new Set(["install", "i", "add", "remove", "update", "publish", "exec", "run", "dlx"]),
  yarn: new Set(["install", "add", "remove", "upgrade", "publish", "run", "dlx"]),
  pip: new Set(["install", "uninstall", "download"]),
  pip3: new Set(["install", "uninstall", "download"]),
  winget: new Set(["install", "uninstall", "upgrade", "import"]),
  choco: new Set(["install", "uninstall", "upgrade"]),
  docker: new Set(["run", "rm", "rmi", "stop", "kill", "exec", "build", "push", "pull", "compose", "system", "volume", "network"]),
  gh: new Set(["pr", "issue", "release", "repo", "api", "gist", "workflow", "secret", "auth"]),
  kubectl: new Set(["apply", "delete", "create", "edit", "patch", "scale", "exec", "drain", "replace", "rollout"]),
}

/**
 * `git status` cho `git status -s`: tiền tố mà một phê duyệt theo session / "luôn cho phép" có thể bao phủ.
 * Undefined (chỉ đúng lệnh đó) khi lệnh không đơn giản, có thay đổi gì đó, hoặc đặt
 * một tùy chọn bên trong tiền tố (`git -c core.hooksPath=x status` chạy mã thông qua config).
 */
export function commandPrefix(command: string): string | undefined {
  if (!isSimpleCommand(command)) return undefined
  const w = words(command)
  if (w.length === 0) return undefined
  const first = bare(w[0]!)
  if (MUTATING.has(first) || MUTATING_SUB[first]?.has((w[1] ?? "").toLowerCase())) return undefined
  const two = w[1] ? `${first} ${w[1].toLowerCase()}` : first
  const n = ARITY[two] ?? ARITY[first] ?? 1
  const rest = w.slice(1, n).map((x) => x.toLowerCase())
  if (rest.some((x) => x.startsWith("-") || x.startsWith("/"))) return undefined
  return [first, ...rest].join(" ")
}

/** Các chương trình chỉ liệt kê hoặc in state, bất kể đối số (các ngoại lệ được kiểm tra bên dưới). */
const LISTERS = new Set(["ls", "dir", "gci", "get-childitem", "pwd", "get-location", "where", "which", "get-command", "gcm", "whoami", "hostname", "get-process", "gps", "ps", "tasklist"])
/** Các từ thứ hai khiến những chương trình này chỉ đọc. */
const READ_SUB: Record<string, Set<string>> = {
  git: new Set(["status", "log", "diff", "show", "blame", "rev-parse", "ls-files", "shortlog", "describe"]),
  pip: new Set(["list", "show", "freeze"]),
  pip3: new Set(["list", "show", "freeze"]),
  conda: new Set(["list", "info"]),
  npm: new Set(["ls", "list"]),
}
/** Các chương trình mà `--version` chỉ là thao tác đọc đơn thuần. */
const VERSIONED = new Set(["python", "python3", "py", "node", "bun", "deno", "npm", "pnpm", "yarn", "pip", "pip3", "uv", "conda", "git", "dotnet", "java", "go", "cargo", "rustc", "gh"])
/**
 * Các đối số biến một thao tác đọc thành thứ khác: git ghi file hoặc chạy một chương trình
 * đã cấu hình (`--output`, `--ext-diff`, `--textconv`), một ổ provider của PowerShell không phải
 * ổ đĩa (`env:` in ra API key, `HKLM:` in registry).
 */
const NOT_READ = /^(--output|--ext-diff|--textconv|-o$)|^[a-z]{2,}:/i

/**
 * Một lệnh đơn giản chỉ liệt kê hoặc in state (git status, dir, pip list, python
 * --version): auto mode ▸▸ chạy nó mà không hỏi bộ phân loại, giống các lệnh shell chỉ đọc
 * của Claude Code. Bất cứ lệnh nào có nối lệnh, chuyển hướng, nhắc tên file khóa bí mật hoặc đọc
 * nội dung file đều không thuộc loại này.
 */
export function readOnlyCommand(command: string): boolean {
  if (!isSimpleCommand(command) || mentionsSensitive(command)) return false
  const w = words(command)
  if (w.length === 0) return false
  const first = bare(w[0]!)
  const rest = w.slice(1)
  if (rest.some((a) => NOT_READ.test(a))) return false
  if (LISTERS.has(first)) return true
  if (READ_SUB[first]?.has((rest[0] ?? "").toLowerCase())) return true
  return VERSIONED.has(first) && rest.length === 1 && /^(--version|-V|version)$/.test(rest[0]!)
}

/** Lệnh khởi động một trình thông dịch hoặc một wrapper chạy các lệnh khác. */
export function startsInterpreter(command: string) {
  const w = words(command.trim().replace(/^&\s*/, ""))
  return w.length > 0 && INTERPRETERS.has(bare(w[0]!))
}

/** Tách thành các lệnh mà shell sẽ chạy (theo ; && || | và dấu xuống dòng). */
export function segments(command: string): string[] {
  return command
    .split(/\r?\n|;|&&|\|\||\|/)
    .map((s) => s.trim())
    .filter(Boolean)
}

const RECURSIVE_DELETE = /^(?:sudo\s+)?(?:rm|rmdir|rd|del|erase|remove-item|ri)\b/i

/** Các flag khiến lệnh xóa thành đệ quy: rm -r/-R/-rf, rd /s, del /s, Remove-Item -Recurse (bất kỳ tiền tố nào của nó). */
function recursive(w: string[]) {
  return w.slice(1).some((a) => /^-[a-z]*r[a-z]*$/i.test(a) || /^--recursive$/i.test(a) || /^\/s$/i.test(a) || /^-rec(u(r(s(e)?)?)?)?$/i.test(a))
}

export interface CriticalEnv {
  /** Các thư mục mà mất đi thì không khôi phục được: home, các gốc workspace. */
  roots: string[]
  platform?: NodeJS.Platform
}

/** Đối tượng lệnh là gốc hệ thống file, một ổ đĩa, home, một thư mục cấp cao nhất, một gốc workspace hoặc tất cả. */
function criticalTarget(raw: string, env: CriticalEnv): boolean {
  const t = raw.replace(/^["']|["']$/g, "").replace(/[\\/]+\*?$/, "").replace(/\*$/, "")
  if (t === "" || t === "*" || t === "." || t === ".." || t === "~" || t === "/") return true
  if (/^(\$home|\$env:userprofile|\$env:homedrive|%userprofile%|%homedrive%|\$\{?home\}?|~[\\/]?)$/i.test(t)) return true
  if (/^[a-z]:$/i.test(t)) return true // C:  C:\  C:\*
  // Con trực tiếp của một gốc: C:\Windows, C:\Users, /usr, /home…
  if (/^([a-z]:)?[\\/][^\\/]+$/i.test(t)) return true
  const norm = (p: string) => p.replace(/[\\/]+$/, "").replace(/\\/g, "/").toLowerCase()
  return env.roots.some((root) => norm(root) === norm(t))
}

/** Lý do lệnh này không bao giờ được chạy, hoặc undefined. */
export function criticalDelete(command: string, env: CriticalEnv): string | undefined {
  for (const raw of segments(command)) {
    // `cmd /c rd /s …`, `& rm -rf …`: xem xét lệnh được bọc bên trong.
    const segment = raw.replace(/^(&\s*|cmd(\.exe)?\s+\/[ck]\s+)+/i, "")
    if (!RECURSIVE_DELETE.test(segment)) continue
    const w = words(segment)
    // Remove-Item tự coi một dấu * đứng riêng hoặc đường dẫn kết thúc bằng \* là đủ đệ quy.
    const isRemoveItem = /^(remove-item|ri)$/i.test(w[0] ?? "")
    const targets = w.slice(1).filter((a) => !a.startsWith("-") && !/^\/[a-z]$/i.test(a))
    if (!recursive(w) && !isRemoveItem) continue
    const hit = targets.find((t) => criticalTarget(t, env))
    if (hit) return `a recursive delete aimed at "${hit}" (a root folder, drive, home, system folder or the workspace root)`
  }
  return undefined
}

/** Tên các file khóa bí mật, dữ liệu riêng của OpenTrading và mục tự khởi động khi đăng nhập, ở bất cứ đâu chúng xuất hiện trong lệnh. */
const SENSITIVE =
  /(auth\.json|mcp-auth\.json|\.opentrading\b|[\\/]\.ssh\b|^\.ssh\b|\s\.ssh\b|\.aws[\\/]|\.git-credentials|\.netrc|id_rsa|id_ed25519|\.pem\b|(^|[\s\\/"'])\.env(\.[a-z]+)?\b|\$profile\b|start menu[\\/]programs[\\/]startup|currentversion[\\/]run|crontab|\.bashrc|\.zshrc|\.profile\b|launchagents|user data[\\/]default|register-scheduledtask|schtasks|new-service|set-mppreference|executionpolicy\s+bypass)/i

/** Tên nhạy cảm mà lệnh nhắc tới, hoặc undefined: theo mẫu ở trên, rồi so từng từ với các danh sách của path-safety. */
export function mentionsSensitive(command: string): string | undefined {
  const hit = command.match(SENSITIVE)?.[0]?.trim()
  if (hit) return hit
  for (const segment of segments(command)) for (const w of words(segment)) {
    const name = namesProtected(w)
    if (name) return name
  }
  return undefined
}
