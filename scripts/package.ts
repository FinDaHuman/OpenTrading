import { mkdir } from "node:fs/promises"
import path from "node:path"
import { TARGETS, archiveName, targetName } from "./targets"

/**
 * Nén mọi dist/opentrading-<target>/bin đã build thành dist/release/opentrading-<target>.zip
 * (Windows, macOS) hoặc .tar.gz (Linux), với binary nằm ở gốc file nén. Chạy sau
 * scripts/build.ts trên cùng runner; job release thêm SHA256SUMS cho tất cả các file đó.
 * Cách chạy: bun scripts/package.ts
 */

const root = path.resolve(import.meta.dir, "..")
const out = path.join(root, "dist", "release")
await mkdir(out, { recursive: true })

let count = 0
for (const target of TARGETS) {
  const bin = path.join(root, "dist", `opentrading-${targetName(target)}`, "bin")
  const exe = target.os === "windows" ? "opentrading.exe" : "opentrading"
  if (!(await Bun.file(path.join(bin, exe)).exists())) continue
  const archive = path.join(out, archiveName(target))
  await Bun.file(archive).delete().catch(() => {})
  const command =
    process.platform === "win32"
      ? // bsdtar có sẵn của Windows ghi được cả hai định dạng (-a chọn theo tên file); GNU tar của Git trên PATH
        // không làm được zip lẫn đường dẫn D:\. NTFS không có exec bit: các install script sẽ chmod.
        [path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe"), "-a", "-cf", archive, "-C", bin, exe]
      : target.os === "linux"
        ? ["tar", "-czf", archive, "-C", bin, exe]
        : ["zip", "-j", "-q", archive, path.join(bin, exe)]
  const run = Bun.spawnSync(command, { stdout: "inherit", stderr: "inherit" })
  if (!run.success) throw new Error(`archiving ${targetName(target)} failed`)
  console.log(`packed ${path.relative(root, archive)}`)
  count++
}
if (count === 0) throw new Error("nothing to package: run scripts/build.ts first")
