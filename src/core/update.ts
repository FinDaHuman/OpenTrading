import { createHash } from "node:crypto"
import { chmodSync, copyFileSync, existsSync, linkSync, lstatSync, mkdtempSync, readdirSync, renameSync, rmSync, statSync, symlinkSync, unlinkSync } from "node:fs"
import { mkdir, readFile, writeFile } from "node:fs/promises"
import path from "node:path"
import { build } from "./build-info"
import { dataDir } from "./home"

/**
 * Phiên bản mới: bản nào đang cài, bản phát hành mới nhất là gì, và thay thế binary tại chỗ.
 * Các bản phát hành lấy từ GitHub (scripts/build.ts → .github/workflows/release.yml); một bản phát hành vẫn là
 * bản nháp cho đến khi mọi kênh đều có nó, nên `releases/latest` không bao giờ trỏ tới phiên bản mà npm chưa có.
 */

export const REPO = "FinDaHuman/OpenTrading"
/** Package npm (tên không có scope đã bị từ chối vì quá giống "opentracing"). */
export const NPM_PACKAGE = "@findahuman/opentrading"
const RELEASES_API = `https://api.github.com/repos/${REPO}/releases/latest`
const NPM_LATEST = `https://registry.npmjs.org/${NPM_PACKAGE.replace("/", "%2f")}/latest`
const CHECK_EVERY_MS = 24 * 3_600_000

export type Fetch = (url: string, init?: RequestInit) => Promise<Response>

export type Install =
  | { kind: "source" }
  /** Được cài bằng `npm i -g @findahuman/opentrading`: npm sở hữu các file, nên npm cập nhật chúng. */
  | { kind: "npm"; dir: string }
  /** Được cài bằng install.sh / install.ps1 (hoặc chép bằng tay): thay thế tại chỗ. */
  | { kind: "binary"; dir: string; target: string }

export function detectInstall(execPath = process.execPath, info = build): Install {
  if (!info) return { kind: "source" }
  const dir = path.dirname(execPath)
  if (execPath.split(/[\\/]/).includes("node_modules")) return { kind: "npm", dir }
  return { kind: "binary", dir, target: info.target }
}

/** -1, 0 hoặc 1 cho các phiên bản `x.y.z` (chữ v ở đầu và hậu tố -prerelease bị bỏ qua). */
export function compareVersions(a: string, b: string): number {
  const parts = (v: string) => v.replace(/^v/, "").split("-")[0]!.split(".").map((n) => Number.parseInt(n, 10) || 0)
  const x = parts(a)
  const y = parts(b)
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0)
    if (d !== 0) return d < 0 ? -1 : 1
  }
  return 0
}

/** Phiên bản mới nhất đã phát hành cho kiểu cài đặt này. */
export async function latestVersion(install: Install, fetchFn: Fetch = fetch): Promise<string> {
  const timeout = AbortSignal.timeout(10_000)
  if (install.kind === "npm") {
    const res = await fetchFn(NPM_LATEST, { signal: timeout })
    if (!res.ok) throw new Error(`npm registry: HTTP ${res.status}`)
    return String(((await res.json()) as { version?: string }).version ?? "")
  }
  const res = await fetchFn(RELEASES_API, { signal: timeout, headers: { accept: "application/vnd.github+json" } })
  if (!res.ok) throw new Error(`GitHub releases: HTTP ${res.status}`)
  const tag = String(((await res.json()) as { tag_name?: string }).tag_name ?? "")
  if (!tag) throw new Error("GitHub releases: no tag_name")
  return tag.replace(/^v/, "")
}

interface Cache {
  checkedAt: number
  latest: string
}

const cacheFile = () => path.join(dataDir(), "cache", "update.json")

/** Câu trả lời gần nhất của {@link checkForUpdate}, không hỏi mạng. */
export async function cachedLatest(): Promise<string | undefined> {
  try {
    return (JSON.parse(await readFile(cacheFile(), "utf8")) as Cache).latest || undefined
  } catch {
    return undefined
  }
}

/**
 * Phiên bản mới hơn nếu có, hỏi mạng nhiều nhất một lần mỗi ngày (câu trả lời được
 * cache trong ~/.opentrading/cache/update.json). Không bao giờ throw: không có mạng nghĩa là không có tin mới.
 */
export async function checkForUpdate(current: string, install: Install, opts: { fetch?: Fetch; now?: number } = {}): Promise<string | undefined> {
  const now = opts.now ?? Date.now()
  let latest: string | undefined
  try {
    const cache = JSON.parse(await readFile(cacheFile(), "utf8")) as Cache
    if (now - cache.checkedAt < CHECK_EVERY_MS && cache.checkedAt <= now) latest = cache.latest
  } catch {
    // chưa có cache
  }
  if (latest === undefined) {
    try {
      latest = await latestVersion(install, opts.fetch)
      await mkdir(path.dirname(cacheFile()), { recursive: true })
      await writeFile(cacheFile(), JSON.stringify({ checkedAt: now, latest } satisfies Cache))
    } catch {
      return undefined
    }
  }
  return latest && compareVersions(latest, current) > 0 ? latest : undefined
}

