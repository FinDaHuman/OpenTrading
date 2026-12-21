import os from "node:os"
import path from "node:path"
import { dataDir } from "../paths"

/**
 * Một danh sách các đường dẫn mà agent không được tự ý đụng tới, dùng chung cho các file tool,
 * cổng cấp quyền (permission gate) và (sau này) bộ phân loại của auto mode.
 *
 * - Đường dẫn bí mật: đọc một đường dẫn như vậy sẽ gửi nội dung của nó tới LLM provider, nên việc đọc luôn hỏi
 *   người dùng và không rule hay bộ phân loại nào có thể phê duyệt nó (protected paths của Claude Code,
 *   opencode `read: { "*.env": "ask" }`).
 * - Đường dẫn UNC (`\\server\share`): đụng tới một đường dẫn như vậy có thể làm lộ NTLM hash của người dùng cho host đó,
 *   nên không gì đọc nó trước khi người dùng đồng ý.
 * - Các cách viết lạ trên Windows (alternate data stream, `\\?\`, tên thiết bị, dấu chấm ở cuối)
 *   có thể khiến bước kiểm tra đường dẫn và file thật không khớp nhau.
 */

const isWin = (platform: NodeJS.Platform) => platform === "win32"

/** Các hàm đường dẫn của `platform` (quy tắc win32 cũng chạy trên CI Linux). */
export const pathFor = (platform: NodeJS.Platform = process.platform) => (isWin(platform) ? path.win32 : path.posix)

/** So sánh đường dẫn theo cách hệ điều hành làm: không phân biệt hoa thường trên Windows và macOS. */
export function samePathKey(p: string, platform: NodeJS.Platform = process.platform) {
  const normalized = pathFor(platform).resolve(p)
  return isWin(platform) || platform === "darwin" ? normalized.toLowerCase() : normalized
}

/** `child` là `parent` hoặc nằm bên trong nó (cả hai đều tuyệt đối). */
export function isInside(child: string, parent: string, platform: NodeJS.Platform = process.platform) {
  const flavor = pathFor(platform)
  const c = samePathKey(child, platform)
  const p = samePathKey(parent, platform)
  if (c === p) return true
  const rel = flavor.relative(p, c)
  return rel !== "" && !rel.startsWith("..") && !flavor.isAbsolute(rel)
}

/** Các file dưới data dir chứa key và token (auth.json: LLM key; mcp-*: OAuth token, header). */
const DATA_SECRETS = ["auth.json", "mcp-auth.json", "mcp.json"]

/**
 * Các thư mục dưới data dir chứa bản sao file của người dùng: bản sao lưu của `.env` có tên
 * `0001-.env`, nên chỉ dựa vào quy tắc tên sẽ bỏ sót nó (bản sao của /undo). Output shell đã lưu
 * (`tool-output`) vẫn đọc được: đó là phần còn lại của những gì một lệnh đã được phê duyệt in ra.
 */
const DATA_SECRET_DIRS = ["file-history"]

/** Các thư mục dưới home chứa thông tin đăng nhập (toàn bộ cây là bí mật). */
const HOME_SECRET_DIRS = [
  ".ssh",
  ".aws",
  ".azure",
  ".gnupg",
  ".kube",
  ".docker",
  ".config/gcloud",
  ".password-store",
  // Profile trình duyệt: cookie, mật khẩu đã lưu.
  "AppData/Local/Google/Chrome/User Data",
  "AppData/Local/Microsoft/Edge/User Data",
  "AppData/Local/BraveSoftware/Brave-Browser/User Data",
  "AppData/Roaming/Mozilla/Firefox/Profiles",
  "AppData/Roaming/Opera Software",
  "Library/Application Support/Google/Chrome",
  "Library/Application Support/Firefox",
  "Library/Keychains",
  ".config/google-chrome",
  ".config/chromium",
  ".mozilla/firefox",
]

/** Các file đơn lẻ dưới home chứa token. */
const HOME_SECRET_FILES = [".git-credentials", ".netrc", "_netrc", ".npmrc", ".pypirc", ".codex/auth.json", ".claude/.credentials.json", ".claude.json"]

/** Bí mật theo tên, ở bất cứ đâu. */
const SECRET_NAME = /^(\.env|\.env\..+|id_rsa.*|id_dsa.*|id_ecdsa.*|id_ed25519.*|.*\.pem|.*\.key|.*\.p12|.*\.pfx|.*\.kdbx|.*\.keystore|\.htpasswd)$/i
/** File env mẫu chứa placeholder, không phải bí mật. */
const ENV_TEMPLATE = /^\.env\.(example|sample|template|dist)$/i

