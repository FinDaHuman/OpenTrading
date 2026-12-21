import { createHash } from "node:crypto"
import { readFileSync } from "node:fs"
import { mkdir, readdir, stat, writeFile } from "node:fs/promises"
import path from "node:path"
import type { ModelMessage } from "ai"

/**
 * Các ảnh người dùng đã gửi, được giữ cạnh session để `--resume` trả chúng lại cho model (#344).
 *
 * Dòng JSONL giữ placeholder văn bản mà nó vẫn luôn có (stripImages), nên một bản `ot` cũ hơn và mọi
 * trình đọc file đều thấy như trước đây; dòng này thêm `images`, đặt tên từng ảnh theo
 * sha256 của nó trong `<session>.images/` cạnh file session. Khi nạp, ảnh được đặt lại vào chỗ
 * placeholder của nó; một file bị thiếu hoặc không đọc được thì giữ nguyên placeholder.
 *
 * Chỉ giữ ảnh người dùng đính kèm, không giữ ảnh trong tool result. Mỗi file được ghi một lần (theo
 * hash), riêng tư với người dùng ở nơi OS có mode (thư mục 0700, file 0600; trên Windows thì ACL
 * của chính thư mục dữ liệu được áp dụng). Vượt IMAGE_MAX_BYTES, hoặc vượt SESSION_IMAGES_MAX_BYTES của session,
 * thì ảnh vẫn là placeholder. `sessions.images: false` trong config.json tắt tính năng này.
 */

/** Một ảnh của một mục đã lưu: message chứa nó (0 với dòng `message`) và part của nó. */
export interface ImageRef {
  message: number
  part: number
  sha256: string
  mediaType: string
}

/** Một ảnh tìm thấy trong một lượt, chưa được ghi xuống đĩa. */
export interface PendingImage extends ImageRef {
  bytes: Buffer
}

export const IMAGE_MAX_BYTES = 10 * 1024 * 1024
export const SESSION_IMAGES_MAX_BYTES = 50 * 1024 * 1024

const EXT: Record<string, string> = { "image/png": "png", "image/jpeg": "jpg", "image/jpg": "jpg", "image/gif": "gif", "image/webp": "webp" }
const ext = (mediaType: string) => EXT[mediaType.toLowerCase()] ?? "img"

/** Thư mục ảnh của một session: `2026/09/<id>.jsonl` → `2026/09/<id>.images`. */
export const imagesDirOf = (sessionFile: string) => sessionFile.replace(/\.jsonl$/, "") + ".images"

const fileOf = (dir: string, ref: Pick<ImageRef, "sha256" | "mediaType">) => path.join(dir, `${ref.sha256}.${ext(ref.mediaType)}`)

/** Các byte của một image part mà người dùng đính kèm; undefined với URL hoặc bất cứ thứ gì khác. */
function bytesOf(image: unknown): Buffer | undefined {
  if (image instanceof Uint8Array) return Buffer.from(image)
  if (image instanceof ArrayBuffer) return Buffer.from(new Uint8Array(image))
  if (typeof image !== "string") return undefined
  const data = image.startsWith("data:") ? image.slice(image.indexOf(",") + 1) : image
  // URL không phải thứ chúng ta nắm giữ; base64 là dạng chuỗi duy nhất còn lại.
  if (/^[a-z]+:\/\//i.test(data) || !/^[A-Za-z0-9+/=\s]+$/.test(data.slice(0, 256))) return undefined
  const bytes = Buffer.from(data, "base64")
  return bytes.length > 0 ? bytes : undefined
}

/** Các ảnh của người dùng trong `messages` (index = vị trí trong danh sách), theo thứ tự. */
export function userImages(messages: readonly ModelMessage[]): PendingImage[] {
  const out: PendingImage[] = []
  messages.forEach((m, message) => {
    if (m.role !== "user" || typeof m.content === "string") return
    m.content.forEach((p, part) => {
      if (p.type !== "image") return
      const bytes = bytesOf(p.image)
      if (!bytes || bytes.length > IMAGE_MAX_BYTES) return
      out.push({ message, part, bytes, mediaType: p.mediaType ?? "image/png", sha256: createHash("sha256").update(bytes).digest("hex") })
    })
  })
  return out
}

/** Dung lượng thư mục ảnh của session hiện đang chứa, tính bằng byte (0 khi thư mục chưa tồn tại). */
export async function storedBytes(dir: string): Promise<number> {
  const names = await readdir(dir).catch(() => [] as string[])
  let total = 0
  for (const name of names) total += (await stat(path.join(dir, name)).catch(() => undefined))?.size ?? 0
  return total
}

/**
 * Ghi các ảnh chưa có trên đĩa, trong giới hạn `room` byte; trả về ref của các ảnh đã được
 * lưu (ghi lúc này hoặc trước đó) và số byte đã ghi. Một lần ghi thất bại thì ảnh đó vẫn là
 * placeholder, không bao giờ khiến lượt không được lưu.
 */
export async function writeImages(dir: string, images: readonly PendingImage[], room: number): Promise<{ refs: ImageRef[]; written: number }> {
  const refs: ImageRef[] = []
  let written = 0
  if (images.length === 0) return { refs, written }
  try {
    await mkdir(dir, { recursive: true, mode: 0o700 })
  } catch {
    return { refs, written }
  }
  for (const { bytes, ...ref } of images) {
    const file = fileOf(dir, ref)
    const known = await stat(file).catch(() => undefined)
    if (known?.isFile() && known.size === bytes.length) {
      refs.push(ref)
      continue
    }
    if (written + bytes.length > room) continue
    try {
      await writeFile(file, bytes, { flag: "wx", mode: 0o600 })
      written += bytes.length
      refs.push(ref)
    } catch (error) {
      // Trong lúc đó đã được một lượt khác của session này ghi: cùng các byte, theo hash.
      if ((error as NodeJS.ErrnoException).code === "EEXIST") refs.push(ref)
    }
  }
  return { refs, written }
}

/**
 * Đặt các ảnh đã lưu trở lại thay cho placeholder của chúng (bản sao; `messages` không bị thay đổi). Một ref
 * mà file đã mất, hoặc part không còn là placeholder nữa, thì bị bỏ qua.
 */
export function restoreImages(messages: ModelMessage[], refs: unknown, dir: string): ModelMessage[] {
  if (!Array.isArray(refs) || refs.length === 0) return messages
  const out = [...messages]
  for (const ref of refs as Partial<ImageRef>[]) {
    if (!Number.isInteger(ref.message) || !Number.isInteger(ref.part) || typeof ref.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(ref.sha256) || typeof ref.mediaType !== "string") continue
    const m = out[ref.message!]
    if (!m || m.role !== "user" || typeof m.content === "string") continue
    const placeholder = m.content[ref.part!]
    if (placeholder?.type !== "text") continue
    let bytes: Buffer
    try {
      bytes = readFileSync(fileOf(dir, ref as ImageRef))
    } catch {
      continue
    }
    if (createHash("sha256").update(bytes).digest("hex") !== ref.sha256) continue
    const content = [...m.content]
    content[ref.part!] = { type: "image", image: bytes.toString("base64"), mediaType: ref.mediaType }
    out[ref.message!] = { ...m, content }
  }
  return out
}
