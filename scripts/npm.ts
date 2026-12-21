import { chmod, copyFile, mkdir, readdir, rm } from "node:fs/promises"
import path from "node:path"
import pkg from "../package.json"
import { NPM_PACKAGE } from "../src/core/update"
import { trustedPublisher, waitForNpm } from "./npm-registry"
import { TARGETS, archiveName, targetName, type Target } from "./targets"

/**
 * Các package npm, theo cách opencode phát hành binary của nó: mỗi nền tảng một package
 * (`opentrading-<target>`, có `os`/`cpu` để npm chỉ cài những package khớp) và
 * package `@findahuman/opentrading` phụ thuộc tùy chọn (optional) vào tất cả chúng; các lệnh `opentrading` và `ot` của nó
 * là một launcher Node nhỏ chạy binary khớp với máy (scripts/npm/launcher.cjs). opencode thì đặt
 * binary vào chỗ bằng postinstall, nhưng npm 12 mặc định chặn các install script.
 *
 * Cách chạy:
 *   bun scripts/npm.ts                       đóng gói từ dist/opentrading-<target>/bin (bun run build)
 *   bun scripts/npm.ts --archives release    đóng gói từ các file nén release (.zip / .tar.gz)
 *   thêm --publish để publish (bỏ qua các phiên bản đã có trên npm; trusted publishing hoặc NODE_AUTH_TOKEN, --provenance
 *   trong CI) và chờ đến khi npm phục vụ chúng: các package nền tảng trước khi package chính được phát hành, rồi đến package chính
 * Đầu ra: dist/npm/<package>/ và dist/npm/<package>-<version>.tgz
 */

const root = path.resolve(import.meta.dir, "..")
const out = path.join(root, "dist", "npm")
const archives = process.argv.includes("--archives") ? path.resolve(process.argv[process.argv.indexOf("--archives") + 1] ?? "") : undefined
const publish = process.argv.includes("--publish")
const version = process.env.OPENTRADING_BUILD_VERSION ?? pkg.version
const NODE_OS = { windows: "win32", linux: "linux", darwin: "darwin" } as const

const npm = (args: string[], cwd: string) => {
  const run = Bun.spawnSync([process.platform === "win32" ? "npm.cmd" : "npm", ...args], { cwd, stdout: "pipe", stderr: "pipe" })
  return { ok: run.success, text: `${run.stdout}${run.stderr}`.trim() }
}

await rm(out, { recursive: true, force: true })
await mkdir(out, { recursive: true })

const common = {
  version,
  license: pkg.license,
  repository: pkg.repository,
  homepage: "https://github.com/FinDaHuman/OpenTrading#readme",
}

const platforms: Record<string, string> = {}
for (const target of TARGETS) {
  const name = `opentrading-${targetName(target)}`
  const exe = target.os === "windows" ? "opentrading.exe" : "opentrading"
  const dir = path.join(out, name)
  await mkdir(path.join(dir, "bin"), { recursive: true })
  if (!(await binaryInto(target, path.join(dir, "bin"), exe))) {
    await rm(dir, { recursive: true, force: true })
    continue
  }
  if (target.os !== "windows") await chmod(path.join(dir, "bin", exe), 0o755)
  await Bun.write(
    path.join(dir, "package.json"),
    JSON.stringify({ name, description: `OpenTrading binary for ${targetName(target)}`, ...common, os: [NODE_OS[target.os]], cpu: [target.arch], preferUnplugged: true }, null, 2),
  )
  await copyFile(path.join(root, "LICENSE"), path.join(dir, "LICENSE"))
  platforms[name] = version
}
if (Object.keys(platforms).length === 0) throw new Error("no binaries found: run bun run build, or pass --archives <dir>")

const main = path.join(out, "opentrading")
await mkdir(path.join(main, "bin"), { recursive: true })
await copyFile(path.join(import.meta.dir, "npm", "launcher.cjs"), path.join(main, "bin", "opentrading.cjs"))
await chmod(path.join(main, "bin", "opentrading.cjs"), 0o755)
await copyFile(path.join(root, "LICENSE"), path.join(main, "LICENSE"))
await Bun.write(
  path.join(main, "README.md"),
  `# OpenTrading\n\nTerminal AI harness for researching Vietnamese equities. See https://github.com/FinDaHuman/OpenTrading#readme\n\n\`\`\`shell\nnpm i -g @findahuman/opentrading\not\n\`\`\`\n`,
)
await Bun.write(
  path.join(main, "package.json"),
  JSON.stringify(
    {
      name: NPM_PACKAGE,
      description: pkg.description,
      ...common,
      bin: { opentrading: "bin/opentrading.cjs", ot: "bin/opentrading.cjs" },
      engines: { node: ">=18" },
      os: ["win32", "darwin", "linux"],
      cpu: ["x64", "arm64"],
      optionalDependencies: platforms,
    },
    null,
    2,
  ),
)

// Các package nền tảng đi trước, và không chỉ được chấp nhận mà phải được phục vụ: package chính là thứ `npm i -g`
// và thông báo cập nhật nhìn thấy, nên nó không bao giờ được trỏ tới các phiên bản npm còn chưa có.
for (const name of [...Object.keys(platforms), NPM_PACKAGE]) {
  const dir = name === NPM_PACKAGE ? main : path.join(out, name)
  const packed = npm(["pack", "--pack-destination", out], dir)
  if (!packed.ok) throw new Error(`npm pack ${name}: ${packed.text}`)
  console.log(`packed ${name}@${version}`)
  if (!publish) continue
  if (name === NPM_PACKAGE) await waitForNpm(Object.keys(platforms), version)
  if (npm(["view", `${name}@${version}`, "version"], dir).ok) {
    console.log(`  already on npm: ${name}@${version}`)
    continue
  }
  const pub = npm(["publish", "--access", "public", ...(process.env.CI ? ["--provenance"] : [])], dir)
  if (!pub.ok) throw new Error(`npm publish ${name}: ${pub.text}`)
  console.log(`  published ${name}@${version}`)
}
if (publish) {
  await waitForNpm([NPM_PACKAGE], version, { latest: true })
  // npm lặng lẽ fallback về token khi OIDC bị từ chối, nên cần báo rõ đã dùng cách nào.
  for (const name of [...Object.keys(platforms), NPM_PACKAGE]) {
    if ((await trustedPublisher(name, version)) === false) {
      console.log(`::warning::${name}@${version} was published with a token, not by the trusted publisher (docs/release.md)`)
    }
  }
}

/** Sao chép binary cho `target` vào `binDir` từ thư mục build hoặc từ một file nén release. */
async function binaryInto(target: Target, binDir: string, exe: string): Promise<boolean> {
  if (!archives) {
    const built = path.join(root, "dist", `opentrading-${targetName(target)}`, "bin", exe)
    if (!(await Bun.file(built).exists())) return false
    await copyFile(built, path.join(binDir, exe))
    return true
  }
  const archive = path.join(archives, archiveName(target))
  if (!(await Bun.file(archive).exists())) return false
  const tar = process.platform === "win32" ? path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar"
  // bsdtar (Windows, macOS) đọc được cả zip; GNU tar trên Linux thì không.
  const command = archive.endsWith(".zip") && process.platform === "linux" ? ["unzip", "-q", "-o", archive, "-d", binDir] : [tar, "-xf", archive, "-C", binDir]
  const run = Bun.spawnSync(command, { stdout: "ignore", stderr: "pipe" })
  if (!run.success) throw new Error(`extracting ${archive}: ${run.stderr}`)
  return (await readdir(binDir)).includes(exe)
}
