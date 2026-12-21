import { createEffect, createSignal, onCleanup, type Accessor } from "solid-js"

/**
 * Một timer cho mỗi khoảng thời gian, dùng chung cho mọi animation và đếm ngược trong TUI (spinner,
 * thời gian đã trôi qua, đếm ngược retry), thay vì mỗi dòng một setInterval. Một ticker chỉ chạy khi
 * có thứ gì đó trên màn hình đăng ký theo dõi nó và không bao giờ giữ process sống (unref).
 */

let read: () => number = Date.now

/** Thời gian mà TUI hiển thị; test thay nó bằng {@link setClockForTests}. */
export const now = () => read()

/** Phím Enter đến sớm như thế này sau khi một thẻ hoặc prompt nhận phím là dành cho prompt bên dưới nó. */
export const ENTER_GRACE_MS = 400

/**
 * Gọi khi thẻ được mount; kết quả cho biết Enter có còn trong thời gian ân hạn hay không. Được đọc
 * theo đồng hồ của TUI, nên test vượt qua nó bằng {@link setClockForTests} thay vì phải sleep.
 */
export function enterGrace(ms = ENTER_GRACE_MS): () => boolean {
  const shownAt = now()
  return () => now() - shownAt < ms
}

interface Ticker {
  value: Accessor<number>
  set: (n: number) => void
  users: number
  timer?: ReturnType<typeof setInterval>
}

const tickers = new Map<number, Ticker>()

function ticker(ms: number): Ticker {
  let t = tickers.get(ms)
  if (!t) {
    const [value, set] = createSignal(read())
    t = { value, set, users: 0 }
    tickers.set(ms, t)
  }
  return t
}

function subscribe(t: Ticker, ms: number) {
  if (t.users++ === 0) {
    t.set(read())
    t.timer = setInterval(() => t.set(read()), ms)
    // Cả Bun và Node đều có unref; một spinner đang chạy không được giữ `bun test` mở.
    ;(t.timer as { unref?: () => void }).unref?.()
  }
}

function unsubscribe(t: Ticker) {
  if (--t.users === 0) {
    clearInterval(t.timer)
    t.timer = undefined
  }
}

/**
 * Thời gian hiện tại, được làm mới mỗi `ms` khi `active()` là true (mặc định: luôn luôn, trong lúc
 * component gọi nó còn được mount). Phải được gọi bên trong một component hoặc một owner khác.
 */
export function useNow(ms: number, active: () => boolean = () => true): Accessor<number> {
  const t = ticker(ms)
  let subscribed = false
  createEffect(() => {
    const on = active()
    if (on && !subscribed) subscribe(t, ms)
    else if (!on && subscribed) unsubscribe(t)
    subscribed = on
  })
  onCleanup(() => {
    if (subscribed) unsubscribe(t)
    subscribed = false
  })
  return t.value
}

/** Các khung hình chữ Braille cho một dòng đang chạy (tool, subagent). */
export const SPINNER = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"]
export const SPINNER_MS = 90

/** Một khung spinner chỉ tiến lên khi `active()`. */
export function useSpinner(active: () => boolean): Accessor<string> {
  const t = useNow(SPINNER_MS, active)
  return () => SPINNER[Math.floor(t() / SPINNER_MS) % SPINNER.length]!
}

/**
 * Dành cho test: đọc thời gian từ `fn` (undefined thì khôi phục Date.now) và đẩy nó tới mọi ticker
 * cùng lúc, để có thể bước từng nhịp một đếm ngược mà không phải chờ.
 */
export function setClockForTests(fn: (() => number) | undefined) {
  read = fn ?? Date.now
  for (const t of tickers.values()) t.set(read())
}