/** Tắt bằng `update.check: false` trong config.json hoặc OPENTRADING_DISABLE_UPDATE_CHECK=1. */
export function updateCheckEnabled(config: { update?: { check?: boolean } }): boolean {
  return config.update?.check !== false && !process.env.OPENTRADING_DISABLE_UPDATE_CHECK
}

export const archiveFor = (target: string) => `opentrading-${target}.${target.startsWith("linux-") ? "tar.gz" : "zip"}`

/** Nơi tải các file phát hành; OPENTRADING_RELEASE_BASE trỏ test tới một server local. */
export function releaseBase(version?: string): string {
  if (process.env.OPENTRADING_RELEASE_BASE) return process.env.OPENTRADING_RELEASE_BASE.replace(/\/+$/, "")
  return version ? `https://github.com/${REPO}/releases/download/v${version.replace(/^v/, "")}` : `https://github.com/${REPO}/releases/latest/download`
}

export interface ApplyOptions {
  dir: string
  target: string
  /** Phiên bản cần cài; mặc định là mới nhất khi bỏ trống. */
  version?: string
  fetch?: Fetch
  platform?: NodeJS.Platform
  /** Chạy binary mới với --version; trả về dòng đầu tiên của nó (test thay bằng stub). */
  probe?: (file: string) => string
  /** Xóa thư mục làm việc (test làm nó thất bại giống như Windows). */
  removeWork?: (dir: string) => void
  /** Chờ giữa các lần thử xóa (test bỏ qua thời gian chờ). */
  sleep?: (ms: number) => Promise<void>
}

/**
 * Tải archive cho `target`, kiểm tra với SHA256SUMS, rồi tráo nó vào chỗ của
 * `<dir>/opentrading[.exe]` (và alias `ot` nếu có). Không có gì thay đổi trừ khi mọi
 * bước trước khi tráo đều thành công; tráo thất bại thì đặt lại các file cũ. Trả về dòng `--version`
 * của binary mới.
 */
export async function applyUpdate(opts: ApplyOptions): Promise<string> {
  const fetchFn = opts.fetch ?? fetch
  const windows = (opts.platform ?? process.platform) === "win32"
  const base = releaseBase(opts.version)
  const archive = archiveFor(opts.target)
  // Nằm trong thư mục cài đặt: lần rename cuối cùng vẫn trên cùng một ổ (volume).
  const work = mkdtempSync(path.join(opts.dir, ".update-"))
  try {
    const download = async (name: string) => {
      const res = await fetchFn(`${base}/${name}`, { signal: AbortSignal.timeout(300_000) })
      if (!res.ok) throw new Error(`tải ${name} thất bại: HTTP ${res.status} (${base})`)
      return new Uint8Array(await res.arrayBuffer())
    }
    const data = await download(archive)
    const sums = new TextDecoder().decode(await download("SHA256SUMS"))
    const expected = sums
      .split(/\r?\n/)
      .map((l) => l.trim().split(/\s+/))
      .find((p) => p[1]?.replace(/^\*/, "") === archive)?.[0]
      ?.toLowerCase()
    if (!expected) throw new Error(`SHA256SUMS không có ${archive}`)
    const actual = createHash("sha256").update(data).digest("hex")
    if (actual !== expected) throw new Error(`sai checksum ${archive}: cần ${expected}, nhận ${actual}`)

    const archivePath = path.join(work, archive)
    await writeFile(archivePath, data)
    const out = path.join(work, "x")
    await mkdir(out)
    const tar = windows ? path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar"
    const unpack = Bun.spawnSync([tar, "-xf", archivePath, "-C", out], { stdout: "ignore", stderr: "pipe" })
    if (!unpack.success) throw new Error(`giải nén ${archive} thất bại: ${unpack.stderr.toString().trim()}`)
    const exeName = windows ? "opentrading.exe" : "opentrading"
    const fresh = path.join(out, exeName)
    if (!existsSync(fresh)) throw new Error(`${archive} không có ${exeName}`)
    if (!windows) chmodSync(fresh, 0o755)
    const probe = opts.probe ?? runVersion
    const line = probe(fresh)
    if (opts.version && !line.includes(opts.version.replace(/^v/, ""))) throw new Error(`bản tải về báo "${line}", không phải ${opts.version}`)

    swapIn(opts.dir, fresh, windows)
    return line
  } finally {
    await removeWork(work, opts)
  }
}

/**
 * Xóa thư mục làm việc của bản cập nhật. Trên Windows, các file .exe vừa chạy và vừa chép bên trong có thể vẫn
 * bị khóa một lúc (antivirus, indexer): EBUSY/EPERM. Retry một chút, rồi để nguyên: bản cập nhật
 * đã vào chỗ, và removeOldBinaries sẽ dọn thư mục .update- cũ hơn một giờ ở một
 * lần khởi động sau. Việc dọn dẹp không bao giờ được biến một bản cập nhật đã xong thành một lỗi được báo.
 */
