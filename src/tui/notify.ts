import { setState, state } from "./state"

/**
 * Thông điệp ngắn hạn, theo kiểu thông báo ở footer của Claude Code:
 * mỗi lần footer hiện một thông điệp, số còn lại chờ theo độ ưu tiên, `key` ngăn cùng
 * một thông điệp bị dồn đống, `invalidates` gỡ các thông điệp đã lỗi thời do thông điệp mới hơn
 * ("MCP reconnected" xoá "MCP lost"), và `fold` gộp các lần lặp ("3 agents done").
 * Cảnh báo và lỗi ở độ ưu tiên cao thì thay vào đó thành toast ở góc trên bên phải
 * (như ui/toast.tsx của opencode), tối đa ba cái cùng lúc, mỗi cái có timer riêng.
 *
 * Transcript giữ những gì người dùng sẽ đọc hoặc copy sau (output lệnh, đường dẫn, lỗi
 * của lượt); thông báo dùng để xác nhận việc vừa xảy ra.
 */

export type NoticeLevel = "info" | "success" | "warning" | "error"
export type NoticePriority = "low" | "medium" | "high" | "immediate"

export interface Notice {
  /** Định danh: thông báo thứ hai cùng key trong khi một cái đang chờ hoặc đang hiện sẽ bị bỏ (hoặc gộp). */
  key: string
  text: string
  level?: NoticeLevel
  /** Mặc định "high": xác nhận việc người dùng vừa làm không nên chờ sau các mẹo. */
  priority?: NoticePriority
  /** Thời gian hiển thị, ms; 0 giữ nó cho tới khi {@link dismiss}. Mặc định 5 s (toast 8 s). */
  timeoutMs?: number
  /** Các key mà thông báo này làm lỗi thời: bị gỡ khỏi queue, các toast và footer. */
  invalidates?: string[]
  /** Gộp một lần lặp cùng key vào cái đang chờ hoặc đang hiện. */
  fold?: (current: Notice, incoming: Notice) => Notice
  /** Hiện dưới dạng toast. Mặc định: cảnh báo và lỗi ở độ ưu tiên high hoặc immediate. */
  toast?: boolean
  /** Dòng đầu in đậm của một toast. */
  title?: string
}

/** Những gì footer và các toast render (dữ liệu thuần, an toàn khi để trong store). */
export interface ShownNotice {
  key: string
  text: string
  level: NoticeLevel
  title?: string
}

export const DEFAULT_TIMEOUT_MS = 5000
export const TOAST_TIMEOUT_MS = 8000
export const MAX_TOASTS = 3

const RANK: Record<NoticePriority, number> = { immediate: 0, high: 1, medium: 2, low: 3 }

/** Ký tự đứng trước thông điệp; không bao giờ dùng ký tự dễ thành emoji (xem BANNED trong test/clipboard.test.ts). */
export const LEVEL_GLYPH: Record<NoticeLevel, string> = { info: "", success: "✓ ", warning: "△ ", error: "✘ " }

/** Văn bản kèm ký tự cấp độ, trừ khi nơi gọi đã tự viết một ký tự. */
export function noticeText(n: Pick<ShownNotice, "text" | "level">): string {
  const glyph = LEVEL_GLYPH[n.level]
  return glyph && !n.text.startsWith(glyph.trim()) ? glyph + n.text : n.text
}

let current: Notice | undefined
let queue: Notice[] = []
let timer: ReturnType<typeof setTimeout> | undefined
const toastTimers = new Map<string, ReturnType<typeof setTimeout>>()

const shown = (n: Notice): ShownNotice => ({ key: n.key, text: n.text, level: n.level ?? "info", title: n.title })
const priority = (n: Notice) => n.priority ?? "high"
const isToast = (n: Notice) => n.toast ?? ((n.level === "warning" || n.level === "error") && RANK[priority(n)] <= RANK.high)

function unref(t: ReturnType<typeof setTimeout>) {
  ;(t as { unref?: () => void }).unref?.()
  return t
}

function show(n: Notice | undefined) {
  clearTimeout(timer)
  timer = undefined
  current = n
  setState("notification", n ? shown(n) : undefined)
  const ms = n?.timeoutMs ?? DEFAULT_TIMEOUT_MS
  if (n && ms > 0) timer = unref(setTimeout(next, ms))
}