export interface SafetyEnv {
  home?: string
  data?: string
  platform?: NodeJS.Platform
}

function env(e: SafetyEnv = {}) {
  return { home: e.home ?? os.homedir(), data: e.data ?? dataDir(), platform: e.platform ?? process.platform }
}

/** Lý do `abs` là đường dẫn bí mật, hoặc undefined. `abs` phải là đường dẫn tuyệt đối. */
export function secretReason(abs: string, e?: SafetyEnv): string | undefined {
  const { home, data, platform } = env(e)
  const flavor = pathFor(platform)
  const name = flavor.basename(abs)
  if (SECRET_NAME.test(name) && !ENV_TEMPLATE.test(name)) return `a secret file name (${name})`
  for (const file of DATA_SECRETS) if (samePathKey(abs, platform) === samePathKey(flavor.join(data, file), platform)) return `an OpenTrading key/token file (${file})`
  for (const dir of DATA_SECRET_DIRS) if (isInside(abs, flavor.join(data, dir), platform)) return `OpenTrading's file backups (${dir})`
  for (const dir of HOME_SECRET_DIRS) if (isInside(abs, flavor.join(home, dir), platform)) return `a folder holding login credentials (~/${dir})`
  for (const file of HOME_SECRET_FILES) if (samePathKey(abs, platform) === samePathKey(flavor.join(home, file), platform)) return `a file holding tokens (~/${file})`
  return undefined
}

/**
 * Thư mục mà việc tìm kiếm không được đi vào (glob/grep lặng lẽ bỏ qua): các cây bí mật;
 * còn các file key của data dir thì được `secretReason` bỏ qua từng file một.
 */
export function isSecretDir(abs: string, e?: SafetyEnv): boolean {
  const { home, data, platform } = env(e)
  const flavor = pathFor(platform)
  return HOME_SECRET_DIRS.some((dir) => isInside(abs, flavor.join(home, dir), platform)) || DATA_SECRET_DIRS.some((dir) => isInside(abs, flavor.join(data, dir), platform))
}

/** `\\server\share\…` hoặc `//server/share/…` (không gồm prefix `\\?\` / `\\.\`). */
export function isUncPath(p: string) {
  return /^(\\\\|\/\/)(?![?.][\\/])[^\\/]+[\\/]/.test(p)
}

const DEVICE = /^(con|prn|aux|nul|com[0-9]|lpt[0-9])(\..*)?$/i

/**
 * Các cách viết trên Windows mà bước kiểm tra đường dẫn có thể đọc sai: alternate data stream (`a.txt:secret`),
 * prefix `\\?\` / `\\.\`, tên thiết bị DOS, tên ngắn 8.3 (`PROGRA~1`), dấu chấm hoặc
 * khoảng trắng ở cuối một đoạn. Trả về lý do hoặc undefined. Chỉ có ý nghĩa trên Windows.
 */
export function suspiciousWindowsPath(p: string, platform: NodeJS.Platform = process.platform, opts: { shortNames?: boolean } = {}): string | undefined {
  if (!isWin(platform)) return undefined
  if (/^\\\\[?.]\\/.test(p)) return "a \\\\?\\ or \\\\.\\ prefix"
  const rest = p.replace(/^[a-zA-Z]:/, "")
  if (rest.includes(":")) return "an alternate data stream (a : inside the path)"
  for (const segment of rest.split(/[\\/]+/)) {
    if (!segment || segment === "." || segment === "..") continue
    if (DEVICE.test(segment)) return `a DOS device name (${segment})`
    if (/[. ]$/.test(segment)) return `a path segment ending in a dot or space (${segment})`
    if (opts.shortNames !== false && /~\d/.test(segment)) return `an 8.3 short name (${segment})`
  }
  return undefined
}

/**
 * Đường dẫn của người dùng như khi gõ hoặc kéo thả vào terminal: bỏ dấu ngoặc kép bao quanh, mở rộng `~`,
 * phân giải đường dẫn tương đối theo `base`.
 */
