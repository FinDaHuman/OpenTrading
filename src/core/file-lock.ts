import { randomUUID } from "node:crypto"
import { mkdir, open, readFile, rm, stat, utimes, type FileHandle } from "node:fs/promises"
import path from "node:path"

/**
 * Một lock trên `file` dùng chung bởi mọi tiến trình OpenTrading: `<file>.lock`, được tạo độc quyền
 * ("wx"), chứa pid của chủ sở hữu và một token duy nhất cho lần giữ này. Hai TUI (hoặc một TUI và một
 * lần chạy headless) cùng read-modify-write một file JSON nếu không có lock sẽ mỗi bên đọc bản
 * cũ và ghi đè thay đổi của bên kia; phép rename nguyên tử trong writeJson chỉ ngăn được một
 * file ghi dở, không ngăn được một cập nhật bị mất.
 *
 * Chủ sở hữu chạm vào lock mỗi `refreshMs` trong lúc giữ nó. Một lock bị chiếm quyền khi
 * pid của nó không còn, hoặc khi không ai chạm vào nó trong `staleMs` (pid bị tái sử dụng, máy
 * đã ngủ): một chủ sở hữu chậm nhưng vẫn refresh thì không bao giờ bị chiếm quyền. Chờ lâu hơn
 * `timeoutMs` là lỗi, không bao giờ là ghi đè ngầm.
 *
 * Điều còn lại: một chủ sở hữu ngừng refresh (tiến trình bị treo) có thể mất lock trong khi nó
 * vẫn đang chạy. `HeldLock.assertHeld` cho phép nó kiểm tra ngay trước khi commit, để nó thất bại
 * thay vì ghi đè; chỉ còn khoảnh khắc giữa lần kiểm tra đó và commit là còn hở.
 *
 * Trên Windows, một lock mà chủ sở hữu đang xóa vẫn còn trong thư mục một lúc, và mở nó
 * khi đó sẽ thất bại với EPERM (đôi khi EACCES hoặc EBUSY) thay vì EEXIST. Một vấn đề quyền truy cập thật
 * cũng cho các mã giống vậy, nên trên Windows cả hai đều chờ, và chỉ trường hợp kéo dài quá `timeoutMs` mới
 * được báo như vậy. Ở nơi khác các mã đó là lỗi thật và được ném ra ngay.
 */

export interface HeldLock {
  /** Ném lỗi khi một tiến trình khác đã chiếm lock kể từ lúc nó được lấy. */
  assertHeld(): Promise<void>
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

/** Các lần đọc của người giữ lock và lần ghi nội dung lock, gom lại để test có thể làm một cái thất bại (EBUSY) trên mọi OS. */
export const lockFiles = {
  create: (lock: string) => open(lock, "wx"),
  read: (lock: string) => readFile(lock, "utf8"),
  write: (handle: FileHandle, text: string) => handle.writeFile(text),
}

/**
 * Lock có còn là của người giữ này không? "unknown" khi không đọc được file vì một lý do khác
 * ngoài việc nó đã mất (trình quét antivirus hoặc indexer giữ nó trong chốc lát): đó không phải
 * bằng chứng là một tiến trình khác đã chiếm nó.
 */
async function check(lock: string, token: string): Promise<"ours" | "lost" | "unknown"> {
  try {
    return tokenOf(await lockFiles.read(lock)) === token ? "ours" : "lost"
  } catch (error) {
    return (error as { code?: string }).code === "ENOENT" ? "lost" : "unknown"
  }
}

/** `check`, được retry trong thời gian ngắn khi câu trả lời là "unknown". */
async function checkSettled(lock: string, token: string) {
  let state = await check(lock, token)
  for (let attempt = 0; state === "unknown" && attempt < 3; attempt++) {
    await sleep(20 * (attempt + 1))
    state = await check(lock, token)
  }
  return state
}

const tokenOf = (text: string | undefined) => (text ? /"token":"([^"]+)"/.exec(text)?.[1] : undefined)

function alive(pid: number) {
  try {
    process.kill(pid, 0)
    return true
  } catch (error) {
    // EPERM: tiến trình tồn tại, chỉ là mình không có quyền gửi signal cho nó.
    return (error as { code?: string }).code === "EPERM"
  }
}

/**
 * Nội dung và mtime của lock khi nó đã cũ (stale), để việc chiếm quyền có thể kiểm tra không ai đã thay thế nó
 * (nội dung) hoặc refresh nó (mtime) trong lúc đó.
 */
async function staleLock(lock: string, staleMs: number): Promise<{ text: string; mtimeMs: number } | undefined> {
  let text: string
  let mtimeMs: number
  try {
    ;[text, { mtimeMs }] = await Promise.all([readFile(lock, "utf8"), stat(lock)])
  } catch {
    return undefined // đã mất rồi: lần thử tiếp theo sẽ tạo nó
  }
  // Chủ sở hữu còn sống chạm vào lock mỗi refreshMs, nên tuổi này nghĩa là nó đã ngừng từ lâu.
  if (Date.now() - mtimeMs > staleMs) return { text, mtimeMs }
  // Đọc bằng regex: một lock được ghi trước khi có token vẫn parse được.
  const pid = Number(/"pid":(\d+)/.exec(text)?.[1])
  // File rỗng là một lock đang được ghi ngay lúc này, không phải lock đã chết.
  return pid && pid !== process.pid && !alive(pid) ? { text, mtimeMs } : undefined
}

