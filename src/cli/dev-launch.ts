/**
 * Thứ mà các shim `ot` / `opentrading` chạy (src/cli/install.ts): chính code của checkout, nhưng
 * từ một bundle được build một lần cho mỗi trạng thái của code, thay vì biến đổi mọi file .tsx bằng
 * Solid plugin ở mỗi lần khởi động (khoảng 3 s khi chạy từ source, khoảng 0.4 s từ bundle).
 *
 * Bundle được đánh khóa theo các git tree của những gì nó biên dịch vào (src, package.json, bun.lock)
 * và theo phiên bản Bun, và nằm ở node_modules/.opentrading-dev/<key>/, nơi các package
 * được phân giải từ node_modules của checkout và src/core/bundle.ts tìm thấy repo ở hai thư mục
 * phía trên. Khi bất kỳ thứ nào trong số đó có thay đổi chưa commit (đang làm dở), source sẽ chạy như trước,
 * nên các shim luôn chạy đúng những gì đang được checkout. TypeScript thuần: ở đây không cần JSX runtime.
 */
import { createHash } from "node:crypto"
import { existsSync, mkdirSync, readdirSync, renameSync, rmSync, statSync } from "node:fs"
import path from "node:path"

/** Các đầu vào để build một bundle; thay đổi bất kỳ đầu vào nào nghĩa là một bundle khác. */
export const BUNDLE_INPUTS = ["src", "package.json", "bun.lock"]
/** Số bundle được giữ lại ngoài bundle đang dùng (khi checkout sang branch khác rồi quay lại). */
export const KEEP_BUNDLES = 3

export type Git = (args: string[]) => { ok: boolean; out: string }

const realGit =
  (root: string): Git =>
  (args) => {
    const run = Bun.spawnSync(["git", ...args], { cwd: root, stdout: "pipe", stderr: "ignore" })
    return { ok: run.success, out: run.stdout.toString() }
  }

/** Khóa bundle cho checkout này, hoặc undefined khi phải chạy source (có thay đổi chưa commit, không có git). */
export function bundleKey(git: Git, bunVersion = Bun.version): string | undefined {
  const status = git(["status", "--porcelain", "--", ...BUNDLE_INPUTS])
  if (!status.ok || status.out.trim() !== "") return undefined
  const trees = git(["rev-parse", ...BUNDLE_INPUTS.map((p) => `HEAD:${p}`)])
  if (!trees.ok) return undefined
  return createHash("sha1").update(trees.out).update(bunVersion).digest("hex").slice(0, 16)
}

export const bundlesDir = (root: string) => path.join(root, "node_modules", ".opentrading-dev")

/**
 * Các package được để lại trong node_modules, nạp lúc chạy như khi chạy từ source (trong đó có OpenTUI native và
 * tree-sitter worker của nó). Không gồm solid-js và @opentui/solid: nếu phân giải mà không có Solid
 * plugin đứng trước, solid-js sẽ nạp bản build cho server, nơi các effect không bao giờ chạy lại; khi được bundle,
 * plugin thay vào bản build cho client giống như binary release.
 */
export async function externals(root: string): Promise<string[]> {
  const pkg = (await Bun.file(path.join(root, "package.json")).json()) as { dependencies?: Record<string, string> }
  const kept = Object.keys(pkg.dependencies ?? {}).filter((name) => name !== "solid-js" && name !== "@opentui/solid")
  // index.tsx bỏ qua preload trong bundle (build-info `prebundled`); cũng để nó ngoài bundle.
  return [...kept, "@opentui/core-*", "@opentui/solid/preload"]
}

/** Build bundle vào một thư mục tạm, rồi chuyển nó vào đúng chỗ; nếu một lần khởi động khác cũng làm vậy thì bên đó thắng mà không gây hại. */
async function build(root: string, dir: string) {
  const { createSolidTransformPlugin } = await import("@opentui/solid/bun-plugin")
  const tmp = `${dir}.${process.pid}.tmp`
  rmSync(tmp, { recursive: true, force: true })
  const result = await Bun.build({
    entrypoints: [path.join(root, "src", "index.tsx")],
    outdir: tmp,
    target: "bun",
    external: await externals(root),
    splitting: true,
    plugins: [createSolidTransformPlugin()],
    define: { OPENTRADING_PREBUNDLED: "true" },
  })
  if (!result.success) {
    rmSync(tmp, { recursive: true, force: true })
    throw new AggregateError(result.logs, "bundle build failed")
  }
  try {
    renameSync(tmp, dir)
  } catch {
    rmSync(tmp, { recursive: true, force: true })
    if (!existsSync(path.join(dir, "index.js"))) throw new Error(`could not place the bundle in ${dir}`)
  }
}

/** Xóa tất cả, chỉ giữ `keep` bundle mới nhất ngoài `current`. */
export function pruneBundles(base: string, current: string, keep = KEEP_BUNDLES) {
  let names: string[]
  try {
    // Một thư mục ".tmp" là một lần khởi động khác đang build ngay lúc này.
    names = readdirSync(base).filter((n) => n !== current && !n.endsWith(".tmp"))
  } catch {
    return
  }
  const aged = names
    .map((n) => ({ n, at: (() => { try { return statSync(path.join(base, n)).mtimeMs } catch { return 0 } })() }))
    .sort((a, b) => b.at - a.at)
  for (const { n } of aged.slice(keep)) rmSync(path.join(base, n), { recursive: true, force: true })
}

/** Entry cần import: bundle cho checkout này (build ngay nếu còn thiếu), hoặc source. */
export async function launchEntry(root: string, git: Git = realGit(root)): Promise<string> {
  const source = path.join(root, "src", "index.tsx")
  if (process.env.OPENTRADING_FROM_SOURCE === "1") return source
  const key = bundleKey(git)
  if (!key) return source
  const base = bundlesDir(root)
  const dir = path.join(base, key)
  const entry = path.join(dir, "index.js")
  if (existsSync(entry)) return entry
  try {
    mkdirSync(base, { recursive: true })
    await build(root, dir)
    pruneBundles(base, key)
    return entry
  } catch (error) {
    // Source vẫn chạy được: báo lý do một lần rồi chạy nó.
    process.stderr.write(`opentrading: chạy từ source (không dựng được bản nhanh: ${error instanceof Error ? error.message : String(error)})\n`)
    return source
  }
}

if (import.meta.main) {
  const root = path.resolve(import.meta.dir, "../..")
  await import(await launchEntry(root))
}
