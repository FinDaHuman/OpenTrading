import { chmod, mkdir, readFile, rename, rm, writeFile } from "node:fs/promises"
import path from "node:path"
import { withFileLock } from "./file-lock"

/** Văn bản JSON theo cách trình soạn thảo lưu: Notepad và PowerShell 5 đặt UTF-8 BOM ở đầu, thứ mà JSON.parse từ chối. */
export const stripBom = (text: string) => (text.charCodeAt(0) === 0xfeff ? text.slice(1) : text)

export async function readJson<T>(file: string, fallback: T): Promise<T> {
  try {
    return JSON.parse(stripBom(await readFile(file, "utf8"))) as T
  } catch {
    return fallback
  }
}

/** Một file bị handle khác mở trong chốc lát trên Windows (một trình đọc, một lần quét antivirus). */
const busy = (error: unknown) => ["EPERM", "EBUSY", "EACCES"].includes((error as { code?: string }).code ?? "")
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

/**
 * Đọc một đối tượng JSON sắp được thay đổi rồi ghi lại. Khác với readJson, chỉ
 * file bị thiếu mới tính là `fallback`: một file bị khóa, không đọc được, không phải JSON hoặc không phải
 * đối tượng thì throw, để một lần lưu không bao giờ thay thế thứ nó không đọc được (codex config/edit.rs cũng
 * làm vậy). File bị khóa trong thời gian ngắn được retry, như writeJson làm.
 */
export async function readJsonForUpdate<T extends object>(file: string, fallback: T): Promise<T> {
  let text: string
  for (let attempt = 0; ; attempt++) {
    try {
      text = await readFile(file, "utf8")
      break
    } catch (error) {
      const code = (error as { code?: string }).code
      if (code === "ENOENT") return fallback
      if (attempt < 9 && busy(error)) {
        await sleep(20 * (attempt + 1))
        continue
      }
      throw unreadable(file, code ?? (error instanceof Error ? error.message : String(error)))
    }
  }
  let value: unknown
  try {
    value = JSON.parse(stripBom(text))
  } catch {
    throw unreadable(file, "JSON lỗi")
  }
  if (!value || typeof value !== "object" || Array.isArray(value)) throw unreadable(file, "không phải object JSON")
  return value as T
}

const unreadable = (file: string, why: string) =>
  new Error(`Không đọc được ${file} (${why}): chưa ghi để không mất dữ liệu cũ. Sửa hoặc xoá file này.`)

/** Thao tác rename mà writeJson retry; một điểm nối để test có thể làm một lần thử thất bại với EBUSY trên mọi OS. */
export const jsonFiles = {
  rename: (from: string, to: string) => rename(from, to),
}

/**
 * Ghi qua một file tạm + rename để crash giữa lúc ghi không bao giờ để lại nửa file JSON.
 * `beforeCommit` (assertHeld của một file lock) chạy trước mỗi lần thử rename: khi nó throw,
 * file tạm bị xóa và file đích được giữ nguyên như cũ.
 */
export async function writeJson(
  file: string,
  value: unknown,
  secret = false,
  opts: { beforeCommit?: () => Promise<void> } = {},
) {
  await mkdir(path.dirname(file), { recursive: true })
  const tmp = `${file}.${process.pid}.${Math.random().toString(36).slice(2)}.tmp`
  try {
    await writeFile(tmp, JSON.stringify(value, null, 2) + "\n", { encoding: "utf8", mode: secret ? 0o600 : 0o644 })
    if (secret && process.platform !== "win32") await chmod(tmp, 0o600)
  } catch (error) {
    // Một bản sao tạm ghi dở cũng bị xóa (mọi lỗi bên dưới cũng xóa nó).
    await rm(tmp, { force: true })
    throw error
  }
  // Windows từ chối thay thế một file bị handle khác mở trong chốc lát (một trình đọc, một
  // lần quét antivirus): EPERM/EBUSY. Retry trong thời gian ngắn thay vì làm lần lưu thất bại. Lock có thể
  // bị mất trong lúc chờ, vì vậy có phần kiểm tra bên trong vòng lặp.
  for (let attempt = 0; ; attempt++) {
    if (opts.beforeCommit) {
      try {
        await opts.beforeCommit()
      } catch (error) {
        await rm(tmp, { force: true })
        throw error
      }
    }
    try {
      return await jsonFiles.rename(tmp, file)
    } catch (error) {
      if (attempt >= 9 || !busy(error)) {
        // Không bao giờ để lại bản sao tạm: với auth.json nó chứa key.
        await rm(tmp, { force: true }).catch(() => {})
        throw error
      }
      await sleep(20 * (attempt + 1))
    }
  }
}

const updates = new Map<string, Promise<unknown>>()

/**
 * Đọc-sửa-ghi một file JSON: theo thứ tự trong tiến trình này, dưới một file lock giữa các
 * tiến trình (file-lock.ts), từ những gì có trên đĩa bên trong lock, và không bao giờ ghi đè một file
 * không đọc được (readJsonForUpdate). Resolve với những gì đã được ghi.
 */
export function updateJson<T extends object>(file: string, fallback: T, change: (current: T) => T, opts: { secret?: boolean } = {}): Promise<T> {
  const run = (updates.get(file) ?? Promise.resolve())
    .catch(() => {})
    .then(() =>
      withFileLock(file, async (lock) => {
        const next = change(await readJsonForUpdate(file, fallback))
        // Kiểm tra lại lock ngay trước khi rename: một lock bị chiếm trong lúc ta chờ thì không được ghi đè.
        await writeJson(file, next, opts.secret, { beforeCommit: lock.assertHeld })
        return next
      }),
    )
  updates.set(file, run)
  return run
}
