import path from "node:path"
import { isSecretDir, secretReason, type SafetyEnv } from "./path-safety"
import { walkFiles } from "./walk"

/** Chữ thường, bỏ dấu tiếng Việt (giống `fold` của TUI): "bao cao" tìm được "báo-cáo.md". */
const fold = (text: string) => text.normalize("NFD").replace(/[̀-ͯ]/g, "").replace(/[đĐ]/g, "d").toLowerCase()

/**
 * Các file mà `@` gợi ý trong prompt. Trong một git repository, dùng `git ls-files` (file đã track cộng
 * file chưa track, tôn trọng .gitignore: lựa chọn của Claude Code); ở nơi khác, hoặc khi không có git, dùng cùng
 * cách duyệt mà glob_files dùng (bỏ qua thư mục VCS và thư mục package). Thư mục được suy ra từ đường dẫn file.
 * File và thư mục bí mật không bao giờ được liệt kê.
 */

export const MAX_INDEXED = 50_000
/** Index cũ hơn mức này sẽ được dựng lại vào lần tới danh sách được mở (Claude Code: 5s). */
export const INDEX_FRESH_MS = 5_000
/** Một truy vấn không khớp gì sẽ dựng lại index cũ hơn mức này (phòng trường hợp file vừa mới tạo). */
export const INDEX_MISS_MS = 1_000

export interface IndexedPath {
  /** Tương đối so với root, phân cách bằng `/`; thư mục kết thúc bằng `/`. */
  rel: string
  dir: boolean
  /** Đã chuyển chữ thường, bỏ dấu: chuỗi mà các truy vấn được so khớp với. */
  folded: string
  base: string
  /**
   * Đường dẫn dưới một root của /add-dir được liệt kê theo đường dẫn tuyệt đối (#345): số ký tự này của `folded`
   * là phần root đó, phần mà truy vấn gõ vào không được khớp (nếu không mọi file dưới C:/Users/… đều khớp).
   */
  rootLength?: number
}

async function gitFiles(root: string): Promise<string[] | undefined> {
  try {
    // -z: giữ nguyên tên, phân cách bằng NUL. Không có nó git sẽ đặt tên non-ASCII trong ngoặc kép
    // ("b\303\241o-c\303\241o.md"), làm hỏng mọi tên file tiếng Việt.
    const proc = Bun.spawn(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root, stdout: "pipe", stderr: "ignore", stdin: "ignore" })
    const [out, code] = await Promise.all([new Response(proc.stdout).text(), proc.exited])
    if (code !== 0) return undefined
    return out.split("\0").filter(Boolean)
  } catch {
    return undefined // không có git trên PATH
  }
}

function entry(rel: string, dir: boolean): IndexedPath {
  const name = rel.replace(/\/$/, "")
  return { rel, dir, folded: fold(rel), base: fold(name.slice(name.lastIndexOf("/") + 1)) }
}

/** Mọi file dưới `root` (và các thư mục chứa chúng), đã sắp xếp, tối đa MAX_INDEXED. */
export async function indexFiles(root: string, env?: SafetyEnv): Promise<{ paths: IndexedPath[]; capped: boolean }> {
  let files = await gitFiles(root)
  let capped = false
  if (files) {
    files = files.filter((rel) => !secretReason(path.join(root, rel), env))
  } else {
    const walked = await walkFiles(root, { maxEntries: MAX_INDEXED, env })
    files = walked.files.map((f) => f.rel)
    capped = walked.capped
  }
  if (files.length > MAX_INDEXED) {
    files = files.slice(0, MAX_INDEXED)
    capped = true
  }
  const dirs = new Set<string>()
  const out: IndexedPath[] = []
  for (const rel of files) {
    const parts = rel.split("/")
    let skip = false
    for (let i = 1; i < parts.length; i++) {
      const dir = `${parts.slice(0, i).join("/")}/`
      if (dirs.has(dir)) continue
      if (isSecretDir(path.join(root, dir), env)) {
        skip = true
        break
      }
      dirs.add(dir)
      out.push(entry(dir, true))
    }
    if (!skip) out.push(entry(rel, false))
  }
  out.sort((a, b) => a.rel.localeCompare(b.rel))
  return { paths: out, capped }
}

/**
 * Các đường dẫn cho một truy vấn, tốt nhất trước: tên bắt đầu bằng truy vấn, tên chứa truy vấn, đường dẫn chứa truy vấn,
 * rồi đến chứa các chữ cái của truy vấn theo thứ tự (trong mỗi nhóm, đường dẫn ngắn hơn trước). Truy vấn rỗng liệt kê
 * cấp trên cùng. Truy vấn kết thúc bằng `/` liệt kê thư mục đó.
 */
export function matchPaths(paths: readonly IndexedPath[], query: string, limit = 50): IndexedPath[] {
  const q = fold(query.replace(/\\/g, "/"))
  if (!q || q.endsWith("/")) {
    const dir = q
    const depth = dir ? dir.split("/").length - 1 : 0
    return paths
      .filter((p) => p.folded.startsWith(dir) && p.folded !== dir && p.rel.replace(/\/$/, "").split("/").length === depth + 1)
      .sort((a, b) => Number(b.dir) - Number(a.dir) || a.rel.localeCompare(b.rel))
      .slice(0, limit)
  }
  const scored: { p: IndexedPath; score: number }[] = []
  for (const p of paths) {
    let score: number
    if (p.base.startsWith(q)) score = 4000
    else if (p.base.includes(q)) score = 3000
    else if (own(p).includes(q)) score = 2000
    else if (subsequence(own(p), q)) score = 1000
    else continue
    scored.push({ p, score: score - Math.min(999, p.rel.length) })
  }
  return scored
    .sort((a, b) => b.score - a.score || a.p.rel.localeCompare(b.p.rel))
    .slice(0, limit)
    .map((s) => s.p)
}

