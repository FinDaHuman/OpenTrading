import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, For, Show } from "solid-js"
import type { CommandInfo } from "./commands"
import { color } from "./theme"
import { truncate, width as cells } from "./ui/text"

/** Hiển thị tối đa chừng này dòng; cửa sổ đi theo dòng đang được đánh dấu. */
export const SUGGESTION_ROWS = 8

/** Một dòng: một cột tên và một mô tả. */
export interface SuggestionItem {
  label: string
  description: string
}

/** `via`: alias mà truy vấn tìm ra nó, hiển thị trước để "/resume" thấy rõ là đến /sessions. */
export const commandItem = (c: CommandInfo, via?: string): SuggestionItem => ({
  label: `/${c.name}${c.args ? ` ${c.args}` : ""}`,
  description: via ? `(/${via}) ${c.description}` : c.description,
})

/**
 * Danh sách "/" phía trên prompt, theo kiểu gợi ý ở footer của Claude Code: một dòng mỗi
 * lệnh, một cột tên rộng bằng tên dài nhất của *tất cả* các lệnh (để nó không
 * nhảy khi lọc, giới hạn ở 40% chiều rộng), mô tả bị cắt bằng "…". Danh sách
 * file `@` cũng dùng nó (`all` = những gì được hiển thị, `hint` là các phím riêng của nó).
 *
 * Panel và mọi dòng đều `flexShrink={0}`: khi màn hình thấp, flexbox từng
 * ép panel này xuống dưới chiều cao nội dung của nó và các dòng bị xếp trên cùng một dòng —
 * "/new" vẽ đè lên "/sessions" thành "/newsions". Thay vào đó, transcript phía trên co lại.
 */
export function Suggestions(props: { items: SuggestionItem[]; all: SuggestionItem[]; selected: number; hint?: string; noun?: string; note?: string }) {
  const dims = useTerminalDimensions()
  const start = createMemo(() =>
    Math.max(0, Math.min(props.selected - Math.floor(SUGGESTION_ROWS / 2), props.items.length - SUGGESTION_ROWS)),
  )
  const visible = createMemo(() => props.items.slice(start(), start() + SUGGESTION_ROWS))
  const hiddenBelow = () => Math.max(0, props.items.length - start() - SUGGESTION_ROWS)
  const inner = () => Math.max(20, dims().width - 8)
  const nameWidth = createMemo(() => Math.min(Math.max(...props.all.map((c) => cells(c.label))) + 2, Math.floor(inner() * (props.noun ? 0.7 : 0.4))))
  const descWidth = () => Math.max(0, inner() - 2 - nameWidth())

  return (
    <box flexDirection="column" flexShrink={0} marginLeft={2} marginRight={2} backgroundColor={color.panel} paddingLeft={1} paddingRight={1}>
      <For each={visible()}>
        {(c, i) => {
          const active = () => start() + i() === props.selected
          const name = () => truncate(c.label, nameWidth() - 1)
          return (
            <box flexDirection="row" flexShrink={0} height={1}>
              <text fg={active() ? color.tang : color.tx3} width={2} flexShrink={0}>
                {active() ? "❯ " : "  "}
              </text>
              <text flexGrow={1} flexShrink={1} overflow="hidden" wrapMode="none">
                <span style={{ fg: active() ? color.tang : color.tx2, bold: active() }}>
                  {name() + " ".repeat(Math.max(0, nameWidth() - cells(name())))}
                </span>
                <span style={{ fg: active() ? color.tx2 : color.tx3 }}>{truncate(c.description, descWidth())}</span>
              </text>
            </box>
          )
        }}
      </For>
      <Show when={props.note}>
        <text fg={color.tx3} flexShrink={0} height={1} wrapMode="none">
          {`  ${truncate(props.note!, inner() - 2)}`}
        </text>
      </Show>
      <text fg={color.tx3} flexShrink={0} height={1} wrapMode="none">
        {`  ${props.hint ?? "↑↓ chọn · enter chạy · tab điền · esc đóng"}${props.items.length > SUGGESTION_ROWS ? ` · ${props.selected + 1}/${props.items.length}${hiddenBelow() > 0 ? ` · còn ${hiddenBelow()} ${props.noun ?? "lệnh"}` : ""}` : ""}`}
      </text>
    </box>
  )
}

/** Sau "/name ": những gì lệnh mong đợi, giống gợi ý đối số của Claude Code. */
export function ArgumentHint(props: { command: CommandInfo }) {
  return (
    <box flexShrink={0} marginLeft={2} marginRight={2} paddingLeft={1} height={1}>
      <text wrapMode="none">
        <span style={{ fg: color.tang }}>{`/${props.command.name} `}</span>
        <span style={{ fg: color.tham }}>{props.command.args}</span>
        <span style={{ fg: color.tx3 }}>{`  ${truncate(props.command.description, 60)}`}</span>
      </text>
    </box>
  )
}
