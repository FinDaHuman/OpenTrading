import { MemoryStoreError, storeError } from "../store/errors"
import { openMemoryStore, type MemoryStore } from "../store/open"
import { createNotebookAdmin, grantNotebookAdmin } from "./admin"
import { NotebookMemory, type NotebookSource } from "./provider"

/**
 * Mở notebook store và trao ra hai mặt của nó: provider (hướng về model, chỉ có đường đọc đã được
 * policy kiểm tra) và, cho màn hình /memory, việc đọc và xóa của người dùng. Một store mở thất bại
 * vẫn cho ra một provider, ở state lỗi nói rõ lý do trên mọi kênh; file không bao giờ bị động tới.
 */

export interface NotebookOptions {
  now?: () => Date
  /** Thời gian chờ khóa cho lần mở đầu tiên (mặc định: 1 s của store). */
  busyTimeoutMs?: number
  /** Thời gian chờ khóa khi retry một lần mở thất bại vì bận; ngắn, vì nó chạy ở đầu một lượt. */
  retryBusyTimeoutMs?: number
}

const RETRY_BUSY_MS = 200

export function openNotebook(file: string, opts: NotebookOptions = {}): NotebookMemory {
  let store: MemoryStore | undefined
  let error: MemoryStoreError | undefined
  let closed = false

  const open = (busyTimeoutMs: number | undefined) => {
    try {
      store = openMemoryStore(file, { now: opts.now, busyTimeoutMs })
      error = undefined
    } catch (e) {
      store = undefined
      error = e instanceof MemoryStoreError ? e : storeError(e)
    }
  }
  open(opts.busyTimeoutMs)

  // Closure trên store: ai giữ `source` có thể chạm tới cổng kiểm tra, không bao giờ tới phần ghi.
  const source: NotebookSource = Object.freeze({
    path: file,
    gate: () => store?.gate,
    changed: () => store?.changed() ?? false,
    problem: () => error,
    closed: () => closed,
    retryIfBusy() {
      // Chỉ "busy" tự qua đi (một cửa sổ khác đang migrate store); một schema mới hơn, một file lạ hoặc
      // bị hỏng vẫn giữ nguyên cho tới khi người dùng hành động, nên retry mỗi lượt chỉ lặp lại lỗi.
      if (!closed && !store && error?.kind === "busy") open(opts.retryBusyTimeoutMs ?? RETRY_BUSY_MS)
    },
    fail(e: unknown) {
      const failure = e instanceof MemoryStoreError ? e : storeError(e)
      // Đóng ngay để Windows nhả file; mở lại là quyết định của người dùng (hoặc lần retry khi bận tiếp theo).
      store?.close()
      store = undefined
      error = failure
      return failure
    },
    close() {
      closed = true
      store?.close()
      store = undefined
    },
  })
  const provider = new NotebookMemory(source)
  grantNotebookAdmin(
    provider,
    createNotebookAdmin({
      path: file,
      reader: () => store?.reader,
      writer: () => store?.writer,
      problem: () => error,
      closed: () => closed,
    }),
  )
  return provider
}