/** Phần của đường dẫn mà truy vấn được so khớp: phần nằm dưới root của nó. */
const own = (p: IndexedPath) => (p.rootLength ? p.folded.slice(p.rootLength) : p.folded)

function subsequence(text: string, query: string) {
  let i = 0
  for (const ch of text) if (ch === query[i] && ++i === query.length) return true
  return false
}

/** Mỗi root một index, được dựng lại ở nền khi đã cũ. */
export class FileIndex {
  private paths: IndexedPath[] = []
  private builtAt = 0
  private building: Promise<boolean> | undefined

  constructor(
    readonly root: string,
    private env?: SafetyEnv,
  ) {}

  private soon: Promise<boolean> | undefined

  /** Dựng lại khi index đạt tuổi `maxAge` (ngay bây giờ nếu đã đạt); true khi nó đã được dựng lại. */
  refreshAfter(maxAge: number): Promise<boolean> {
    const wait = this.builtAt ? this.builtAt + maxAge - Date.now() : 0
    if (wait <= 0) return this.refresh(Date.now(), maxAge)
    this.soon ??= new Promise<boolean>((resolve) => {
      const timer = setTimeout(() => {
        this.soon = undefined
        resolve(this.refresh(Date.now(), maxAge))
      }, wait)
      ;(timer as { unref?: () => void }).unref?.()
    })
    return this.soon
  }

  /** Những gì đang được index hiện tại (rỗng cho đến khi lần dựng đầu tiên xong). */
  current(): readonly IndexedPath[] {
    return this.paths
  }

  /** Dựng lại nếu cũ hơn `maxAge`; resolve khi index đã mới, true nếu nó đã được dựng lại. */
  refresh(now = Date.now(), maxAge = INDEX_FRESH_MS): Promise<boolean> {
    if (this.building) return this.building
    if (this.builtAt && now - this.builtAt < maxAge) return Promise.resolve(false)
    this.building = indexFiles(this.root, this.env)
      .then((r) => {
        this.paths = r.paths
        this.builtAt = Date.now()
        return true
      })
      .catch(() => {
        this.builtAt = Date.now() // root không đọc được: danh sách rỗng, thử lại sau
        return false
      })
      .finally(() => {
        this.building = undefined
      })
    return this.building
  }
}

/**
 * Index `@` trên mọi root của workspace (#345): root đầu tiên như trước (đường dẫn tương đối so với
 * nó), mỗi thư mục /add-dir theo đường dẫn tuyệt đối, đó là cách một mention nằm ngoài root đầu tiên
 * được phân giải. Root thêm sau được index vào lần tới danh sách mở; root bị gỡ thì bị bỏ đi.
 */
export class WorkspaceIndex {
  private indexes = new Map<string, FileIndex>()
  private mapped = new WeakMap<readonly IndexedPath[], IndexedPath[]>()

  constructor(
    private roots: () => string[],
    private env?: SafetyEnv,
  ) {}

  private sync(): FileIndex[] {
    const roots = this.roots()
    for (const root of roots) if (!this.indexes.has(root)) this.indexes.set(root, new FileIndex(root, this.env))
    for (const root of [...this.indexes.keys()]) if (!roots.includes(root)) this.indexes.delete(root)
    return roots.map((root) => this.indexes.get(root)!)
  }

  refresh(now = Date.now(), maxAge = INDEX_FRESH_MS): Promise<boolean> {
    return Promise.all(this.sync().map((index) => index.refresh(now, maxAge))).then((built) => built.some(Boolean))
  }

  refreshAfter(maxAge: number): Promise<boolean> {
    return Promise.all(this.sync().map((index) => index.refreshAfter(maxAge))).then((built) => built.some(Boolean))
  }

  current(): readonly IndexedPath[] {
    const [first, ...extra] = this.sync()
    if (!first) return []
    if (extra.length === 0) return first.current()
    return [...first.current(), ...extra.flatMap((index) => this.absolute(index))]
  }

  /** Đường dẫn của một root bổ sung dưới dạng mention tuyệt đối, phân cách bằng `/`; cache theo từng lần dựng. */
  private absolute(index: FileIndex): IndexedPath[] {
    const paths = index.current()
    let out = this.mapped.get(paths)
    if (!out) {
      const root = index.root.split(path.sep).join("/").replace(/\/+$/, "")
      // Được fold cùng với root, nên `@D:/data/` liệt kê thư mục đó; truy vấn bỏ qua phần root (rootLength).
      const prefix = fold(`${root}/`)
      out = paths.map((p) => ({ ...p, rel: `${root}/${p.rel}`, folded: prefix + p.folded, rootLength: prefix.length }))
      this.mapped.set(paths, out)
    }
    return out
  }
}
