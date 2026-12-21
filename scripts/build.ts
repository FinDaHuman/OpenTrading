import { createHash } from "node:crypto"
import { rm } from "node:fs/promises"
import path from "node:path"
import { fileURLToPath } from "node:url"
import { createSolidTransformPlugin } from "@opentui/solid/bun-plugin"
import pkg from "../package.json"
import { TARGETS, targetName, type Target } from "./targets"

/**
 * Build các binary độc lập (có sẵn Bun runtime bên trong, không cần cài gì thêm) vào
 * dist/opentrading-<os>-<arch>[-baseline]/bin/opentrading[.exe].
 * Cách chạy: bun run build [--single | --targets linux-x64,linux-arm64]
 *   --single: chỉ nền tảng của máy này; --targets: các nền tảng đó (release.yml chia chúng theo từng runner).
 * Binary cho nền tảng của máy này được smoke test (--version, --self-check).
 */

const root = path.resolve(import.meta.dir, "..")
const single = process.argv.includes("--single")
const only = process.argv.includes("--targets") ? process.argv[process.argv.indexOf("--targets") + 1]?.split(",") : undefined

const hostOs = process.platform === "win32" ? "windows" : process.platform
const isHost = (t: Target) => t.os === hostOs && t.arch === process.arch && !t.baseline

const targets = single ? TARGETS.filter(isHost) : only ? TARGETS.filter((t) => only.includes(targetName(t))) : TARGETS
if (only && targets.length !== only.length) throw new Error(`Unknown target in ${only.join(",")}; known: ${TARGETS.map(targetName).join(", ")}`)
if (targets.length === 0) throw new Error(`No build target for ${process.platform}-${process.arch}`)

// Các file được đọc lúc chạy (skills, agents, prompts, lịch thị trường) được đóng vào trong binary;
// src/core/bundle.ts ghi chúng ra một lần cho mỗi phiên bản. Chỉ lấy file được git theo dõi: không lẫn đồ thừa ở máy.
const listed = Bun.spawnSync(["git", "ls-files", "-z", "skills", "agents", "prompts", "market"], { cwd: root, stdout: "pipe" })
if (!listed.success) throw new Error("git ls-files failed")
const files = listed.stdout.toString().split("\0").filter(Boolean).sort()
const assets: Record<string, string> = {}
const hash = createHash("sha256")
for (const file of files) {
  const text = await Bun.file(path.join(root, file)).text()
  assets[file] = text
  hash.update(file).update("\0").update(text).update("\0")
}
// OPENTRADING_BUILD_VERSION: CI build một phiên bản "next" để chạy thử `opentrading update` từ đầu đến cuối.
const version = process.env.OPENTRADING_BUILD_VERSION ?? pkg.version
const assetsId = `${version}-${hash.digest("hex").slice(0, 8)}`

const commit = Bun.spawnSync(["git", "rev-parse", "--short", "HEAD"], { cwd: root, stdout: "pipe" }).stdout.toString().trim()

if (!single) {
  // Thư viện native của OpenTUI đi kèm dưới dạng một package optional cho mỗi nền tảng; tải về tất cả.
  const install = Bun.spawnSync([process.execPath, "install", "--os=*", "--cpu=*", `@opentui/core@${pkg.dependencies["@opentui/core"]}`], { cwd: root, stdout: "inherit", stderr: "inherit" })
  if (!install.success) throw new Error("bun install of every @opentui/core native package failed")
}

const workerFile = "opentui-tree-sitter-worker.js"
const worker = await Bun.file(fileURLToPath(import.meta.resolve("@opentui/core/parser.worker"))).text()

for (const target of targets) {
  const name = `opentrading-${targetName(target)}`
  const out = path.join(root, "dist", name)
  await rm(out, { recursive: true, force: true })
  console.log(`building ${name}`)
  const bunfs = target.os === "windows" ? "B:/~BUN/root/" : "/$bunfs/root/"
  if (!isHost(target)) await fetchRuntime(target)
  const result = await Bun.build({
    entrypoints: ["./src/index.tsx", workerFile],
    files: { [workerFile]: worker },
    plugins: [createSolidTransformPlugin()],
    // OpenTUI chỉ nạp các package này khi OPENTUI_LIBC=musl; binary Linux của ta nhắm tới glibc, và
    // `bun install` bỏ qua các package musl trên runner glibc, nên chúng sẽ không resolve được.
    external: ["@opentui/core-linux-x64-musl", "@opentui/core-linux-arm64-musl"],
    conditions: ["bun", "node"],
    format: "esm",
    minify: true,
    splitting: true,
    root,
    compile: {
      // bunfig.toml riêng của một thư mục (preload = code) hoặc .env không bao giờ được lọt vào binary.
      autoloadBunfig: false,
      autoloadDotenv: false,
      target: `bun-${targetName(target)}` as Bun.Build.CompileTarget,
      outfile: path.join(out, "bin", "opentrading"),
    },
    define: {
      OPENTRADING_VERSION: JSON.stringify(version),
      OPENTRADING_COMMIT: JSON.stringify(commit),
      OPENTRADING_TARGET: JSON.stringify(targetName(target)),
      OPENTRADING_ASSETS_ID: JSON.stringify(assetsId),
      OPENTRADING_ASSETS: JSON.stringify(assets),
      OTUI_TREE_SITTER_WORKER_PATH: JSON.stringify(bunfs + workerFile),
    },
  })
  if (!result.success) {
    for (const log of result.logs) console.error(log)
    process.exit(1)
  }

  if (isHost(target)) {
    const exe = path.join(out, "bin", target.os === "windows" ? "opentrading.exe" : "opentrading")
    for (const args of [["--version"], ["--self-check"]]) {
      const run = Bun.spawnSync([exe, ...args], { stdout: "pipe", stderr: "pipe", env: { ...process.env, OPENTRADING_HOME: path.join(out, ".smoke-home") } })
      process.stdout.write(run.stdout)
      if (!run.success) {
        process.stderr.write(run.stderr)
        console.error(`smoke test failed: ${name} ${args.join(" ")}`)
        process.exit(1)
      }
    }
    await rm(path.join(out, ".smoke-home"), { recursive: true, force: true })
  }
}

/**
 * Tải Bun runtime của nền tảng khác bằng CLI trước. Bun.build của Bun 1.3.14 bị lỗi trên
 * Windows với "Failed to extract executable" khi phải tự tải runtime; khi CLI đã
 * cache sẵn, Bun.build sẽ dùng cache đó.
 */
async function fetchRuntime(target: Target) {
  const dir = path.join(root, "dist", ".runtime-probe")
  await Bun.write(path.join(dir, "probe.js"), "export {}\n")
  const run = Bun.spawnSync([process.execPath, "build", "--compile", `--target=bun-${targetName(target)}`, path.join(dir, "probe.js"), "--outfile", path.join(dir, `probe-${targetName(target)}`)], { stdout: "pipe", stderr: "pipe" })
  await rm(dir, { recursive: true, force: true })
  if (!run.success) throw new Error(`could not download the Bun runtime for ${targetName(target)}:\n${run.stdout}${run.stderr}`)
}
