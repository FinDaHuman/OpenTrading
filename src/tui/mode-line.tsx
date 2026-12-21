import { useTerminalDimensions } from "@opentui/solid"
import { createSignal, onCleanup, Show } from "solid-js"
import { cacheTtlMs } from "../core/cache-ttl"
import { MODE_LABEL } from "../core/permission/mode"
import { sdkOf } from "../core/providers"
import { cacheExpiryNotice } from "./cache-usage"
import { noticeText, type NoticeLevel } from "./notify"
import { state } from "./state"
import { color } from "./theme"
import { width as cells } from "./ui/text"

/**
 * Dòng bên dưới prompt, theo kiểu footer prompt của Claude Code: chế độ quyền
 * (kèm "(shift+tab đổi)" khi còn chỗ), những gì đang chạy nền, một gợi ý phím ở
 * bên trái; thông báo và lời nhắc thoát ở bên phải. Một thông báo quá dài so với chỗ còn lại
 * có dòng riêng tự xuống dòng bên dưới: một thông điệp bị cắt còn tệ hơn không có. Khi không có gì khác để nói,
 * bên phải cảnh báo một lần khi prompt cache của provider có lẽ đã hết hạn (cache-usage.ts).
 *
 *   ▸ sửa có hỏi (shift+tab đổi) · esc dừng                         ✓ Đã copy 42 ký tự
 */

export const NOTICE_COLOR: Record<NoticeLevel, string> = { info: color.tx2, success: color.tang, warning: color.tham, error: color.giam }

export const MODE_COLOR = { "read-only": color.tx3, ask: color.tham, auto: color.tang, bypass: color.giam } as const

// Các agent của desk được tính theo lượt chạy, không đếm từng cái.
const running = () => Object.values(state.agents).filter((a) => !a.deskRunId && (a.status === "running" || a.status === "queued"))
const deskLive = () => Object.values(state.deskRuns).filter((r) => r.status === "running" || r.status === "paused")

const time = (ms: number) => new Date(ms).toLocaleTimeString("vi-VN", { timeZone: "Asia/Ho_Chi_Minh", hour: "2-digit", minute: "2-digit" })

export function ModeLine(props: { hint?: string }) {
  const dims = useTerminalDimensions()
  // Ghi chú về cache đếm số phút rảnh: một đồng hồ chậm là đủ.
  const [now, setNow] = createSignal(Date.now())
  const tick = setInterval(() => setNow(Date.now()), 30_000)
  onCleanup(() => clearInterval(tick))
  const expiry = () => {
    const provider = state.provider ? state.catalog[state.provider] : undefined
    return cacheExpiryNotice({
      now: now(),
      lastRequest: state.lastRequest,
      ttl: provider && state.model ? cacheTtlMs(sdkOf(provider, state.model).npm, state.model) : undefined,
      busy: state.streaming || state.compacting,
      contextTokens: state.contextTokens,
    })
  }
  const mode = () => {
    if (state.yoloWarning) return `${MODE_LABEL.bypass} (chờ xác nhận)`
    if (state.autoOptIn) return `${MODE_LABEL.auto} (chờ xác nhận)`
    const paused = state.permissionMode === "auto" && state.autoPausedUntil ? ` · tạm hỏi tay tới ${time(state.autoPausedUntil)}` : ""
    return `${MODE_LABEL[state.permissionMode]}${paused}`
  }
  const modeColor = () => (state.yoloWarning ? color.giam : state.autoOptIn ? color.tham : MODE_COLOR[state.permissionMode])
  /** Các subagent đang làm việc (giống pill tasks của Claude Code): "2 subagent · 1 nền · ↓ quản lý". */
  const pills = () => {
    const list = running()
    const runs = deskLive()
    const out: string[] = []
    if (state.deskMode) out.push("desk ●")
    if (runs.length > 0) out.push(runs.length === 1 ? `desk ${runs[0]!.playbook} ${runs[0]!.counters.agents} agent` : `${runs.length} run desk`)
    if (list.length > 0) {
      const bg = list.filter((a) => a.background).length
      out.push(`${list.length} subagent${bg > 0 ? ` · ${bg} nền` : ""}`)
    }
    if ((list.length > 0 || runs.length > 0) && state.panelFocus === undefined) out[out.length - 1] += " · ↓ quản lý"
    return out
  }
  /** Claude Code bỏ gợi ý chuyển vòng khi dòng có nhiều thứ hơn chỉ chế độ. */
  const cycleHint = () => (pills().length === 0 && !state.autoOptIn && !state.yoloWarning ? " (shift+tab đổi)" : "")
  const left = () => [...pills(), ...(props.hint ? [props.hint] : [])].map((p) => ` · ${p}`).join("")

  const right = (): { text: string; fg: string } | undefined => {
    if (state.exiting) return { text: "Đang thoát…", fg: color.tham }
    if (state.exitArmed) return { text: `Nhấn ${state.exitArmed} lần nữa để thoát`, fg: color.tham }
    const n = state.notification
    if (n) return { text: noticeText(n), fg: NOTICE_COLOR[n.level] }
    const note = expiry()
    return note ? { text: note, fg: color.tham } : undefined
  }
  /** Số cột còn lại của dòng (3 + 2 padding, 2 giữa hai bên). */
  const free = () => dims().width - 7 - cells(mode() + cycleHint() + left())
  const own = () => {
    const r = right()
    return r !== undefined && cells(r.text) > free()
  }

  return (
    <box flexDirection="column" flexShrink={0} backgroundColor={color.bg}>
      <box flexDirection="row" height={1} paddingLeft={3} paddingRight={2}>
        <text wrapMode="none" flexShrink={1} selectable={false}>
          <span style={{ fg: modeColor() }}>{mode()}</span>
          <span style={{ fg: color.tx3 }}>{cycleHint()}</span>
          <span style={{ fg: color.san }}>{pills().length > 0 ? ` · ${pills().join(" · ")}` : ""}</span>
          <span style={{ fg: color.tx3 }}>{props.hint ? ` · ${props.hint}` : ""}</span>
        </text>
        <box flexGrow={1} />
        <Show when={!own() && right()}>
          {(r) => (
            <text fg={r().fg} flexShrink={0} wrapMode="none" selectable={false}>
              {r().text}
            </text>
          )}
        </Show>
      </box>
      <Show when={own() && right()}>
        {(r) => (
          <box paddingLeft={3} paddingRight={2} flexShrink={0}>
            <text fg={r().fg} wrapMode="word" selectable={false}>
              {r().text}
            </text>
          </box>
        )}
      </Show>
    </box>
  )
}
