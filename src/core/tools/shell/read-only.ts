import type { ShellInfo } from "./run"

/**
 * Một lệnh shell chỉ liệt kê một thư mục của workspace, theo một dạng chính xác (không phải bộ lọc
 * ký tự nguy hiểm): lệnh như vậy chạy không cần hỏi ở mọi permission mode, kể cả ‖
 * read-only, `ot -p` và eval, giống như các lệnh chỉ số học của math.ts.
 *
 * Đây là một cam kết khác với `readOnlyCommand` (command.ts), vốn chỉ tiết kiệm một
 * request tới classifier cho người dùng đã chọn ▸▸ auto. Ở đây không ai được hỏi cả, nên tập hợp
 * nhỏ và mọi phần đều được nêu rõ:
 * - `pwd` (và `Get-Location`, `gl` của PowerShell) không có đối số;
 * - `ls` trên shell POSIX; `ls`, `dir`, `gci`, `Get-ChildItem` trên PowerShell, với các flag trong danh sách
 *   và đường dẫn thường.
 *
 * Những gì giữ cho nó chỉ là liệt kê (mỗi điều có một test trong test/shell-listing.test.ts):
 * - Một lệnh duy nhất: không `;`, `&`, `|`, redirect, xuống dòng, substitution.
 * - Không gì mà shell mở rộng: không `$`, backtick, `~`, `%VAR%`, glob (`* ? [ ]`), ngoặc nhọn, và không
 *   nháy đơn (bash và PowerShell bất đồng về những gì giữ nguyên nghĩa đen bên trong nháy kia).
 * - Mọi đường dẫn, theo cách shell sẽ phân giải, đều nằm trong workspace hoặc thư mục temp của session,
 *   đã đi theo symlink và junction, và không phải file key hay thư mục credential: cùng
 *   câu trả lời mà `read_file` đưa ra. Đường dẫn mạng bị từ chối: liệt kê `\\host\share` sẽ đăng nhập
 *   vào host đó.
 * - Dấu hai chấm chỉ ở ký tự ổ đĩa (`C:\…`): trong PowerShell, `dir env:` liệt kê biến môi trường và `dir HKLM:`
 *   liệt kê registry.
 * - Chỉ các flag trong danh sách: một flag lạ sẽ phải hỏi, đệ quy cũng vậy (`-R`, `-Recurse`).
 *
 * git, pip, npm và `--version` cố ý không có ở đây: chúng chạy các chương trình mà file trong
 * thư mục có thể cấu hình (`core.fsmonitor`, `gpg.program`, npm script).
 */

export interface ListingEnv {
  shell: Pick<ShellInfo, "kind">
  /** Đường dẫn tuyệt đối mà shell sẽ dùng cho thứ đã gõ (tương đối với thư mục lệnh chạy trong đó). */
  resolve(raw: string): string
  /** Đọc đường dẫn này không cần phê duyệt: nằm trong workspace hoặc scratch, không phải bí mật, không phải đường dẫn mạng hay đường dẫn lạ. */
  readable(abs: string): boolean
  /** Hệ điều hành mà shell chạy trên đó (mặc định là của process này). */
  platform?: NodeJS.Platform
}

export const LISTING_MAX_CHARS = 1000
const MAX_PATHS = 8

/** Chữ cái và chữ số của mọi hệ chữ, và vài ký hiệu tạo nên một đường dẫn thường hoặc một flag. */
const WORD = /^[\p{L}\p{N}._\-\\/:=~]+$/u
/**
 * Dấu ngã chỉ bên trong tên ngắn 8.3 của Windows (`RUNNER~1`, thư mục temp của nhiều máy):
 * sau một chữ cái hoặc chữ số và trước một chữ số. Cả hai shell mở rộng nó ở đầu một từ, và
 * bash còn mở rộng sau `=` hoặc `:`; không shell nào mở rộng ở vị trí đó.
 */
const HOME_TILDE = /(?<![\p{L}\p{N}])~|~(?!\d)/u
/** Bên trong nháy kép, đường dẫn còn có thể chứa khoảng trắng, dấu phẩy và ngoặc (`Program Files (x86)`). */
const QUOTED = /^[\p{L}\p{N}._\-\\/: ,()+@~]+$/u

/** Các từ của lệnh, hoặc undefined khi có bất cứ gì nằm ngoài hai dạng trên. */
function words(text: string): { text: string; quoted: boolean }[] | undefined {
  const out: { text: string; quoted: boolean }[] = []
  let i = 0
  while (i < text.length) {
    const c = text[i]!
    if (c === " " || c === "\t") {
      i++
      continue
    }
    if (c === '"') {
      const end = text.indexOf('"', i + 1)
      if (end < 0) return undefined
      const inner = text.slice(i + 1, end)
      // Một từ trong nháy kết thúc ở khoảng trắng hoặc cuối chuỗi: `"a"b` và `a"b"` được shell nối lại.
      if (inner === "" || !QUOTED.test(inner) || HOME_TILDE.test(inner) || (end + 1 < text.length && !/[ \t]/.test(text[end + 1]!))) return undefined
      out.push({ text: inner, quoted: true })
      i = end + 1
      continue
    }
    const end = text.slice(i).search(/[ \t]/)
    const word = end < 0 ? text.slice(i) : text.slice(i, i + end)
    if (!WORD.test(word) || HOME_TILDE.test(word)) return undefined
    out.push({ text: word, quoted: false })
    i += word.length
  }
  return out
}

