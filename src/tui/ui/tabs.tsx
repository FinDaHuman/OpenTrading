import { For, Show } from "solid-js"
import { color } from "../theme"

export interface Tab<T extends string> {
  id: T
  label: string
}

/**
 * Hàng tab của một dialog, theo kiểu Settings của Claude Code: tên dialog in đậm, rồi đến các tab, tab
 * đang chọn nằm trên màu nhấn. Dialog sở hữu các phím (←/→/tab) và ghi điều đó trong dòng gợi ý của nó.
 *
 *   Memory   Gợi ý (2)  [Sổ ghi nhớ]  Cài đặt
 */
export function TabRow<T extends string>(props: { title: string; tabs: Tab<T>[]; selected: T }) {
  return (
    <text fg={color.tang} wrapMode="none">
      <span style={{ bold: true }}>{props.title}</span>
      {"  "}
      <For each={props.tabs}>
        {/* <Show>, không dùng toán tử ba ngôi: For chạy callback này một lần cho mỗi tab, nên một phép so sánh thường sẽ giữ
            vệt sáng đầu tiên trong khi một dialog vẫn được mount (/context) chuyển tab. */}
        {(tab) => (
          <Show when={tab.id === props.selected} fallback={<span style={{ fg: color.tx2 }}>{` ${tab.label} `}</span>}>
            <span style={{ fg: color.panel, bg: color.tang, bold: true }}>{` ${tab.label} `}</span>
          </Show>
        )}
      </For>
    </text>
  )
}

/** Tab tiếp theo sau một lần nhấn ←/→/tab/shift+tab, quay vòng; undefined với mọi phím khác. */
export function nextTab<T extends string>(tabs: readonly T[], current: T, key: { name: string; shift?: boolean }): T | undefined {
  const step = key.name === "right" || (key.name === "tab" && !key.shift) ? 1 : key.name === "left" || (key.name === "tab" && key.shift) ? -1 : 0
  if (!step) return undefined
  const at = Math.max(0, tabs.indexOf(current))
  return tabs[(at + step + tabs.length) % tabs.length]
}
