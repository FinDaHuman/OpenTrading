import { afterAll } from "bun:test"
import { mkdtempSync } from "node:fs"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"

/**
 * Các thư mục tạm được xóa khi file test gọi nó kết thúc. Trước đây mỗi lần chạy đầy đủ để lại 14 thư mục trong
 * thư mục temp của hệ thống (hàng nghìn sau vài tuần).
 *
 * Gọi nó ở đầu file: điều đó đăng ký việc dọn dẹp cho file này. (Một hook được đăng ký ở
 * cấp top level của chính module này sẽ chỉ thuộc về file đầu tiên nạp nó khi `bun test`
 * chạy không có --parallel, vì khi đó các file dùng chung một module registry.) Các thư mục vẫn còn đang mở
 * ở nơi khác (một file SQLite trên Windows) được để lại, không gây lỗi.
 */
export function tempDirs() {
  const made: string[] = []
  afterAll(async () => {
    await Promise.all(made.splice(0).map((dir) => rm(dir, { recursive: true, force: true, maxRetries: 3 }).catch(() => {})))
  })
  return {
    /** Một thư mục mới dưới thư mục temp của hệ thống, có tên `<prefix>XXXXXX`. */
    async make(prefix: string) {
      const dir = await mkdtemp(path.join(os.tmpdir(), prefix))
      made.push(dir)
      return dir
    },
    makeSync(prefix: string) {
      const dir = mkdtempSync(path.join(os.tmpdir(), prefix))
      made.push(dir)
      return dir
    },
  }
}

/**
 * Xóa một thư mục tạm mà test đã tạo, và không gì khác: "" hoặc một đường dẫn ngoài thư mục temp của hệ thống
 * được để yên. `rm("", { recursive: true })` của Bun làm rỗng thư mục hiện tại, tức bản checkout đang được
 * test: đó là điều một after hook đã làm khi `mkdtemp` trong before hook của nó thất bại (TEMP trỏ vào hư không).
 */
export async function removeTempDir(dir: string, opts: { maxRetries?: number; retryDelay?: number } = {}) {
  const root = path.resolve(os.tmpdir()) + path.sep
  if (!dir || !path.resolve(dir).startsWith(root)) return
  await rm(dir, { recursive: true, force: true, ...opts })
}
