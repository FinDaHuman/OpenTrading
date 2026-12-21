import { For } from "solid-js"
import type { FieldChange } from "../../../core/memory/notebook/form-model"
import { color } from "../../theme"
import type { FormStep } from "./frame"

/**
  * Khác biệt theo từng trường, hiển thị trước khi một chỉnh sửa được lưu (so với phiên bản mà form đã đọc) và khi có
  * xung đột (phiên bản được lưu ở nơi khác so với phiên bản của người dùng). Chỉ các trường khác nhau được liệt kê; không gì
  * người dùng đã gõ bị mất khi các màn hình này đang hiện, bản nháp vẫn nằm trong form.
 */

const LABEL_WIDTH = 14

export function ChangeList(props: { changes: readonly FieldChange[]; before: string; after: string }) {
  const line = (label: string, side: string, value: string) =>
    `${label.padEnd(LABEL_WIDTH)}${side}: ${value === "" ? "(trống)" : value}`
  return (
    <For each={props.changes}>
      {(c) => (
        <box flexDirection="column">
          <text fg={color.tx2} wrapMode="word">
            {line(c.label, props.before, c.before)}
          </text>
          <text fg={color.tx} wrapMode="word">
            {line("", props.after, c.after)}
          </text>
        </box>
      )}
    </For>
  )
}

/** Trước khi một chỉnh sửa được lưu: những gì thay đổi so với phiên bản mà form đã mở. */
export function reviewStep(version: number, changes: readonly FieldChange[], save: () => void): FormStep {
  return {
    title: `Chỗ khác nhau so với bản ${version}:`,
    body: () => <ChangeList changes={changes} before={`bản ${version}`} after="bản mới" />,
    choices: [{ label: "Xác nhận lưu", run: save }, { label: "Sửa tiếp" }],
  }
}

/** Store đã từ chối chỉnh sửa: trong lúc đó ai đó đã lưu phiên bản `version`. Không có gì được ghi. */
export function conflictStep(
  version: number,
  changes: readonly FieldChange[],
  on: { keepMine: () => void; takeTheirs: () => void },
): FormStep {
  return {
    title: `Mục này vừa được sửa ở nơi khác (đang là bản ${version}).`,
    accent: color.tham,
    body: () => <ChangeList changes={changes} before={`bản ${version}`} after="của bạn" />,
    choices: [
      { label: `Lưu bản của tôi thành bản ${version + 1}`, run: on.keepMine },
      { label: `Bỏ bản của tôi, xem bản ${version}`, run: on.takeTheirs },
      { label: "Sửa tiếp" },
    ],
  }
}

/** Mục đã bị xoá ở nơi khác trong khi form đang mở. */
export function deletedStep(what: string, saveNew: () => void): FormStep {
  return {
    title: "Mục này đã bị xoá ở nơi khác.",
    accent: color.tham,
    choices: [{ label: `Lưu thành ${what} mới`, run: saveNew }, { label: "Huỷ" }],
  }
}
