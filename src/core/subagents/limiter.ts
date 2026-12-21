/**
 * Số subagent chạy cùng lúc (config subagents.maxConcurrent). Khi vượt giới hạn, subagent mới
 * chờ theo thứ tự FIFO thay vì thất bại (Codex và Claude Code từ chối; người dùng đã chọn xếp
 * hàng). Subagent foreground và background dùng chung một limiter.
 */
export class Limiter {
  private running = 0
  private waiters: { resolve: (release: () => void) => void; cleanup: () => void }[] = []
  private listeners = new Set<() => void>()

  constructor(private max: () => number) {}

  stats() {
    return { running: this.running, waiting: this.waiters.length, max: this.limit() }
  }

  onChange(listener: () => void) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  /** Resolve với một hàm giải phóng khi có slot trống; reject nếu `signal` bị abort trước. */
  acquire(signal?: AbortSignal): Promise<() => void> {
    if (signal?.aborted) return Promise.reject(new Error("Cancelled."))
    if (this.waiters.length === 0 && this.running < this.limit()) return Promise.resolve(this.take())
    return new Promise((resolve, reject) => {
      const onAbort = () => {
        this.waiters = this.waiters.filter((w) => w !== waiter)
        reject(new Error("Cancelled."))
        this.emit()
      }
      const waiter = { resolve, cleanup: () => signal?.removeEventListener("abort", onAbort) }
      signal?.addEventListener("abort", onAbort, { once: true })
      this.waiters.push(waiter)
      this.emit()
    })
  }

  /** Khởi động các waiter khi còn slot trống. Gọi sau khi giới hạn thay đổi; hạ giới hạn không bao giờ dừng các agent đang chạy. */
  drain() {
    while (this.waiters.length > 0 && this.running < this.limit()) {
      const waiter = this.waiters.shift()!
      waiter.cleanup()
      waiter.resolve(this.take())
    }
    this.emit()
  }

  private limit() {
    const n = Math.floor(this.max())
    return Number.isFinite(n) && n >= 1 ? n : 1
  }

  private take() {
    this.running++
    let released = false
    this.emit()
    return () => {
      if (released) return
      released = true
      this.running--
      this.drain()
    }
  }

  private emit() {
    for (const listener of this.listeners) listener()
  }
}
