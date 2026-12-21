import { NPM_PACKAGE, REPO } from "../src/core/update"
import { TARGETS, targetName } from "./targets"

/**
 * Đặt release.yml làm npm trusted publisher (OIDC, không cần token) cho mọi package mà bản release phát hành.
 * Một publisher không publish lần nào trong vòng 2 ngày kể từ khi thiết lập sẽ hết hạn, nên hãy chạy script này ngay
 * trước một bản release (docs/release.md).
 *
 * Cách chạy (npm >= 11.15, sau khi `npm login` với 2FA của tài khoản):
 *   bun scripts/npm-trust.ts         in ra các lệnh
 *   bun scripts/npm-trust.ts --yes   chạy các lệnh đó
 */
const names = [NPM_PACKAGE, ...TARGETS.map((t) => `opentrading-${targetName(t)}`)]
const failed: string[] = []
for (const name of names) {
  const args = ["trust", "github", name, "--file", "release.yml", "--repo", REPO, "--allow-publish", "--yes"]
  console.log(`npm ${args.join(" ")}`)
  if (!process.argv.includes("--yes")) continue
  // Kế thừa stdio: lệnh đầu tiên sẽ hỏi 2FA trên trình duyệt (chọn "skip for 5 minutes" ở đó).
  const run = Bun.spawnSync([process.platform === "win32" ? "npm.cmd" : "npm", ...args], { stdio: ["inherit", "inherit", "inherit"] })
  if (!run.success) failed.push(name)
  await Bun.sleep(2000) // lời khuyên của npm khi thiết lập nhiều package
}
if (failed.length) {
  console.error(`\nFailed: ${failed.join(", ")}\nOne that already has a publisher: npm trust list <package>, then npm trust revoke <package> --id=<id>.`)
  process.exit(1)
}