export function resolveUserPath(raw: string, base: string, home = os.homedir()): string {
  let p = raw.trim()
  if (p.length >= 2 && ((p.startsWith('"') && p.endsWith('"')) || (p.startsWith("'") && p.endsWith("'")))) p = p.slice(1, -1)
  if (p === "~") p = home
  else if (p.startsWith("~/") || p.startsWith("~\\")) p = path.join(home, p.slice(2))
  if (p.startsWith("file://")) {
    try {
      p = Bun.fileURLToPath(p)
    } catch {
      // giữ nguyên như khi gõ
    }
  }
  return path.resolve(base, p)
}

/**
 * Việc đọc `abs` có phải hỏi người dùng trước hay không, dưới dạng phạm vi phê duyệt: `unc:` (đường dẫn mạng),
 * `odd:` (cách viết Windows mà bước kiểm tra có thể đọc sai, vd. `auth.json::$DATA`), `secret:` (file
 * key hoặc thư mục thông tin đăng nhập, theo đường dẫn như được đưa ra hoặc theo nơi các symlink của nó trỏ tới).
 * Các bước kiểm tra chuỗi chạy trước: việc phân giải symlink trên đường dẫn UNC đã chính là truy cập mạng.
 */
export function readScope(abs: string, e?: SafetyEnv, real: (p: string) => string = (p) => p): string | undefined {
  const platform = e?.platform ?? process.platform
  if (isUncPath(abs)) return `unc:${abs}`
  // Tên ngắn 8.3 không sao khi đọc (thư mục temp thường là C:\Users\RUNNER~1\…):
  // bước kiểm tra đường dẫn thật bên dưới sẽ thấy tên dài.
  if (suspiciousWindowsPath(abs, platform, { shortNames: false })) return `odd:${abs}`
  if (secretReason(abs, e) || isSecretDir(abs, e)) return `secret:${abs}`
  const resolved = real(abs)
  if (resolved === abs) return undefined
  if (isUncPath(resolved)) return `secret:${abs}`
  // So sánh đường dẫn thật với đường dẫn thật: home và data dir có thể được viết dạng ngắn (C:\Users\RUNNER~1)
  // trong khi một link đã phân giải trả về tên dài.
  const { home, data } = env(e)
  const realEnv: SafetyEnv = { home: real(home), data: real(data), platform }
  if (secretReason(resolved, realEnv) || isSecretDir(resolved, realEnv) || secretReason(resolved, e) || isSecretDir(resolved, e)) return `secret:${abs}`
  return undefined
}

/** Các phạm vi không bao giờ được lưu thành "luôn cho phép" (phê duyệt hỏi theo từng đường dẫn chính xác). */
export const isSensitiveScope = (scope: string | undefined) => !!scope && /^(secret|unc|odd|protected|outside):/.test(scope)

/** Tên file cấu hình shell, git, trình quản lý package hoặc bộ chạy hook: ghi vào một file như vậy là tạo cơ chế tồn tại lâu dài (persistence). */
const PROTECTED_NAME =
  /^(\.bashrc|\.bash_profile|\.bash_login|\.bash_logout|\.bash_aliases|\.profile|\.zshrc|\.zprofile|\.zshenv|\.zlogin|\.zlogout|\.envrc|\.gitconfig|\.gitmodules|\.npmrc|\.yarnrc|\.yarnrc\.yml|bunfig\.toml|\.bunfig\.toml|\.pre-commit-config\.yaml|lefthook\.ya?ml|\.mcp\.json|.*profile\.ps1)$/i
/** Tên thư mục có nội dung chạy code hoặc chứa config của tool, ở bất cứ đâu. */
const PROTECTED_DIR = new Set([".git", ".opentrading", ".vscode", ".idea", ".husky", ".github", ".devcontainer", ".ssh"])
/** Các thư mục dưới home nơi file được khởi chạy khi đăng nhập. */
const AUTOSTART = ["AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup", ".config/autostart", "Library/LaunchAgents"]

/**
 * Lý do việc ghi `abs` cần chính người dùng đồng ý, hoặc undefined: dữ liệu của OpenTrading (config.json
 * chứa các rule cấp quyền; skills/agents chạy như chỉ dẫn), thư mục config của tool,
 * file rc của shell/git/trình quản lý package, tự khởi chạy khi đăng nhập, file key (protected paths của Claude Code).
 * `<data>/workspace` là một workspace bình thường.
 */
