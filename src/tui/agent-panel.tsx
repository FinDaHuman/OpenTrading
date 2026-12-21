import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, For, Show } from "solid-js"
import { fmtTokens } from "../core/subagents/result"
import type { SubagentView } from "../core/subagents/types"
import type { DeskRunView } from "../core/desk/types"
import { fmtElapsed } from "./activity"
import { state } from "./state"
import { shownTodos, visibleTodos } from "./todo-panel"
import { hasOpenTodos } from "../core/tools/todos"
import { color } from "./theme"
import { useNow, useSpinner } from "./ui/clock"
import { pad, truncate, width as cells } from "./ui/text"

/**
 * Các subagent của session này hiển thị dưới prompt, theo danh sách agent của Claude Code (ảnh chụp
 * màn hình người dùng gửi; CoordinatorAgentStatus.tsx):
 *
 *   ● main
 *   ⠹ nghien-cuu  Định giá FPT · valuation_run(FPT)        53s · ↓ 12,4k token
 *   ◌ vi-mo       Lãi suất VN                                    chờ slot (10/10)
 *   … +2 agent
 *
 * Agent đang chạy và đang xếp hàng thì ở lại; agent đã xong còn hiện thêm vài giây rồi biến mất. ↓ từ
 * prompt (ở cuối lịch sử của nó) chọn một dòng: ↑↓ để di chuyển, enter mở nó trong /tasks,
 * x hai lần (hoặc ctrl+x) để dừng nó, esc hoặc gõ phím để quay lại prompt.
 */

/** Agent đã xong còn ở lại trên panel trong khoảng thời gian này. */
export const LINGER_MS = 5000
/** Số dòng dành cho agent; phần còn lại chỉ được đếm. */
export const PANEL_ROWS = 5

const isActive = (a: SubagentView) => a.status === "queued" || a.status === "running"

/** Dòng panel của các lượt chạy desk mang run id (dk-…): enter mở /desk, x dừng lượt chạy. */
export const isDeskRow = (a: { id: string }) => a.id.startsWith("dk-")

/** Một dòng cho cả một lượt chạy desk (các agent của nó không liệt kê từng cái): playbook · phase n/m. */
export function deskRow(run: DeskRunView): SubagentView {
  const phase = run.phases.find((p) => p.total > 0 && p.done + p.failed < p.total) ?? [...run.phases].reverse().find((p) => p.total > 0)
  const where = phase ? `${phase.title} ${phase.done}/${phase.total}` : "bắt đầu"
  const note = run.status === "paused" ? " · tạm dừng" : run.status === "partial" ? " · một phần" : ""
  const status = run.status === "running" || run.status === "paused" ? "running" : run.status === "failed" ? "failed" : run.status === "stopped" ? "stopped" : "completed"
  return {
    id: run.id,
    type: "ultradesk",
    description: `${run.playbook} · ${where}${note} · ${run.counters.requests} req`,
    prompt: "",
    background: true,
    model: "",
    status,
    createdAt: run.createdAt,
    startedAt: run.createdAt,
    endedAt: run.endedAt,
    tools: [],
    toolCount: 0,
    usage: { input: run.counters.input, output: run.counters.output },
    requests: run.counters.requests,
    text: "",
  }
}

/** Các agent mà panel liệt kê tại thời điểm `t`, cũ nhất trước; một lượt chạy desk là một dòng, không phải các agent của nó. */
export function panelAgents(t: number): SubagentView[] {
  const desk = Object.values(state.deskRuns).map(deskRow)
  return [...Object.values(state.agents).filter((a) => !a.deskRunId), ...desk]
    .filter((a) => isActive(a) || (a.endedAt !== undefined && t - a.endedAt < LINGER_MS))
    .sort((a, b) => a.createdAt - b.createdAt)
}

/**
 * Số dòng agent vừa với một terminal cao `height` dòng, bên cạnh mọi thứ khác không thể
 * co lại (prompt, dòng mode, thanh trạng thái, dòng đang làm việc, panel todo, tin nhắn đang chờ) và vài
 * dòng transcript: ít nhất 2 (một agent và "… +N"), nhiều nhất PANEL_ROWS.
 */
export function panelRowsFor(height: number): number {
  const todos = shownTodos()
  const todoRows = hasOpenTodos(todos) ? (() => {
    const v = visibleTodos(todos)
    return v.items.length + (v.hidden > 0 ? 1 : 0) + 2
  })() : 0
  const fixed =
    3 + // prompt
    1 + // dòng mode
    1 + // thanh trạng thái
    1 + // "● main"
    3 + // phần transcript tối thiểu đáng giữ lại
    (state.activity ? 2 : 0) +
    todoRows +
    (state.queue.length > 0 ? state.queue.length + 1 : 0)
  return Math.max(2, Math.min(PANEL_ROWS, height - fixed))
}

