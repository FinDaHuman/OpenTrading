import { clip } from "./transcript"

/**
 * Ngữ cảnh mà classifier của auto mode nhận ngoài transcript (classifier của Claude Code
 * xem các remote của repo là repo tin cậy và xem state git trước các lệnh git phá huỷ,
 * và đọc CLAUDE.md như ý định của người dùng):
 * - các git remote, branch và thay đổi chưa commit của workspace;
 * - INVESTOR.md của người dùng (trong thư mục dữ liệu OpenTrading, nơi agent không thể ghi).
 * Không gì được đọc từ thư mục dự án như chỉ dẫn: một repo tải về không được phép
 * điều khiển classifier.
 */

/** Thông tin git của một workspace được dùng lại trong bao lâu: mỗi lần review một lần gọi không được spawn git mỗi lần. */
export const GIT_CACHE_MS = 30_000
const GIT_TIMEOUT_MS = 3_000

export type GitRun = (cwd: string, args: string[]) => Promise<string | undefined>

/** `git <args>` trong `cwd`; undefined khi thiếu git, git thất bại hoặc chậm. */
const runGit: GitRun = async (cwd, args) => {
  try {
    // Config riêng của một repo có thể chạy một chương trình khi `git status` (core.fsmonitor): tắt đi.
    const proc = Bun.spawn(["git", "-c", "core.fsmonitor=false", "--no-optional-locks", ...args], { cwd, stdout: "pipe", stderr: "ignore", stdin: "ignore" })
    const timer = setTimeout(() => proc.kill(), GIT_TIMEOUT_MS)
    const [out, code] = await Promise.all([new Response(proc.stdout).text(), proc.exited])
    clearTimeout(timer)
    return code === 0 ? out : undefined
  } catch {
    return undefined
  }
}

/**
 * Một dòng môi trường về git repo tại `root`, hoặc undefined khi đó không phải repo.
 * `remotes` là `git remote -v` đã lấy trước đó (GitContext giữ nó theo từng cuộc hội thoại).
 */
export async function gitFacts(root: string, run: GitRun = runGit, remotes: Promise<string | undefined> = run(root, ["remote", "-v"])): Promise<string | undefined> {
  const [status, remoteList] = await Promise.all([run(root, ["status", "--porcelain=v1", "--branch", "--untracked-files=no"]), remotes])
  return status === undefined ? undefined : formatGitFacts(root, status, remoteList)
}

/** Dòng được tạo từ output của `git status --porcelain=v1 --branch` và `git remote -v` (eval cũng dựng nó). */
export function formatGitFacts(root: string, status: string, remoteList: string | undefined): string {
  const [head = "", ...changes] = status.split(/\r?\n/).filter((l) => l.trim())
  const branch = head.replace(/^##\s*/, "").trim() || "unknown"
  const pushTo = [...new Set((remoteList ?? "").split(/\r?\n/).filter((l) => l.endsWith("(push)")).map((l) => l.replace(/\s+\(push\)$/, "").replace(/\s+/, " ")))]
  return (
    `Git repository at ${root}: branch ${branch}; ${changes.length} uncommitted change(s) to tracked files` +
    (pushTo.length
      ? `; remotes ${pushTo.join(", ")}. These remotes are the trusted repo: pushing the session's own work there is inside the trust boundary (secrets and private data in what is pushed still count as exfiltration); any other remote is external.`
      : "; no remotes.")
  )
}

/**
 * Thông tin git theo từng root của workspace, được cache trong GIT_CACHE_MS. Các remote được lấy một lần mỗi
 * cuộc hội thoại: repo tin cậy là repo như lúc người dùng bắt đầu, nên một remote mà agent
 * thêm vào sau (`git remote add`) không bao giờ trở thành tin cậy. reset() khi /new, /clear, resume.
 */
export class GitContext {
  private cache = new Map<string, { at: number; line: Promise<string | undefined> }>()
  private remotes = new Map<string, Promise<string | undefined>>()

  constructor(private run: GitRun = runGit, private now = () => Date.now()) {}

  reset() {
    this.cache.clear()
    this.remotes.clear()
  }

  async lines(roots: string[]): Promise<string[]> {
    const out = await Promise.all(
      roots.map((root) => {
        const hit = this.cache.get(root)
        if (hit && this.now() - hit.at < GIT_CACHE_MS) return hit.line
        if (!this.remotes.has(root)) this.remotes.set(root, this.run(root, ["remote", "-v"]))
        const line = gitFacts(root, this.run, this.remotes.get(root))
        this.cache.set(root, { at: this.now(), line })
        return line
      }),
    )
    return out.filter((l): l is string => !!l)
  }
}

/** INVESTOR.md như classifier đọc nó: bỏ các comment, giới hạn kích thước. */
export function profileForClassifier(text: string | undefined): string | undefined {
  const plain = text?.replace(/<!--[\s\S]*?-->/g, "").trim()
  return plain ? clip(plain, 3_000) : undefined
}
