import { decodePasteBytes, stripAnsiSequences, type KeyBinding, type PasteEvent, type TextareaRenderable } from "@opentui/core"
import { useRenderer, useTerminalDimensions } from "@opentui/solid"
import { color, promptStyle } from "../theme"

/**
 * Enter để gửi; Shift+Enter, Ctrl+J và Alt/Meta+Enter thêm một dòng (như opencode, Claude Code).
 * Mặc định của textarea OpenTUI thì ngược lại (Enter = xuống dòng). Ctrl+Z / Ctrl+Y
 * để undo và redo, bên cạnh Ctrl+- / Ctrl+. có sẵn (opencode thêm Ctrl+Z trên Windows).
 */
export const PROMPT_KEYS: KeyBinding[] = [
  { name: "return", action: "submit" },
  { name: "kpenter", action: "submit" },
  { name: "return", shift: true, action: "newline" },
  { name: "return", meta: true, action: "newline" },
  { name: "kpenter", meta: true, action: "newline" },
  { name: "linefeed", action: "newline" },
  // Với giao thức bàn phím kitty, Ctrl+J tới dưới dạng ctrl+j, không phải byte linefeed.
  { name: "j", ctrl: true, action: "newline" },
  { name: "z", ctrl: true, action: "undo" },
  { name: "y", ctrl: true, action: "redo" },
]

/** Undo và redo trong prompt: PROMPT_KEYS cộng với phím riêng của OpenTUI (Ctrl+- / Ctrl+. / Cmd+Z). */
export const isUndoKey = (evt: { name?: string; ctrl?: boolean; super?: boolean }) =>
  (!!evt.ctrl && (evt.name === "z" || evt.name === "y" || evt.name === "-" || evt.name === ".")) || (!!evt.super && evt.name === "z")

/** Phím undo/redo là cái nào trong hai (để ghép lần quét pill với lần sửa đã cắt nó). */
export const undoKeyKind = (evt: { name?: string; ctrl?: boolean; super?: boolean; shift?: boolean }): "undo" | "redo" | undefined =>
  !isUndoKey(evt) ? undefined : evt.name === "y" || evt.name === "." || (!!evt.super && !!evt.shift) ? "redo" : "undo"

/** Một thanh mảnh nhấp nháy, giống trình soạn thảo văn bản, thay cho con trỏ khối của terminal. */
export const PROMPT_CURSOR = { style: "line", blinking: true } as const

/** Văn bản dán ở dạng prompt giữ: không có escape sequence, kết thúc dòng là "\n", tab thành 4 dấu cách. */
export const normalizePaste = (text: string) =>
  stripAnsiSequences(text).replace(/\r\n?/g, "\n").replaceAll("\t", "    ")

/** Chiều cao tối đa của prompt trước khi phải cuộn (opencode: max(6, một phần ba màn hình)). */
export const promptMaxHeight = (rows: number) => Math.max(6, Math.floor(rows / 3))

/**
 * Ô nhập tin nhắn: tự xuống dòng với văn bản dài và cao dần theo, tối đa một phần ba
 * màn hình. Bị ẩn — không bao giờ unmount — khi dialog hoặc prompt che nó, để bản nháp được giữ.
 */
export function PromptInput(props: {
  ref: (input: TextareaRenderable) => void
  visible: boolean
  focused: boolean
  busy: boolean
  placeholder: string
  onChange: (text: string) => void
  /** Con trỏ di chuyển (gõ phím, phím mũi tên, cú bấm): danh sách `@` đi theo từ dưới con trỏ. */
  onCursor?: (offset: number) => void
  onSubmit: () => void
  /** Văn bản dán, đã được chuẩn hoá; nơi gọi quyết định giữa văn bản, pill và ảnh. */
  onPaste: (text: string) => void
}) {
  const dims = useTerminalDimensions()
  const renderer = useRenderer()
  let input: TextareaRenderable | undefined
  return (
    <box
      visible={props.visible}
      marginLeft={2}
      marginRight={2}
      border={["top", "bottom"]}
      borderColor={props.busy ? color.tham : color.tang}
      backgroundColor={color.panel2}
      flexDirection="row"
      flexShrink={0}
      paddingLeft={1}
    >
      {/* Không chọn được: một lần kéo bắt đầu trên "›" vẫn phải tính là vùng chọn bên trong prompt. */}
      <text fg={props.busy ? color.tham : color.tang} flexShrink={0} selectable={false}>
        {"› "}
      </text>
      <textarea
        ref={(r: TextareaRenderable) => {
          input = r
          props.ref(r)
          // opencode đặt lại các giá trị này một lần nữa sau khi mount: mặc định của constructor (block) có thể thắng.
          setTimeout(() => {
            if (!input || input.isDestroyed) return
            input.cursorStyle = PROMPT_CURSOR
            input.cursorColor = color.tx
          }, 0)
        }}
        flexGrow={1}
        minHeight={1}
        maxHeight={promptMaxHeight(dims().height)}
        wrapMode="word"
        focused={props.focused}
        placeholder={props.placeholder}
        textColor={color.tx}
        focusedTextColor={color.tx}
        backgroundColor={color.panel2}
        focusedBackgroundColor={color.panel2}
        placeholderColor={color.tx3}
        cursorColor={color.tx}
        cursorStyle={PROMPT_CURSOR}
        keyBindings={PROMPT_KEYS}
        // Style cho các pill dán/ảnh (extmark.paste).
        syntaxStyle={promptStyle(renderer.nativeScene)}
        // Kiểu của Solid nói là string, còn core truyền {}: đọc văn bản từ renderable.
        onContentChange={() => props.onChange(input?.plainText ?? "")}
        onCursorChange={() => props.onCursor?.(input?.cursorOffset ?? 0)}
        onSubmit={() => props.onSubmit()}
        onPaste={(event: PasteEvent) => {
          // ConPTY (Windows Terminal) có thể dán kết thúc dòng chỉ có CR; tab thành dấu cách (như Claude Code).
          event.preventDefault()
          props.onPaste(normalizePaste(decodePasteBytes(event.bytes)))
        }}
      />
    </box>
  )
}