/** Thông báo đang chờ có độ ưu tiên cao nhất, cùng độ ưu tiên thì đến trước phục vụ trước. */
function next() {
  if (queue.length === 0) return show(undefined)
  let best = 0
  for (let i = 1; i < queue.length; i++) if (RANK[priority(queue[i]!)] < RANK[priority(queue[best]!)]) best = i
  const [n] = queue.splice(best, 1)
  show(n)
}

function removeToast(key: string) {
  clearTimeout(toastTimers.get(key))
  toastTimers.delete(key)
  if (state.toasts.some((t) => t.key === key)) setState("toasts", (list) => list.filter((t) => t.key !== key))
}

function toast(n: Notice) {
  const ms = n.timeoutMs ?? TOAST_TIMEOUT_MS
  const existing = state.toasts.find((t) => t.key === n.key)
  // Lần lặp thay thẻ tại chỗ (với timer mới); thẻ mới thì nằm trên cùng.
  if (existing) setState("toasts", (list) => list.map((t) => (t.key === n.key ? shown(n) : t)))
  else {
    const kept = state.toasts.slice(0, MAX_TOASTS - 1)
    for (const dropped of state.toasts.slice(MAX_TOASTS - 1)) removeToast(dropped.key)
    setState("toasts", [shown(n), ...kept])
  }
  clearTimeout(toastTimers.get(n.key))
  if (ms > 0) toastTimers.set(n.key, unref(setTimeout(() => removeToast(n.key), ms)))
}

/** Hiện một thông báo (xem comment của module để biết các quy tắc). */
export function notify(n: Notice) {
  if (n.invalidates?.length) {
    const stale = new Set(n.invalidates)
    queue = queue.filter((q) => !stale.has(q.key))
    for (const key of stale) removeToast(key)
    if (current && stale.has(current.key)) show(undefined)
  }
  if (isToast(n)) return toast(n)

  // Lặp lại thông điệp đang trên màn hình: gộp hoặc thay nó, và khởi động lại timer.
  if (current?.key === n.key) return show(n.fold ? n.fold(current, n) : n)
  const waiting = queue.findIndex((q) => q.key === n.key)
  if (waiting >= 0) {
    if (n.fold) queue[waiting] = n.fold(queue[waiting]!, n)
    else if (priority(n) === "immediate") queue.splice(waiting, 1)
    else return
  }
  if (priority(n) === "immediate") {
    // Chen hàng; cái bị ngắt sẽ hiện lại sau đó (trừ khi nó cũng là immediate).
    if (current && priority(current) !== "immediate") queue.unshift(current)
    queue = queue.filter((q) => priority(q) !== "immediate")
    return show(n)
  }
  if (waiting < 0 || !n.fold) queue.push(n)
  if (!current) next()
}

/** Thông điệp footer một lần (gợi ý phím, "copied"): chen hàng và biến mất sau `ms`. */
export function flash(text: string, ms = 2000, level: NoticeLevel = "info") {
  notify({ key: "flash", text, level, priority: "immediate", timeoutMs: ms, toast: false })
}

/**
 * Phản hồi cho lệnh người dùng vừa chạy ("✓ Đã lưu key", "Không có lệnh /x"): ở
 * footer nơi họ đang nhìn, không bao giờ là toast. Lỗi và cảnh báo ở lâu hơn.
 */
export function say(text: string, level: NoticeLevel = "info", ms?: number) {
  const timeoutMs = ms ?? (level === "error" || level === "warning" ? 8000 : 4000)
  notify({ key: "say", text, level, priority: "immediate", timeoutMs, toast: false })
}

/**
 * Chạy thao tác lưu khởi phát từ một phím bấm và báo lý do nếu thất bại (file config không
 * đọc được thì bị từ chối, không bị ghi đè); một rejection không được xử lý sẽ làm TUI kết thúc.
 */
export function saySaveFailure(work: Promise<unknown>): void {
  work.catch((error) => say(`Không lưu được: ${error instanceof Error ? error.message : String(error)}`, "error"))
}

/** Gỡ một thông báo dù nó ở đâu (footer, queue hay toast). */
export function dismiss(key: string) {
  queue = queue.filter((q) => q.key !== key)
  removeToast(key)
  if (current?.key === key) next()
}

/** Cho test và /clear: không gì đang hiện, không gì đang chờ, không còn timer nào. */
export function resetNotifications() {
  clearTimeout(timer)
  timer = undefined
  current = undefined
  queue = []
  for (const t of toastTimers.values()) clearTimeout(t)
  toastTimers.clear()
  setState({ notification: undefined, toasts: [] })
}
