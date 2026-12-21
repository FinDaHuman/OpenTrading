import { existsSync, mkdirSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs"
import path from "node:path"
import { compiled, prebundled } from "./build-info"
import { dataDir } from "./home"

/**
 * Nơi đọc các file mà OpenTrading đóng gói kèm (skills/, agents/, prompts/, market/).
 *
 * Chạy từ mã nguồn: chính bản checkout. Trong binary build bởi scripts/build.ts thì không có checkout:
 * các file được biên dịch vào (OPENTRADING_ASSETS) và ghi ra một lần cho mỗi phiên bản vào
 * ~/.opentrading/bundled/<version>-<hash>/, vì các loader duyệt thư mục thật (readdir,
 * realpath, các file phụ của một skill).
 */

// Do scripts/build.ts gán bằng `define`; không có khi chạy từ mã nguồn.
declare const OPENTRADING_ASSETS: Record<string, string> | undefined
declare const OPENTRADING_ASSETS_ID: string | undefined

const MARK = ".complete"

/**
 * Ghi `assets` vào `<base>/<id>/` trừ khi đã có sẵn một bản đầy đủ ở đó; trả về thư mục đó.
 * Ghi vào thư mục tạm rồi đổi tên, nên crash không bao giờ để lại bản dở dang trông như đã xong.
 * Bản cũ mới nhất được giữ lại (một session của phiên bản trước có thể vẫn đang mở và đọc
 * skill của nó); các bản cũ hơn bị xóa.
 */
export function materialize(assets: Record<string, string>, id: string, base: string): string {
  const target = path.join(base, id)
  if (!existsSync(path.join(target, MARK))) {
    // Không phải bản của ta để giữ (bản mà ai đó xóa rỗng bằng tay): lệnh đổi tên bên dưới cần tên này trống.
    rmSync(target, { recursive: true, force: true })
    const tmp = path.join(base, `.tmp-${id}-${process.pid}-${Date.now()}`)
    for (const [rel, text] of Object.entries(assets)) {
      const file = path.join(tmp, rel)
      mkdirSync(path.dirname(file), { recursive: true })
      writeFileSync(file, text)
    }
    writeFileSync(path.join(tmp, MARK), id)
    try {
      renameSync(tmp, target)
    } catch (error) {
      rmSync(tmp, { recursive: true, force: true })
      // Một tiến trình khác đã thắng cuộc đua (Windows không bao giờ đổi tên đè lên thư mục đã tồn tại).
      if (!existsSync(path.join(target, MARK))) throw error
    }
  }
  prune(base, id)
  return target
}

function prune(base: string, keep: string) {
  const now = Date.now()
  const copies: { name: string; time: number }[] = []
  for (const name of readdirSync(base)) {
    const dir = path.join(base, name)
    try {
      if (name.startsWith(".tmp-")) {
        // Bị bỏ lại do crash; một tiến trình đang ghi sẽ xong trong chưa tới một giờ.
        if (now - statSync(dir).mtimeMs > 3_600_000) rmSync(dir, { recursive: true, force: true })
        continue
      }
      if (name !== keep) copies.push({ name, time: statSync(path.join(dir, MARK)).mtimeMs })
    } catch {
      // không phải của ta hoặc đã bị xóa
    }
  }
  for (const old of copies.sort((a, b) => b.time - a.time).slice(1)) {
    try {
      rmSync(path.join(base, old.name), { recursive: true, force: true })
    } catch {
      // vẫn đang được dùng (Windows): lần khởi động sau sẽ thử lại
    }
  }
}

/** Thư mục chứa skills/, agents/, prompts/ và market/. */
export const BUNDLED_ROOT = compiled
  ? materialize(OPENTRADING_ASSETS!, OPENTRADING_ASSETS_ID!, path.join(dataDir(), "bundled"))
  : // Từ mã nguồn thì file này nằm ở src/core/; trong bundle của các shim mọi module nằm ở
    // node_modules/.opentrading-dev/<key>/ (src/cli/dev-launch.ts).
    path.resolve(import.meta.dir, prebundled ? "../../.." : "../..")
