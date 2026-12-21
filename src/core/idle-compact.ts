import type { Config } from "./config"

/**
 * Nén khi rảnh (todo 33d), theo Claude Code 2.1.299: một cuộc hội thoại dài bị bỏ không sẽ được
 * tóm tắt trước tin nhắn tiếp theo, để tin nhắn đó không phải gửi lại toàn bộ. Claude Code
 * chờ ~54 phút vì prompt cache của nó sống một giờ; cache ngầm định của Gemini và
 * cache trong bộ nhớ của OpenAI chỉ kéo dài vài phút, nên ở đây mặc định là 15.
 */
export const IDLE_COMPACT_MINUTES = 15
export const IDLE_COMPACT_MIN_TOKENS = 200_000
/** Các giá trị mà dòng /config xoay vòng qua (0 = tắt). */
export const IDLE_COMPACT_CHOICES = [15, 30, 54, 0] as const

export interface IdleCompactSettings {
  /** 0 = tắt. */
  minutes: number
  minTokens: number
}

export function idleCompactSettings(config: Pick<Config, "idleCompact" | "autoCompact">): IdleCompactSettings {
  const minutes = config.idleCompact?.minutes
  const minTokens = config.idleCompact?.minTokens
  return {
    minutes: config.autoCompact === "off" ? 0 : typeof minutes === "number" && minutes >= 0 ? Math.round(minutes) : IDLE_COMPACT_MINUTES,
    minTokens: typeof minTokens === "number" && minTokens > 0 ? minTokens : IDLE_COMPACT_MIN_TOKENS,
  }
}

type Timers = { set: (fn: () => void, ms: number) => unknown; clear: (handle: unknown) => void }

const realTimers: Timers = {
  set: (fn, ms) => {
    const handle = setTimeout(fn, ms)
    // Việc chờ người dùng không bao giờ giữ tiến trình sống.
    ;(handle as { unref?: () => void }).unref?.()
    return handle
  },
  clear: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
}

/** Một callback "người dùng đã vắng mặt lâu như thế này" đang chờ; TUI quyết định nó làm gì. */
export class IdleTimer {
  private handle: unknown
  private ms = 0
  private fire: (() => void) | undefined

  constructor(private timers: Timers = realTimers) {}

  get armed() {
    return this.handle !== undefined
  }

  /** Gọi `fire` một lần sau `ms` không có hoạt động; thay thế callback đang chờ nếu có. */
  arm(ms: number, fire: () => void) {
    this.disarm()
    if (!(ms > 0)) return
    this.ms = ms
    this.fire = fire
    this.handle = this.timers.set(() => {
      this.handle = undefined
      fire()
    }, ms)
  }

  /** Có hoạt động (một lần nhấn phím): timer đang chờ được bắt đầu lại; nếu không có thì không khởi tạo timer nào. */
  poke() {
    if (this.handle !== undefined && this.fire) this.arm(this.ms, this.fire)
  }

  /** Chạy callback đang chờ ngay thay vì đợi (cho test); false khi không có callback nào đang chờ. */
  fireNow(): boolean {
    const fire = this.fire
    if (this.handle === undefined || !fire) return false
    this.disarm()
    fire()
    return true
  }

  disarm() {
    if (this.handle !== undefined) this.timers.clear(this.handle)
    this.handle = undefined
  }
}
