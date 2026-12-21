import { useKeyboard } from "@opentui/solid"
import { createSignal } from "solid-js"
import { DialogFrame } from "./dialogs/frame"
import type { HoldChoice, TurnHoldCard } from "./state"
import { color } from "./theme"
import { enterGrace } from "./ui/clock"

/**
 * Thẻ của một lượt bị giữ lại trước khi gửi bất cứ gì: không đọc được hồ sơ nhà đầu tư hoặc các ràng buộc
 * của người dùng. Không có gì gửi tới model cho tới khi người dùng chọn; nút "vẫn chạy" nêu đúng
 * các nguồn bị lỗi, và chỉ áp dụng cho lượt này.
 *
 *   Chưa gửi câu hỏi: không đọc được hồ sơ nhà đầu tư (INVESTOR.md): không có quyền đọc file.
 *   ❯ Thử lại / Chạy lượt này không có hồ sơ / Huỷ
 */

const ROWS: HoldChoice[] = ["retry", "waive", "cancel"]

export function HoldCard(props: { card: TurnHoldCard }) {
  const [row, setRow] = createSignal<HoldChoice>("retry")
  // Enter ngay sau khi thẻ xuất hiện là dành cho prompt (nên bỏ qua).
  const inGrace = enterGrace()
  const label = (choice: HoldChoice) => (choice === "retry" ? "Thử lại" : choice === "waive" ? props.card.waive : "Huỷ")

  useKeyboard((evt) => {
    if (evt.eventType === "release") return
    evt.preventDefault()
    const at = ROWS.indexOf(row())
    if (evt.name === "up") return setRow(ROWS[(at + ROWS.length - 1) % ROWS.length]!)
    if (evt.name === "down" || evt.name === "tab") return setRow(ROWS[(at + 1) % ROWS.length]!)
    if (evt.name === "escape" || (evt.ctrl && evt.name === "c")) return props.card.choose("cancel")
    if (evt.name !== "return" || inGrace()) return
    props.card.choose(row())
  })

  return (
    <DialogFrame title="Chưa gửi câu hỏi" accent={color.tham} hint="↑↓ chọn · enter xác nhận · esc huỷ">
      <box flexDirection="column" flexShrink={0}>
        {props.card.text.split("\n").map((line) => (
          <text fg={color.tx} wrapMode="word">
            {line}
          </text>
        ))}
      </box>
      <box flexDirection="column" marginTop={1} flexShrink={0}>
        {ROWS.map((choice) => (
          <text fg={row() === choice ? color.tang : color.tx}>{`${row() === choice ? "❯ " : "  "}${label(choice)}`}</text>
        ))}
      </box>
    </DialogFrame>
  )
}
