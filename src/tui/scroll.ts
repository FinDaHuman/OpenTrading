import { MacOSScrollAccel, type ScrollAcceleration, type ScrollBoxRenderable } from "@opentui/core"

/**
 * Cuộn transcript. Mặc định của OpenTUI là một dòng mỗi nấc con lăn; opencode mặc định là 3
 * (`scroll_speed`), người dùng chọn 5. `scrollAcceleration` thay bằng đường cong kiểu macOS của OpenTUI
 * (1 dòng mỗi nấc khi lăn chậm, tới 6× khi con lăn quay nhanh), giống tuỳ chọn của opencode.
 */

export const DEFAULT_SCROLL_SPEED = 5
/** /config xoay vòng qua các giá trị này, rồi tới chế độ tăng tốc, rồi quay lại. */
export const SCROLL_SPEEDS = [3, 5, 8] as const

export interface ScrollSetting {
  speed: number
  accelerate: boolean
}

export function scrollSetting(ui: { scrollSpeed?: number; scrollAcceleration?: boolean } | undefined): ScrollSetting {
  const speed = ui?.scrollSpeed
  return {
    speed: typeof speed === "number" && Number.isFinite(speed) && speed > 0 ? Math.min(speed, 50) : DEFAULT_SCROLL_SPEED,
    accelerate: ui?.scrollAcceleration === true,
  }
}

/** Lựa chọn /config kế tiếp sau `s`: 3 → 5 → 8 → tăng tốc → 3. */
export function nextScrollSetting(s: ScrollSetting): ScrollSetting {
  if (s.accelerate) return { speed: SCROLL_SPEEDS[0], accelerate: false }
  const next = SCROLL_SPEEDS.find((n) => n > s.speed)
  return next ? { speed: next, accelerate: false } : { speed: s.speed, accelerate: true }
}

export function scrollAcceleration(s: ScrollSetting): ScrollAcceleration {
  if (s.accelerate) return new MacOSScrollAccel()
  return { tick: () => s.speed, reset: () => {} }
}

export function describeScroll(s: ScrollSetting) {
  return s.accelerate ? "Tăng tốc khi lăn nhanh (1–6 dòng/nấc)" : `${s.speed} dòng mỗi nấc lăn`
}

let transcript: ScrollBoxRenderable | undefined

/** Transcript đăng ký scrollbox của nó ở đây để các phím của app có thể di chuyển nó. */
export function attachTranscript(box: ScrollBoxRenderable | undefined) {
  transcript = box
}

export type ScrollMove = "page-up" | "page-down" | "top" | "bottom"

/** PageUp/PageDown di chuyển nửa màn hình (như opencode); top và bottom thì nhảy hẳn. False: không có transcript. */
export function scrollTranscript(move: ScrollMove): boolean {
  const box = transcript
  if (!box || box.isDestroyed) return false
  const half = Math.max(1, Math.floor(box.viewport.height / 2))
  if (move === "page-up") box.scrollBy(-half)
  else if (move === "page-down") box.scrollBy(half)
  else if (move === "top") box.scrollTo(0)
  // Khi ở đáy, box lại bám vào đáy: văn bản mới giữ nó ở đó.
  else box.scrollTo(box.scrollHeight)
  return true
}
