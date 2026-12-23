import { MacOSScrollAccel, type Renderable, type ScrollAcceleration, type ScrollBoxRenderable } from "@opentui/core"

/**
 * Transcript scrolling. OpenTUI's default is one row per wheel notch; opencode defaults to 3
 * (`scroll_speed`), the user picked 5. `scrollAcceleration` swaps in OpenTUI's macOS-style
 * curve (1 row per slow notch, up to 6× while the wheel spins fast), as opencode's option does.
 */

export const DEFAULT_SCROLL_SPEED = 5
/** /config cycles through these, then acceleration, then back. */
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

/** The next /config choice after `s`: 3 → 5 → 8 → accelerated → 3. */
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

/** `onKept`: rows opened or closed in place, so a height that grew is no new content. */
type TranscriptScroll = ScrollBoxRenderable & { onKept?: () => void }

let transcript: TranscriptScroll | undefined

/** The transcript registers its scrollbox here so the app's keys can move it. */
export function attachTranscript(box: TranscriptScroll | undefined) {
  transcript = box
  release = undefined
  settling = false
}

export type ScrollMove = "page-up" | "page-down" | "top" | "bottom"

/** PageUp/PageDown move half a screen (opencode); top and bottom jump. False: no transcript. */
export function scrollTranscript(move: ScrollMove): boolean {
  const box = transcript
  if (!box || box.isDestroyed) return false
  const half = Math.max(1, Math.floor(box.viewport.height / 2))
  if (move === "page-up") box.scrollBy(-half)
  else if (move === "page-down") box.scrollBy(half)
  else if (move === "top") box.scrollTo(0)
  // At the bottom the box sticks to it again: new text keeps it there.
  else box.scrollTo(box.scrollHeight)
  return true
}

/** Lets go of the row `keepPlace` holds. */
let release: (() => void) | undefined
/** Rows changed and no frame has laid them out yet: where the box stands says nothing. */
let settling = false

/** The transcript stands at its end: nothing is held there, so it follows new text again. */
export function followEnd() {
  if (settling) return
  release?.()
  release = undefined
}

/** Screen row of a transcript row's first line of text, below its blank margin. */
const headY = (row: Renderable) => (row.getChildren()[0] ?? row).y
/** A hidden line's row is empty. Its height does not say so: OpenTUI reports 1 for it. */
const isDrawn = (row: Renderable) => row.getChildrenCount() > 0

/**
 * Runs `change`, which opens or closes rows of the chat, and keeps what the user looks at where it
 * is: `node`'s row, else the row at the top of the view. It holds at the bottom too, where the box
 * would otherwise follow the end; ctrl+end follows it again.
 *
 * Two cases have no line left to hold. A long result closed while its middle was in view puts its
 * header at the top. A row folded into a group (or hidden) gives its place to the row above it.
 */
export function keepPlace(change: () => void, node?: Renderable | null) {
  const box = transcript
  if (!box || box.isDestroyed) return change()
  const rows = box.content.getChildren()
  let mark: Renderable | null | undefined = node
  while (mark && !rows.includes(mark)) mark = mark.parent
  mark ??= rows.find((row) => isDrawn(row) && row.y + row.height > box.viewport.y)
  if (!mark) return change()
  const row = mark
  const at = headY(row) - box.viewport.y
  const above = box.viewport.y - row.y
  release = box.anchor(row)
  settling = true
  change()
  box.afterLayout(() => {
    settling = false
    if (row.isDestroyed) return
    let to: Renderable | undefined
    if (!isDrawn(row)) {
      const now = box.content.getChildren()
      const index = now.indexOf(row)
      to = now.slice(0, index).findLast(isDrawn) ?? now.slice(index).find(isDrawn)
    } else if (above >= row.height) to = row
    if (to) {
      release?.()
      box.scrollBy(headY(to) - box.viewport.y - Math.max(0, at))
      release = box.anchor(to)
    }
    // Held on after this frame, as markdown above may still grow; `followEnd` lets go.
    box.onKept?.()
  })
}
