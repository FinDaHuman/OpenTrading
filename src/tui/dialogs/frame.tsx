import { useTerminalDimensions } from "@opentui/solid"
import { children, Show, type JSX } from "solid-js"
import { color } from "../theme"

/**
  * Mọi hộp thoại là một pane rộng toàn màn hình neo ở chỗ ô nhập prompt (phong cách Claude Code,
  * giống /mcp và prompt phê duyệt): một đường kẻ ở trên, tiêu đề in đậm, nội dung, một dòng gợi ý
  * mờ. Transcript phía trên co lại; không có gì nổi đè lên nó.
 */
export function DialogFrame(props: {
  title: string
  /** Hiển thị thay cho dòng tiêu đề (một hàng tab: TabRow). */
  header?: JSX.Element
  subtitle?: string
  hint?: string
  /** Màu đường kẻ và tiêu đề: xanh lá cho panel, vàng/đỏ cho phê duyệt, cyan cho câu hỏi. */
  accent?: string
  children: JSX.Element
}) {
  const dims = useTerminalDimensions()
  // Phân giải một lần: header được đọc hai lần bên dưới (có hiển thị nó không, và chính phần tử đó).
  const header = children(() => props.header)
  return (
    <box
      flexShrink={0}
      maxHeight={Math.max(8, dims().height - 4)}
      border={["top"]}
      borderColor={props.accent ?? color.tang}
      backgroundColor={color.panel}
      flexDirection="column"
      paddingLeft={2}
      paddingRight={2}
    >
      <Show
        when={props.header !== undefined}
        fallback={
          <text fg={props.accent ?? color.tang} marginTop={1} wrapMode="none">
            <span style={{ bold: true }}>{props.title}</span>
          </text>
        }
      >
        <box marginTop={1} flexShrink={0}>
          {header()}
        </box>
      </Show>
      <Show when={props.subtitle}>
        <text fg={color.tx3} wrapMode="none">
          {props.subtitle}
        </text>
      </Show>
      <box flexDirection="column" marginTop={1} flexShrink={1} minHeight={0} overflow="hidden">
        {props.children}
      </box>
      <text fg={color.tx3} marginTop={1} wrapMode="none">
        {props.hint ?? "↑↓ chọn · enter xác nhận · esc đóng"}
      </text>
    </box>
  )
}