/** Một đường dẫn thường mà nơi gọi có thể liệt kê. */
function path(word: string, env: ListingEnv, ps: boolean): boolean {
  const windows = (env.platform ?? process.platform) === "win32"
  // bash đọc dấu gạch chéo ngược là ký tự escape (`a\b` là `ab`): đường dẫn cần nó thì không phải đường dẫn thường.
  if (!ps && word.includes("\\")) return false
  // Đường dẫn mạng hoặc thiết bị (`\\host\share`, `//host/x`, `\\.\pipe\x`, `\\?\C:\`): bị từ chối chỉ dựa trên
  // chuỗi. Phân giải nó (realpath, trong `readable`) đã là đăng nhập vào host đó rồi.
  if (/^[\\/]{2}/.test(word)) return false
  // Windows bỏ dấu chấm và khoảng trắng ở cuối mỗi phần của đường dẫn (`src\.. \..` là `src\..\..`),
  // còn kiểm tra đường dẫn thì không: một phần không được kết thúc bằng cả hai, trừ chính `.` và `..`.
  if (word.split(/[\\/]/).some((part) => part !== "." && part !== ".." && /[. ]$/.test(part))) return false
  // Dấu hai chấm chỉ như ký tự ổ đĩa trước dấu phân cách, và chỉ trên Windows: không bao giờ là provider
  // của PowerShell (`env:`), alternate data stream (`a.txt:s`) hay đường dẫn tương đối theo ổ đĩa (`C:x`).
  if (word.includes(":") && !(windows && /^[A-Za-z]:[\\/][^:]*$/.test(word))) return false
  // `--` và bất cứ gì khác bắt đầu bằng gạch ngang sẽ bị đọc là flag.
  if (word.startsWith("-") || word.startsWith("=")) return false
  // PowerShell coi `\` và `/` là dấu phân cách trên mọi hệ điều hành (pwsh trên Linux đọc `..\x` là `../x`),
  // và kiểm tra đường dẫn cũng vậy, trước khi phân giải thư mục.
  return env.readable(env.resolve(ps ? word.replace(/\\/g, "/") : word))
}

/** Các flag của `ls` chỉ thay đổi cách hiển thị: dạng dài, tất cả, kích thước dễ đọc, mỗi dòng một mục, thứ tự sắp xếp, ký hiệu loại, chính thư mục đó. */
const LS_FLAGS = /^-[laAh1trSFd]+$/
/** Các switch của `Get-ChildItem` chỉ lọc hoặc rút gọn danh sách. */
const GCI_SWITCHES = new Set(["-force", "-name", "-file", "-directory", "-hidden"])
const GCI_PATH = new Set(["-path", "-literalpath"])
const GCI_NAMES = new Set(["ls", "dir", "gci", "get-childitem"])
const PWD_NAMES = new Set(["pwd", "gl", "get-location"])

export function listingCommand(command: string, env: ListingEnv): boolean {
  const text = command.trim()
  if (text === "" || text.length > LISTING_MAX_CHARS) return false
  const all = words(text)
  if (!all || all.length === 0 || all[0]!.quoted) return false
  const ps = env.shell.kind === "pwsh" || env.shell.kind === "powershell"
  // bash hoặc sh trên Windows (Git Bash, MSYS) ánh xạ `/d/x` thành `D:\x` và `/tmp` vào thư mục cài đặt riêng của nó,
  // trong khi kiểm tra đường dẫn (Node) đọc là `D:\d\x`: hai bên sẽ nhìn vào hai thư mục khác nhau. Phòng thủ:
  // OpenTrading khởi chạy PowerShell trên Windows.
  if (!ps && (env.platform ?? process.platform) === "win32") return false
  // Tên của lệnh như đã gõ: `./ls`, `C:\x\ls.exe` hoặc `LS` trên shell POSIX là một chương trình khác.
  const name = ps ? all[0]!.text.toLowerCase() : all[0]!.text
  const args = all.slice(1)
  if (name === "pwd" || (ps && PWD_NAMES.has(name))) return args.length === 0
  let paths = 0
  if (ps) {
    // Get-ChildItem gắn từ vị trí thứ hai vào -Filter, và lặp lại -Path là lỗi:
    // mỗi lệnh một thư mục.
    if (!GCI_NAMES.has(name)) return false
    for (let i = 0; i < args.length; i++) {
      const arg = args[i]!
      const flag = arg.quoted ? "" : arg.text.toLowerCase()
      if (GCI_SWITCHES.has(flag)) continue
      if (GCI_PATH.has(flag)) {
        const value = args[++i]
        if (!value || !path(value.text, env, true) || ++paths > 1) return false
        continue
      }
      // PowerShell đọc mọi từ khác bắt đầu bằng gạch ngang là một tham số, kể cả khi trong nháy.
      if (arg.text.startsWith("-") || !path(arg.text, env, true) || ++paths > 1) return false
    }
    return true
  }
  if (name !== "ls") return false
  for (const arg of args) {
    if (!arg.quoted && LS_FLAGS.test(arg.text)) continue
    if (!path(arg.text, env, false) || ++paths > MAX_PATHS) return false
  }
  return true
}