function contended(code: string | undefined) {
  return code === "EEXIST" || (process.platform === "win32" && (code === "EPERM" || code === "EACCES" || code === "EBUSY"))
}

export async function withFileLock<T>(
  file: string,
  run: (lock: HeldLock) => Promise<T>,
  opts: { timeoutMs?: number; staleMs?: number; refreshMs?: number } = {},
): Promise<T> {
  const lock = `${file}.lock`
  const timeoutMs = opts.timeoutMs ?? 10_000
  // Sáu chu kỳ refresh: một chủ sở hữu còn sống không bao giờ trễ đến vậy, và một chủ sở hữu đã chết có pid bị tái sử dụng
  // chặn các bên ghi không lâu hơn so với trước khi có cơ chế refresh.
  const staleMs = opts.staleMs ?? 30_000
  // Nằm gọn trong staleMs, kể cả khi nơi gọi rút ngắn nó (refresh chỉ chạm vào mtime).
  const refreshMs = opts.refreshMs ?? Math.min(5_000, staleMs / 6)
  const token = randomUUID()
  const deadline = Date.now() + timeoutMs
  await mkdir(path.dirname(file), { recursive: true })
  // Lần từ chối gần nhất không phải "lock đã tồn tại": được báo nguyên trạng nếu hết thời gian chờ.
  let refused: unknown
  for (;;) {
    // Một lần chiếm quyền lock cũ đã thất bại trong lần thử này: được báo nếu hết thời gian chờ ở đó.
    let blocked: Error | undefined
    try {
      const handle = await lockFiles.create(lock)
      try {
        await lockFiles.write(handle, JSON.stringify({ pid: process.pid, at: Date.now(), token }))
      } catch (error) {
        // Một lock rỗng được mọi bên khác đọc là "đang được ghi": xóa nó đi thay vì chặn họ.
        try {
          await handle.close()
        } finally {
          await rm(lock, { force: true })
        }
        throw error
      }
      await handle.close()
      break
    } catch (error) {
      const code = (error as { code?: string }).code
      if (!contended(code)) throw error
      // Windows: một lock vừa bị xóa trong khi một tiến trình khác vẫn đang mở nó sẽ ở trạng thái "delete
      // pending" một lúc, và tạo lại nó sẽ thất bại với EPERM/EACCES/EBUSY.
      refused = code === "EEXIST" ? undefined : error
    }
    const stale = refused === undefined ? await staleLock(lock, staleMs) : undefined
    if (stale !== undefined) {
      // Chỉ lock của chủ sở hữu đã chết mới bị xóa: lock mà một tiến trình khác vừa tạo (nội dung khác) hoặc
      // một chủ sở hữu đến muộn vừa refresh (mtime mới hơn, đọc sau nội dung) thì được để yên.
      const now = await lockFiles.read(lock).catch(() => undefined)
      const touched = await stat(lock).then((s) => s.mtimeMs, () => undefined)
      if (now === stale.text && touched === stale.mtimeMs) {
        // Thua trong cuộc chiếm quyền với một tiến trình khác cũng có thể thất bại ở đây (Bun trên Windows: EFAULT): lần
        // thử đó chờ như mọi lần khác, nên hạn chót bên dưới vẫn kết thúc vòng lặp.
        const removed = await rm(lock, { force: true }).then(
          () => true,
          (error: Error) => ((blocked = error), false),
        )
        if (removed) continue
      }
    }
    if (Date.now() > deadline) {
      if (refused !== undefined) throw refused
      if (blocked) throw blocked
      throw new Error(
        `Không ghi được ${file}: một tiến trình OpenTrading khác đang giữ khoá ${lock} quá ${Math.round(timeoutMs / 1000)}s. Thử lại sau; nếu không còn OpenTrading nào chạy thì xoá file khoá đó.`,
      )
    }
    await sleep(10 + Math.random() * 40)
  }

  let lost = false
  let refreshing = false
  const timer = setInterval(async () => {
    if (refreshing || lost) return
    refreshing = true
    try {
      const state = await check(lock, token)
      // "unknown": bỏ qua nhịp này, nhịp tiếp theo sẽ thử lại.
      if (state === "lost") {
        lost = true
        clearInterval(timer)
      } else if (state === "ours") {
        const now = new Date()
        await utimes(lock, now, now).catch(() => {})
      }
    } finally {
      refreshing = false
    }
  }, refreshMs)
  // Việc refresh không được giữ cho một tiến trình còn sống khi nó đã xong mọi việc khác.
  timer.unref?.()

  const held: HeldLock = {
    assertHeld: async () => {
      const state = lost ? "lost" : await checkSettled(lock, token)
      if (state === "ours") return
      if (state === "unknown") {
        // Không phải bằng chứng bị chiếm quyền, nhưng cũng không phải bằng chứng sở hữu: từ chối thay vì ghi đè.
        throw new Error(`Không ghi được ${file}: không đọc được khoá ${lock} để kiểm, thay đổi chưa được lưu. Thử lại.`)
      }
      lost = true
      throw new Error(`Không ghi được ${file}: khoá ${lock} đã bị tiến trình khác chiếm, thay đổi chưa được lưu. Thử lại.`)
    },
  }
  try {
    return await run(held)
  } finally {
    clearInterval(timer)
    // Lock của tiến trình khác (nó đã chiếm lock của mình) được để yên; lock vẫn không đọc được sau các
    // lần retry cũng được để yên, và sẽ bị xóa khi không còn được refresh nữa (staleMs).
    if ((await checkSettled(lock, token)) === "ours") await rm(lock, { force: true })
  }
}
