import type { MouseEvent, Renderable } from "@opentui/core"
import { createSignal } from "solid-js"
import { keepPlace } from "./scroll"
import { state, type Line } from "./state"

/**
 * What a click opened in the chat: one row, or one group of tool calls, while ctrl+o opens
 * everything. Keyed by the line object, which outlives a row's remount and a change of index.
 */
const [rows, setRows] = createSignal<ReadonlySet<Line>>(new Set())
const [groups, setGroups] = createSignal<ReadonlySet<Line>>(new Set())

/** Opened by a click on it. */
export const rowOpened = (line: Line | undefined) => line !== undefined && rows().has(line)
/** The group whose first call is `line`, opened by a click. */
export const groupOpened = (line: Line) => groups().has(line)

function toggled(from: ReadonlySet<Line>, line: Line): ReadonlySet<Line> {
  // Lines that left the chat (/clear, another session) are dropped here.
  const next = new Set(state.lines.filter((l) => from.has(l)))
  if (!next.delete(line)) next.add(line)
  return next
}

export const toggleRow = (line: Line, node?: Renderable | null) => keepPlace(() => void setRows((s) => toggled(s, line)), node)
export const toggleGroup = (line: Line, node?: Renderable | null) => keepPlace(() => void setGroups((s) => toggled(s, line)), node)

let pressed: { x: number; y: number } | undefined

/**
 * Mouse props for a row that a click toggles. A drag across it selects text and toggles nothing:
 * only a button released on the cell it was pressed on counts.
 */
export function clickable(onClick: (node: Renderable | null) => void) {
  return {
    onMouseDown: (e: MouseEvent) => {
      pressed = e.button === 0 ? { x: e.x, y: e.y } : undefined
      // A click must not take the keyboard from the prompt. Selecting text still works.
      e.preventDefault()
    },
    onMouseUp: (e: MouseEvent) => {
      const at = pressed
      pressed = undefined
      if (at && at.x === e.x && at.y === e.y) onClick(e.target)
    },
  }
}
