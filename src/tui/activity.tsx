import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, Show } from "solid-js"
import { fmtTokens } from "../core/subagents/result"
import { pickTip } from "./tips"
import { shownTodos } from "./todo-panel"
import { state, type Activity } from "./state"
import { color, mix } from "./theme"
import { now, useNow } from "./ui/clock"
import { truncate } from "./ui/text"

/**
 * Dòng trạng thái làm việc phía trên prompt, theo spinner của Claude Code:
 *
 *   ✶ Đang gọi signals_technical… (1m 23s · ↓ 4,2k token)
 *     ⎿ Tiếp: So sánh P/E với ngành
 *
 * Động từ chỉ nói điều harness biết (activityVerb): mục todo đang làm, tool
 * đang chạy, model đang suy luận hoặc đang viết, nếu không thì "Đang làm việc". Nó không bao giờ chọn động từ ngẫu nhiên:
 * một câu "Đang đọc BCTC" ngẫu nhiên trong lúc phân tích kỹ thuật là một khẳng định sai. Không có output trong 3 s
 * (và không có tool nào đang chạy) thì biểu tượng chuyển dần sang đỏ trong 2 s. Khi một request tới model đang chờ
 * retry, dòng này báo điều đó kèm đồng hồ đếm ngược trực tiếp; khi có bất cứ thứ gì đến, dòng trở lại
 * bình thường và không để lại gì trong transcript (giống status header của codex, không phải một ô lịch sử).
 */

/** Các khung hình của Claude Code bỏ đi khung chỉ có trên macOS, chạy xuôi rồi chạy ngược. */
export const FRAMES = ["·", "✢", "*", "✶", "✻", "✽"]
const PINGPONG = [...FRAMES, ...FRAMES.slice(1, -1).reverse()]
const FRAME_MS = 120
/** Không có output trong khoảng thời gian này (và không có tool nào đang chạy): biểu tượng bắt đầu chuyển đỏ… */
export const STALL_AFTER_MS = 3000
/** …và đỏ hoàn toàn sau thêm khoảng thời gian này. */
export const STALL_RAMP_MS = 2000
/** Output dưới mức này không được hiển thị. */
const MIN_TOKENS_SHOWN = 100
/** Dòng mẹo (tip) chờ khoảng thời gian này, để một câu trả lời nhanh không bao giờ hiện mẹo. */
export const TIP_AFTER_MS = 10_000

/** Chữ của dòng khi harness không biết gì cụ thể hơn (không có todo, tool hay giai đoạn). */
export const IDLE_VERB = "Đang làm việc"
export const COMPACT_VERB = "Đang nén hội thoại"
export const REASONING_VERB = "Đang suy luận"
export const WRITING_VERB = "Đang viết câu trả lời"

/** Một state làm việc mới cho một lượt (hoặc một lần compaction). `random` chọn mẹo. */
export function startActivity(opts: { compacting?: boolean; random?: () => number } = {}): Activity {
  const random = opts.random ?? Math.random
  const t = now()
  return {
    startedAt: t,
    pausedMs: 0,
    billedOut: 0,
    streamedOut: 0,
    lastProgressAt: t,
    tools: {},
    ...(opts.compacting ? { compacting: true } : {}),
    tip: pickTip(random),
  }
}

/** "valuation_run" cho "mcp__opentrading__valuation_run": tên server không phải thông tin đáng hiện trên một dòng. */
export function shortToolName(name: string): string {
  const m = /^mcp__.+?__(.+)$/.exec(name)
  return m ? m[1]! : name
}

/** Số tool call đang chạy. */
export const toolsRunning = (a: Pick<Activity, "tools">) => Object.keys(a.tools).length

/**
 * Điều dòng này nói, dựa trên những gì harness biết chắc, không bao giờ đoán: việc compaction; mục
 * todo đang làm; tool đang chạy ("Đang gọi signals_technical +1" khi có hai tool); model đang
 * suy luận hoặc đang viết; nếu không thì một động từ trung tính.
 */
export function activityVerb(a: Pick<Activity, "tools" | "phase" | "compacting">, doing?: string): string {
  if (a.compacting) return COMPACT_VERB
  if (doing) return doing
  const names = Object.values(a.tools)
  if (names.length > 0) return `Đang gọi ${shortToolName(names[0]!)}${names.length > 1 ? ` +${names.length - 1}` : ""}`
  if (a.phase === "reasoning") return REASONING_VERB
  if (a.phase === "writing") return WRITING_VERB
  return IDLE_VERB
}

