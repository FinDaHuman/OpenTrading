import { decodePasteBytes, type KeyBinding, type PasteEvent, type TextareaRenderable } from "@opentui/core"
import { For, Show } from "solid-js"
import type { FieldCount } from "../../../core/memory/notebook/form-model"
import { normalizePaste, PROMPT_CURSOR } from "../../prompt/input"
import { color } from "../../theme"

/**
  * Các mảnh dựng nên một form notebook. Text đi vào textarea của OpenTUI, không bao giờ qua prompt
  * chat, nên không gì gõ ở đây lọt vào lịch sử prompt. Trường một dòng hiểu Enter là "trường kế tiếp";
  * trường nhiều dòng hiểu Enter là một dòng mới. Cả hai không bao giờ lưu: chỉ nút xác nhận mới lưu.
 */

/** 1500 → "1.500", như cách tiếng Việt viết hàng nghìn. */
export const formatCount = (n: number) => String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ".")

export const countText = (c: FieldCount) => `${formatCount(c.count)}/${formatCount(c.max)}`

const ONE_LINE_KEYS: KeyBinding[] = [
  { name: "return", action: "submit" },
  { name: "kpenter", action: "submit" },
  { name: "linefeed", action: "newline" },
  { name: "j", ctrl: true, action: "newline" },
]

export function TextBox(props: {
  /** Đọc một lần, lúc mount: form mount lại các trường của nó để nạp một phiên bản khác. */
  initial: string
  multiline: boolean
  focused: boolean
  placeholder?: string
  onChange: (value: string) => void
  /** Enter trong một trường một dòng. */
  onEnter?: () => void
}) {
  let box: TextareaRenderable | undefined
  return (
    <textarea
      ref={(r: TextareaRenderable) => {
        box = r
        r.setText(props.initial)
        r.gotoBufferEnd()
        setTimeout(() => {
          if (!box || box.isDestroyed) return
          box.cursorStyle = PROMPT_CURSOR
          box.cursorColor = color.tx
        }, 0)
      }}
      minHeight={1}
      maxHeight={props.multiline ? 6 : 3}
      wrapMode="word"
      focused={props.focused}
      placeholder={props.placeholder ?? ""}
      textColor={color.tx}
      focusedTextColor={color.tx}
      backgroundColor={color.panel2}
      focusedBackgroundColor={color.panel2}
      placeholderColor={color.tx3}
      cursorColor={color.tx}
      keyBindings={props.multiline ? undefined : ONE_LINE_KEYS}
      onContentChange={() => props.onChange(box?.plainText ?? "")}
      onSubmit={() => props.onEnter?.()}
      onPaste={(event: PasteEvent) => {
        // Chuẩn hoá giống prompt chat (kết thúc dòng chỉ có CR từ ConPTY, tab), nhưng đi thẳng vào trường.
        event.preventDefault()
        box?.insertText(normalizePaste(decodePasteBytes(event.bytes)))
      }}
    />
  )
}

/** Tiêu đề của một trường: label của nó, số đếm so với giới hạn (đỏ khi vượt), và một gợi ý. */
export function FieldLabel(props: { label: string; focused: boolean; count?: FieldCount; hint?: string }) {
  return (
    <text wrapMode="none">
      <span style={{ fg: props.focused ? color.tang : color.tx2, bold: props.focused }}>
        {(props.focused ? "› " : "  ") + props.label}
      </span>
      <Show when={props.count}>
        {(c) => <span style={{ fg: c().over ? color.giam : color.tx3 }}>{`  ${countText(c())}`}</span>}
      </Show>
      <Show when={props.hint}>
        <span style={{ fg: color.tx3 }}>{`  ${props.hint}`}</span>
      </Show>
    </text>
  )
}

export interface ChoiceOption {
  value: string
  label: string
  /** Ý nghĩa của lựa chọn, hiển thị bên dưới nó (các tiêu chí phân loại của /nho). */
  hint?: string
}

/** Các tuỳ chọn trên một dòng; ←/→, phím cách hoặc số của tuỳ chọn để chọn. Không gì được chọn cho đến khi người dùng chọn. */
export function ChoiceRow(props: {
  label: string
  focused: boolean
  options: readonly ChoiceOption[]
  value: string | undefined
  locked?: boolean
  showHints?: boolean
}) {
  return (
    <box flexDirection="column">
      <FieldLabel
        label={props.label}
        focused={props.focused}
        hint={props.locked ? "(không đổi được khi sửa)" : props.focused ? "←/→ hoặc số để chọn" : undefined}
      />
      <Show
        when={props.showHints}
        fallback={
          <text fg={color.tx} wrapMode="word">
            {"    " + props.options.map((o, i) => `${props.value === o.value ? "(•)" : "( )"} ${i + 1}. ${o.label}`).join("   ")}
          </text>
        }
      >
        <For each={props.options}>
          {(o, i) => (
            <text fg={props.value === o.value ? color.tx : color.tx2} wrapMode="word">
              {`    ${props.value === o.value ? "(•)" : "( )"} ${i() + 1}. ${o.label}${o.hint ? ` — ${o.hint}` : ""}`}
            </text>
          )}
        </For>
      </Show>
    </box>
  )
}

export function ButtonRow(props: { buttons: readonly { id: string; label: string; enabled: boolean }[]; focused?: string }) {
  return (
    <text wrapMode="none">
      <For each={props.buttons}>
        {(b) => (
          <span
            style={{
              fg: !b.enabled ? color.tx3 : props.focused === b.id ? color.panel : color.tang,
              bg: props.focused === b.id && b.enabled ? color.tang : undefined,
              bold: props.focused === b.id,
            }}
          >
            {`[ ${b.label} ]  `}
          </span>
        )}
      </For>
    </text>
  )
}

/** Các dòng text thuần, mỗi dòng được ngắt dòng; dùng cho ghi chú, danh sách và cảnh báo. */
export function Lines(props: { lines: readonly string[]; fg?: string }) {
  return (
    <For each={props.lines}>
      {(line) => (
        <text fg={props.fg ?? color.tx2} wrapMode="word">
          {line}
        </text>
      )}
    </For>
  )
}
