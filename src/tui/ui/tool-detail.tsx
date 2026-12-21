import type { JSX } from "solid-js"
import { For, Show } from "solid-js"
import { z } from "zod"
import type { ToolDef } from "../../core/tools/types"
import { color } from "../theme"
import { BADGE, toolBadge } from "./badges"
import { truncate } from "./text"

/**
 * Một hàng trường có tiêu đề: nhãn in đậm, giá trị (trạng thái được tô màu). Một dòng, bị cắt; `wrap` cho phép một
 * giá trị dài (một danh sách prompt) tiếp tục ở các dòng sau, dưới cột giá trị. Không bao giờ
 * co lại: một hàng bị ép sẽ bị vẽ đè lên các hàng bên cạnh.
 */
export function Field(props: { label: string; wrap?: boolean; children: JSX.Element }) {
  return (
    <box flexDirection="row" height={props.wrap ? undefined : 1} flexShrink={0}>
      <text fg={color.tx} width={14} flexShrink={0}>
        <span style={{ bold: true }}>{props.label}</span>
      </text>
      <text fg={color.tx2} wrapMode={props.wrap ? "word" : "none"} flexGrow={props.wrap ? 1 : 0} flexShrink={1} overflow="hidden">
        {props.children}
      </text>
    </box>
  )
}

/** Chi tiết tool kiểu Claude Code: huy hiệu, tên, mô tả, tham số. */
export function ToolDetail(props: { tool: ToolDef; server: string }) {
  const t = () => props.tool
  // Tool gốc khai báo bằng zod; tool MCP dùng JSON Schema thuần. Hiển thị cả hai theo cùng một cách.
  const schema = (): Record<string, any> => {
    const input = t().input
    if (input instanceof z.ZodType) {
      try {
        return z.toJSONSchema(input, { io: "input" }) as Record<string, any>
      } catch {
        return {}
      }
    }
    return input && typeof input === "object" ? (input as Record<string, any>) : {}
  }
  const params = () => {
    const s = schema()
    const required = new Set<string>(Array.isArray(s.required) ? s.required : [])
    return Object.entries((s.properties ?? {}) as Record<string, any>).map(([key, p]) => ({
      key,
      required: required.has(key),
      type: p?.type ? (Array.isArray(p.type) ? p.type.join("|") : String(p.type)) : p?.anyOf ? "nhiều kiểu" : p?.enum ? "enum" : "bất kỳ",
      description: typeof p?.description === "string" ? p.description.replace(/\s+/g, " ") : "",
    }))
  }
  const short = () => (t().displayName ?? t().name).split(" · ").pop()!
  return (
    // Chỉ phần mô tả được phép co lại (và bị cắt) khi khung ngắn; mọi hàng khác giữ nguyên dòng của nó.
    <box flexDirection="column" marginTop={1}>
      <text flexShrink={0}>
        <span style={{ fg: color.tang, bold: true }}>{short()}</span>
        <span style={{ fg: toolBadge(t()).fg }}>{` ${toolBadge(t()).text}`}</span>
        {t().annotations?.openWorld ? <span style={{ fg: BADGE.openWorld.fg }}>{` ${BADGE.openWorld.text}`}</span> : ""}
      </text>
      <text fg={color.tx3} flexShrink={0}>{props.server}</text>
      <Field label="Tên tool">{short()}</Field>
      <Field label="Tên đầy đủ">{t().name}</Field>
      <text fg={color.tx} marginTop={1} flexShrink={0}>
        <span style={{ bold: true }}>Mô tả</span>
      </text>
      <text fg={color.tx2} wrapMode="word" overflow="hidden">
        {t().description.split("\n").slice(0, 8).join("\n")}
      </text>
      <text fg={color.tx} marginTop={1} flexShrink={0}>
        <span style={{ bold: true }}>{`Tham số${params().length === 0 ? ": không có" : ""}`}</span>
      </text>
      <For each={params().slice(0, 12)}>
        {(p) => (
          <text wrapMode="none" flexShrink={0}>
            <span style={{ fg: color.tx }}>{`  • ${p.key}`}</span>
            <span style={{ fg: color.tx3 }}>{truncate(`${p.required ? " (bắt buộc)" : ""}: ${p.type}${p.description ? ` - ${p.description}` : ""}`, 90)}</span>
          </text>
        )}
      </For>
      <Show when={params().length > 12}>
        <text fg={color.tx3} flexShrink={0}>{`  … và ${params().length - 12} tham số khác`}</text>
      </Show>
    </box>
  )
}