async function removeWork(work: string, opts: Pick<ApplyOptions, "removeWork" | "sleep">) {
  const remove = opts.removeWork ?? ((dir: string) => rmSync(dir, { recursive: true, force: true }))
  const sleep = opts.sleep ?? ((ms: number) => new Promise<void>((r) => setTimeout(r, ms)))
  for (let attempt = 1; ; attempt++) {
    try {
      return remove(work)
    } catch {
      if (attempt >= 8) return
      await sleep(100 * attempt)
    }
  }
}

function runVersion(file: string): string {
  const run = Bun.spawnSync([file, "--version"], { stdout: "pipe", stderr: "pipe" })
  if (!run.success) throw new Error(`bản mới không chạy được: ${run.stderr.toString().trim() || `exit ${run.exitCode}`}`)
  return run.stdout.toString().split(/\r?\n/)[0]!.trim()
}

function swapIn(dir: string, fresh: string, windows: boolean) {
  const exe = path.join(dir, windows ? "opentrading.exe" : "opentrading")
  const alias = path.join(dir, windows ? "ot.exe" : "ot")
  const hasAlias = exists(alias)
  if (!windows) {
    // rename đè lên binary đang chạy là ổn trên Unix: tiến trình đang chạy vẫn giữ inode cũ.
    const staged = path.join(dir, ".opentrading.new")
    copyFileSync(fresh, staged)
    chmodSync(staged, 0o755)
    renameSync(staged, exe)
    if (hasAlias && !lstatSync(alias).isSymbolicLink()) {
      unlinkSync(alias)
      symlinkSync("opentrading", alias)
    }
    return
  }
  // Windows: một exe đang chạy (hoặc bất kỳ hard link nào tới nó, như ot.exe) có thể rename nhưng không thể
  // ghi đè hay xóa. Dời mọi tên sang một bên trước, rồi ghi các file mới.
  const moved: [string, string][] = []
  try {
    for (const file of hasAlias ? [exe, alias] : [exe]) {
      if (!exists(file)) continue
      const old = freeName(`${file}.old`)
      renameSync(file, old)
      moved.push([file, old])
    }
    copyFileSync(fresh, exe)
    if (hasAlias) {
      try {
        linkSync(exe, alias)
      } catch {
        copyFileSync(exe, alias)
      }
    }
  } catch (error) {
    for (const [file, old] of moved) {
      try {
        if (exists(file)) unlinkSync(file)
        renameSync(old, file)
      } catch {
        // giữ nguyên những gì đang có; lỗi bên dưới cho biết bước nào thất bại
      }
    }
    throw new Error(`không ghi được vào ${dir}: ${error instanceof Error ? error.message : String(error)}`)
  }
}

const exists = (file: string) => {
  try {
    lstatSync(file)
    return true
  } catch {
    return false
  }
}

function freeName(file: string): string {
  if (!exists(file)) return file
  try {
    unlinkSync(file)
    return file
  } catch {
    // vẫn đang chạy từ một lần cập nhật trước
    return `${file.slice(0, -4)}.${Date.now()}.old`
  }
}

/**
 * Các tên mà trình cập nhật và install.ps1 đặt cho binary chúng dời sang một bên: `opentrading.exe.old`,
 * `ot.exe.old`, hoặc kèm timestamp khi tên đó vẫn đang được dùng (`ot.exe.1730000000.old`).
 * Chỉ Windows mới dời binary sang một bên (Unix rename đè lên chúng), nên bắt buộc có `.exe`, giống như
 * install.ps1. Thư mục cài đặt có thể chứa file riêng của người dùng: mọi thứ khác kết thúc bằng .old
 * (`ot.old`, `opentrading.old`) là của họ.
 */
export const OWN_OLD_BINARY = /^(opentrading|ot)\.exe(\.\d+)?\.old$/i

/** Xóa các file `.old` mà một lần cập nhật trên Windows để lại (lúc đó chúng đang chạy). */
export function removeOldBinaries(dir: string) {
  let names: string[]
  try {
    names = readdirSync(dir)
  } catch {
    return
  }
  for (const name of names) {
    const file = path.join(dir, name)
    try {
      if (OWN_OLD_BINARY.test(name)) {
        if (lstatSync(file).isFile()) rmSync(file, { force: true })
      } else if (name.startsWith(".update-") && lstatSync(file).isDirectory() && Date.now() - statSync(file).mtimeMs > 3_600_000) {
        // Thư mục .update- mới hơn một giờ có thể thuộc về một bản cập nhật đang chạy ngay lúc này.
        rmSync(file, { recursive: true, force: true })
      }
    } catch {
      // vẫn đang được dùng: lần khởi động sau sẽ thử lại
    }
  }
}