/** Thời gian đã làm việc, không tính thời gian lượt chờ người dùng. */
export function activeMs(a: Pick<Activity, "startedAt" | "pausedMs" | "pausedAt">, t: number): number {
  return Math.max(0, t - a.startedAt - a.pausedMs - (a.pausedAt !== undefined ? t - a.pausedAt : 0))
}

/** "12s", "1m 05s", "1h 02m" (fmt_elapsed_compact của codex). */
export function fmtElapsed(ms: number): string {
  // Một ticker dùng chung có thể cũ hơn tối đa một chu kỳ so với thời điểm bắt đầu vừa lấy.
  const s = Math.max(0, Math.floor(ms / 1000))
  if (s < 60) return `${s}s`
  if (s < 3600) return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`
  return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`
}

/** 0 khi output đang chảy, tăng lên 1 khi không có gì đến trong STALL_AFTER_MS + STALL_RAMP_MS. */
export function stallShare(a: Activity, t: number): number {
  if (toolsRunning(a) > 0 || a.retry || a.pausedAt !== undefined) return 0
  return Math.min(1, Math.max(0, (t - a.lastProgressAt - STALL_AFTER_MS) / STALL_RAMP_MS))
}

/** Số token output cho đến giờ: phần provider đã tính tiền cho các bước đã xong cộng với bước đang stream. */
export const outTokens = (a: Activity) => Math.round(a.billedOut + a.streamedOut)

/** "Provider lỗi tạm thời (503) · thử lại sau 7s (lần 3/4) · esc dừng" */
export function retryLine(retry: NonNullable<Activity["retry"]>, t: number): string {
  const seconds = Math.max(0, Math.ceil((retry.until - t) / 1000))
  const label = retry.label.charAt(0).toUpperCase() + retry.label.slice(1)
  const wait = seconds > 0 ? `thử lại sau ${seconds}s` : "đang thử lại…"
  return `${label} · ${wait} (lần ${retry.attempt}/${retry.max}) · esc dừng`
}

export function ActivityRow(props: { tips: boolean }) {
  const dims = useTerminalDimensions()
  const t = useNow(FRAME_MS)
  const a = () => state.activity!
  const todos = createMemo(shownTodos)
  const doing = () => todos().find((x) => x.status === "in_progress")?.content
  const next = () => {
    const list = todos()
    const at = list.findIndex((x) => x.status === "in_progress")
    return list.slice(at + 1).find((x) => x.status === "pending")?.content ?? (at < 0 ? list.find((x) => x.status === "pending")?.content : undefined)
  }
  const room = () => Math.max(10, dims().width - 8)

  const glyph = () => (a().retry ? "△" : PINGPONG[Math.floor(t() / FRAME_MS) % PINGPONG.length]!)
  const glyphColor = () => {
    if (a().retry) return color.tham
    const share = stallShare(a(), t())
    return share > 0 ? mix(color.tham, color.giam, share) : color.tham
  }
  const verb = () => activityVerb(a(), doing())
  const stats = () => {
    const parts = [fmtElapsed(activeMs(a(), t()))]
    const out = outTokens(a())
    // Vài token ở đầu lượt là nhiễu, không phải tiến triển.
    if (out >= MIN_TOKENS_SHOWN) parts.push(`↓ ${fmtTokens(out)} token`)
    return ` (${parts.join(" · ")})`
  }
  const sub = () => {
    const n = next()
    if (n) return `Tiếp: ${n}`
    if (props.tips && a().tip && activeMs(a(), t()) >= TIP_AFTER_MS) return `Mẹo: ${a().tip}`
    return undefined
  }

  return (
    <box flexDirection="column" flexShrink={0} marginLeft={2} marginRight={2} paddingLeft={1} backgroundColor={color.bg}>
      <box flexDirection="row" height={1}>
        <text fg={glyphColor()} width={2} flexShrink={0} selectable={false}>
          {glyph()}
        </text>
        <Show
          when={a().retry}
          fallback={
            <text wrapMode="none" selectable={false}>
              <span style={{ fg: color.tx, bold: true }}>{`${truncate(verb(), Math.max(10, room() - 30))}…`}</span>
              <span style={{ fg: color.tx3 }}>{stats()}</span>
            </text>
          }
        >
          {(retry) => (
            <text fg={color.tham} wrapMode="none" selectable={false}>
              {truncate(retryLine(retry(), t()), room())}
            </text>
          )}
        </Show>
      </box>
      <Show when={sub()}>
        {(line) => (
          <text fg={color.tx3} wrapMode="none" selectable={false}>
            {`  ⎿ ${truncate(line(), room() - 4)}`}
          </text>
        )}
      </Show>
    </box>
  )
}
