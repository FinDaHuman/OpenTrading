import { createHash } from "node:crypto"
import { readdir } from "node:fs/promises"
import path from "node:path"

/**
 * Ghi <dir>/SHA256SUMS cho mọi archive opentrading-* trong <dir>, theo định dạng `sha256sum`
 * ("<hex>  <name>"), là thứ mà install.sh, install.ps1 và `opentrading update` kiểm tra.
 * Cách chạy: bun scripts/checksums.ts dist/release
 */
const dir = path.resolve(process.argv[2] ?? "dist/release")
const names = (await readdir(dir)).filter((n) => n.startsWith("opentrading-")).sort()
if (names.length === 0) throw new Error(`no opentrading-* archives in ${dir}`)
const lines: string[] = []
for (const name of names) {
  const hash = createHash("sha256")
  for await (const chunk of Bun.file(path.join(dir, name)).stream()) hash.update(chunk)
  lines.push(`${hash.digest("hex")}  ${name}`)
}
await Bun.write(path.join(dir, "SHA256SUMS"), `${lines.join("\n")}\n`)
console.log(lines.join("\n"))