/** Cửa sổ các dòng được hiển thị, luôn giữ dòng đang chọn trong tầm nhìn. */
export function panelWindow(count: number, selected: number | undefined, rows = PANEL_ROWS) {
  if (count <= rows) return { start: 0, end: count }
  const visible = rows - 1 // một dòng ghi "… +N agent"
  const start = selected === undefined ? 0 : Math.max(0, Math.min(selected - Math.floor(visible / 2), count - visible))
  return { start, end: start + visible }
}

const GLYPH: Record<string, { glyph: string; fg: string }> = {
  queued: { glyph: "◌", fg: color.tx3 },
  completed: { glyph: "✓", fg: color.tang },
  failed: { glyph: "✘", fg: color.giam },
  stopped: { glyph: "■", fg: color.tx3 },
}

function AgentRow(props: { agent: SubagentView; selected: boolean; typeWidth: number; width: number; t: number }) {
  const a = () => props.agent
  const frame = useSpinner(() => a().status === "running")
  const glyph = () => (a().status === "running" ? { glyph: frame(), fg: color.tham } : (GLYPH[a().status] ?? GLYPH.stopped!))
  /** Việc nó đang làm lúc này: lời gọi đang chạy, nếu không thì lời gọi cuối cùng (như dòng transcript đã hiển thị). */
  const doing = () => {
    if (a().status !== "running") return undefined
    return (a().tools.findLast((x) => x.status === "running") ?? a().tools.at(-1))?.label
  }
  const right = (): { text: string; fg: string } => {
    const v = a()
    if (v.status === "queued") return { text: `chờ slot (${state.agentSlots.running}/${state.agentSlots.max})`, fg: color.tx3 }
    if (v.retry) return { text: `△ thử lại sau ${Math.max(0, Math.ceil((v.retry.until - props.t) / 1000))}s (lần ${v.retry.attempt}/${v.retry.max})`, fg: color.tham }
    const elapsed = fmtElapsed((v.endedAt ?? props.t) - (v.startedAt ?? v.createdAt))
    const tokens = v.usage.output > 0 ? ` · ↓ ${fmtTokens(v.usage.output)} token` : ""
    if (v.status === "running") return { text: `${elapsed}${tokens}`, fg: color.tx3 }
    if (v.status === "failed") return { text: `lỗi · ${elapsed}`, fg: color.giam }
    if (v.status === "stopped") return { text: `đã dừng · ${elapsed}`, fg: color.tx3 }
    return { text: `xong · ${elapsed}${tokens}`, fg: color.tx3 }
  }
  const room = () => Math.max(8, props.width - 2 - props.typeWidth - 2 - cells(right().text) - 2)
  const label = () => {
    const d = doing()
    return truncate(d ? `${a().description} · ${d}` : a().description, room())
  }
  return (
    <box flexDirection="row" height={1} flexShrink={0} backgroundColor={props.selected ? color.rule : undefined}>
      <text fg={glyph().fg} width={2} flexShrink={0} selectable={false}>
        {props.selected ? "❯" : glyph().glyph}
      </text>
      <text wrapMode="none" flexGrow={1} flexShrink={1} selectable={false}>
        <span style={{ fg: props.selected ? color.tx : color.tx2, bold: props.selected }}>{pad(truncate(a().type, props.typeWidth), props.typeWidth)}</span>
        <span style={{ fg: color.tx2 }}>{`  ${label()}`}</span>
      </text>
      <text fg={right().fg} flexShrink={0} wrapMode="none" selectable={false}>
        {`  ${right().text}`}
      </text>
    </box>
  )
}

export function AgentPanel() {
  const dims = useTerminalDimensions()
  // Thời gian đã trôi qua và các dòng còn lưu lại thay đổi mỗi giây một lần; các dòng có hiệu ứng động dùng đồng hồ của spinner.
  const t = useNow(1000)
  const agents = createMemo(() => panelAgents(t()))
  const main = useSpinner(() => state.streaming)
  const range = createMemo(() => panelWindow(agents().length, state.panelFocus, panelRowsFor(dims().height)))
  const typeWidth = () => Math.min(14, Math.max(4, ...agents().map((a) => cells(a.type))))
  const width = () => Math.max(30, dims().width - 7)

  return (
    <Show when={agents().length > 0}>
      <box flexDirection="column" flexShrink={0} paddingLeft={3} paddingRight={2} backgroundColor={color.bg}>
        <text wrapMode="none" selectable={false}>
          <span style={{ fg: state.streaming ? color.tham : color.tx3 }}>{`${state.streaming ? main() : "●"} `}</span>
          <span style={{ fg: color.tx, bold: true }}>main</span>
        </text>
        <For each={agents().slice(range().start, range().end)}>
          {(agent, i) => <AgentRow agent={agent} selected={state.panelFocus === range().start + i()} typeWidth={typeWidth()} width={width()} t={t()} />}
        </For>
        <Show when={agents().length > range().end - range().start}>
          <text fg={color.tx3} wrapMode="none" selectable={false}>
            {`  … +${agents().length - (range().end - range().start)} agent`}
          </text>
        </Show>
      </box>
    </Show>
  )
}