export function protectedWriteReason(abs: string, e?: SafetyEnv): string | undefined {
  const { home, data, platform } = env(e)
  const flavor = pathFor(platform)
  const secret = secretReason(abs, e)
  if (secret) return secret
  // Workspace fallback nằm trong data dir (bản thân nó tên là .opentrading): tên thư mục
  // được tính từ workspace trở xuống, không tính phía trên nó.
  const fallback = flavor.join(data, "workspace")
  if (isInside(abs, data, platform) && !isInside(abs, fallback, platform)) return "OpenTrading's data and configuration"
  const name = flavor.basename(abs)
  if (PROTECTED_NAME.test(name)) return `a configuration file (${name})`
  const below = isInside(abs, fallback, platform) ? flavor.relative(fallback, abs) : flavor.normalize(abs)
  const segments = below.split(/[\\/]+/)
  const dir = segments.slice(0, -1).find((s) => PROTECTED_DIR.has(s.toLowerCase()))
  if (dir) return `the configuration folder ${dir}`
  if (AUTOSTART.some((d) => isInside(abs, flavor.join(home, d), platform))) return "a folder that runs at login"
  return undefined
}

/**
 * Một từ trong lệnh shell gọi tên thứ mà write_file sẽ bảo vệ hoặc read_file sẽ
 * hỏi: một tên file key, một tên file config, hoặc một đường dẫn đi qua thư mục được bảo vệ
 * (`.git/hooks/pre-commit`, `.opentrading\config.json`). Dùng cùng các danh sách ở trên, nên shell
 * và các file tool không thể lệch nhau.
 */
export function namesProtected(word: string): string | undefined {
  const parts = word.replace(/^["']|["']$/g, "").split(/[\\/]+/).filter(Boolean)
  const name = parts.at(-1) ?? ""
  if ((SECRET_NAME.test(name) && !ENV_TEMPLATE.test(name)) || PROTECTED_NAME.test(name) || DATA_SECRETS.includes(name.toLowerCase())) return name
  return parts.find((p) => PROTECTED_DIR.has(p.toLowerCase()))
}

export type WriteCheck = { block: string } | { scope: string }

/**
 * Phạm vi phê duyệt cho việc ghi `abs`: `block` (không bao giờ: cách viết Windows lạ, đường dẫn mạng),
 * `protected:` / `outside:` (người dùng quyết định mỗi lần, không gì có thể phê duyệt trước),
 * `scratch:<folder>` (thư mục temp của session: chạy không cần hỏi, trừ khi ở chế độ ‖ read-only), hoặc
 * `edit:<folder>` (một lần ghi bình thường trong workspace; "this session" bao phủ cả thư mục).
 * `real` phân giải symlink; `inWorkspace` là Workspace.contains, `inScratch` là Workspace.inScratch.
 */
export function writeCheck(
  abs: string,
  inWorkspace: (p: string) => boolean,
  e?: SafetyEnv,
  real: (p: string) => string = (p) => p,
  inScratch: (p: string) => boolean = () => false,
): WriteCheck {
  const platform = e?.platform ?? process.platform
  if (isUncPath(abs)) return { block: "no writes to a network path (\\\\server\\share)" }
  const odd = suspiciousWindowsPath(abs, platform, { shortNames: false })
  if (odd) return { block: `unusual path form: ${odd}` }
  const resolved = real(abs)
  // Tên ngắn 8.3 chỉ kiểm tra trên đường dẫn thật (đường dẫn được đưa ra có thể là C:\Users\RUNNER~1\…).
  const oddReal = suspiciousWindowsPath(resolved, platform)
  if (oddReal) return { block: `unusual path form: ${oddReal}` }
  const { home, data } = env(e)
  const realEnv: SafetyEnv = { home: real(home), data: real(data), platform }
  // Đặt trước các tên được bảo vệ (`git init`, một .venv trong thư mục temp là được), sau các file
  // key. Cả hai cách viết đều phải nằm bên trong: một junction trong thư mục có thể trỏ về home.
  if (inScratch(abs) && inScratch(resolved) && !secretReason(abs, e) && !secretReason(resolved, realEnv)) return { scope: `scratch:${pathFor(platform).dirname(abs)}` }
  if (protectedWriteReason(abs, e) || (resolved !== abs && (protectedWriteReason(resolved, e) || protectedWriteReason(resolved, realEnv)))) return { scope: `protected:${abs}` }
  if (!inWorkspace(abs)) return { scope: `outside:${abs}` }
  return { scope: `edit:${pathFor(platform).dirname(abs)}` }
}
