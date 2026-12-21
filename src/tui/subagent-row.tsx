import { createMemo, For, Show } from "solid-js"
import { fmtSeconds, fmtTokens, parseTrailer, stripTrailer } from "../core/subagents/result"
import type { AgentStatus, ChildToolView } from "../core/subagents/types"
import { SPAWN_SUBAGENT } from "../core/tools/subagent/spawn"
import { state, type Line } from "./state"
import { color } from "./theme"
import { truncate } from "./ui/text"
import { useSpinner } from "./ui/clock"

/**
 * Các subagent trong transcript, theo kiểu các dòng Agent tool của Claude Code: các lời gọi spawn_subagent
 * của một bước model tạo thành một khối.
 *
 *   ● Chạy 3 subagent…
 *     ├─ nghien-cuu (Định giá FPT) · 4 tool · 12,3k token
 *     │  ⎿ mcp__opentrading__valuation_run(FPT)
 *     └─ nghien-cuu (Định giá ELC) · đang chờ slot (10/10)
 *
 * Đó là view ctrl+o. Khi thu gọn, một khối là một dòng ("● Chạy 3 subagent… · ↓ để quản lý",
 * "● nghien-cuu (Định giá FPT) · xong · 4 tool · 12k token · 53s"), cùng các lỗi và thông báo:
 * việc mỗi agent đang làm lúc này nằm trên panel dưới prompt (agent-panel.tsx).
 */

type ToolLine = Extract<Line, { kind: "tool" }>

export const isSpawn = (line: Line | undefined): line is ToolLine => line?.kind === "tool" && line.name === SPAWN_SUBAGENT

const sameGroup = (a: Line | undefined, b: Line | undefined) => isSpawn(a) && isSpawn(b) && a.step !== undefined && a.step === b.step

/** Các lời gọi spawn được render cùng với lời gọi tại `index`. */
function groupAt(index: number): ToolLine[] {
  let start = index
  while (start > 0 && sameGroup(state.lines[start - 1], state.lines[start])) start--
  const group: ToolLine[] = []
  for (let i = start; i < state.lines.length; i++) {
    const line = state.lines[i]
    if (i > start && !sameGroup(state.lines[i - 1], line)) break
    if (isSpawn(line)) group.push(line)
  }
  return group
}

interface AgentInfo {
  type: string
  description: string
  status: AgentStatus
  toolCount?: number
  tokens?: number
  durationMs?: number
  error?: string
  notice?: string
  /** Nhãn của lời gọi mà nó đang thực hiện. */
  current?: string
  waitingApproval: boolean
  prompt?: string
  tools: ChildToolView[]
  report?: string
  background?: boolean
}

const TRAILER_STATUS: Record<string, AgentStatus> = { xong: "completed", lỗi: "failed", "đã dừng": "stopped", done: "completed", failed: "failed", stopped: "stopped" }

/** Thứ một dòng hiển thị: view trực tiếp khi session này đã khởi động agent, nếu không thì kết quả đã lưu. */
function infoFor(line: ToolLine): AgentInfo {
  const view = Object.values(state.agents).find((a) => a.parentCallId === line.callId)
  const report = line.status === "ok" && line.output ? stripTrailer(line.output) : undefined
  if (view) {
    const background = view.background
    return {
      type: view.type,
      description: view.description,
      status: view.status,
      toolCount: view.toolCount,
      tokens: view.usage.input + view.usage.output,
      durationMs: view.endedAt !== undefined ? view.endedAt - (view.startedAt ?? view.createdAt) : undefined,
      error: view.error ?? (line.status === "error" ? line.output : undefined),
      notice: view.notice,
      // Tool đang chạy lúc này, nếu không thì tool cuối cùng (Claude Code và opencode giữ nó giữa các lời gọi).
      current: (view.tools.findLast((t) => t.status === "running") ?? view.tools.at(-1))?.label,
      waitingApproval: state.approvals.some((r) => r.agent?.id === view.id),
      prompt: view.prompt,
      tools: view.tools,
      // Output riêng của một lời gọi nền chỉ là "started"; báo cáo là văn bản của agent.
      report: background ? view.text || undefined : report,
      background,
    }
  }
  // Session được resume (hoặc lời gọi chưa từng bắt đầu): nhãn "type(description)" cộng phần đuôi.
  const named = /^([a-z0-9-]+)\((.*)\)$/s.exec(line.label)
  const trailer = parseTrailer(line.output)
  const status: AgentStatus =
    line.status === "running" ? "running" : line.status === "error" ? "failed" : (TRAILER_STATUS[trailer?.status ?? ""] ?? "completed")
  return {
    type: trailer?.type ?? named?.[1] ?? "subagent",
    description: named?.[2] ?? line.label,
    status,
    toolCount: trailer?.tools,
    tokens: trailer?.tokens,
    durationMs: trailer ? trailer.seconds * 1000 : line.durationMs,
    error: line.status === "error" ? line.output : undefined,
    waitingApproval: false,
    tools: [],
    report,
  }
}

const active = (s: AgentStatus) => s === "queued" || s === "running"

function stats(info: AgentInfo) {
  const bg = info.background ? " · chạy nền" : ""
  if (info.status === "queued") return `${bg} · đang chờ slot (${state.agentSlots.running}/${state.agentSlots.max})`
  if (info.status !== "running") return bg
  return `${bg} · ${info.toolCount ?? 0} tool · ${fmtTokens(info.tokens ?? 0)} token`
}

/** Dòng dưới một agent: nó đang làm gì, hoặc nó đã kết thúc ra sao. */
function statusLine(info: AgentInfo): { text: string; fg: string } | undefined {
  switch (info.status) {
    case "queued":
      return undefined
    case "running":
      if (info.waitingApproval) return { text: "Đang chờ bạn xác nhận…", fg: color.tham }
      if (info.current) return { text: info.current, fg: color.tx3 }
      // "Starting" chỉ trước khi có gì xảy ra; sau một bước model thì nó đang suy nghĩ.
      return { text: (info.tokens ?? 0) > 0 ? "Đang suy nghĩ…" : "Đang khởi động…", fg: color.tx3 }
    case "completed": {
      const parts = [
        info.toolCount !== undefined ? `${info.toolCount} tool` : undefined,
        info.tokens !== undefined ? `${fmtTokens(info.tokens)} token` : undefined,
        info.durationMs !== undefined ? fmtSeconds(info.durationMs) : undefined,
      ].filter(Boolean)
      return { text: parts.length > 0 ? `Xong (${parts.join(" · ")})` : "Xong", fg: color.tx3 }
    }
    case "failed":
      return { text: `Lỗi: ${info.error ?? "không rõ"}`, fg: color.giam }
    case "stopped":
      return { text: "Đã dừng", fg: color.tx3 }
  }
}

/** Một tiền tố cố định, không chọn được, và một dòng văn bản. */
function Prefixed(props: { prefix: string; text: string; fg: string; bold?: boolean }) {
  return (
    <box flexDirection="row" height={1}>
      <text fg={color.tx3} width={props.prefix.length} flexShrink={0} selectable={false}>
        {props.prefix}
      </text>
      <text fg={props.fg} wrapMode="none">
        {props.bold ? <span style={{ bold: true }}>{props.text}</span> : props.text}
      </text>
    </box>
  )
}

/** ctrl+o: bản giao việc, các lời gọi của agent con, báo cáo của nó. */
function Details(props: { info: AgentInfo; prefix: string; width: number }) {
  const room = () => Math.max(10, props.width - props.prefix.length)
  const lines = (text: string) => text.replace(/\r\n/g, "\n").trimEnd().split("\n")
  return (
    <>
      <Show when={props.info.notice}>
        <Prefixed prefix={props.prefix} text={truncate(`△ ${props.info.notice}`, room())} fg={color.tham} />
      </Show>
      <Show when={props.info.prompt}>
        <Prefixed prefix={props.prefix} text="Yêu cầu:" fg={color.tx2} bold />
        <For each={lines(props.info.prompt!)}>{(row) => <Prefixed prefix={props.prefix} text={truncate(row, room(), true)} fg={color.tx3} />}</For>
      </Show>
      <For each={props.info.tools}>
        {(call) => (
          <>
            <Prefixed
              prefix={props.prefix}
              text={truncate(`${call.status === "error" ? "✘" : "●"} ${call.label}${call.durationMs !== undefined ? ` · ${(call.durationMs / 1000).toFixed(1)}s` : ""}`, room())}
              fg={call.status === "error" ? color.giam : color.tx2}
            />
            <Show when={call.decision}>
              <Prefixed prefix={props.prefix} text={`  ${call.decision}`} fg={color.tx3} />
            </Show>
          </>
        )}
      </For>
      <Show when={props.info.report}>
        <Prefixed prefix={props.prefix} text="Kết quả:" fg={color.tx2} bold />
        <For each={lines(props.info.report!)}>{(row) => <Prefixed prefix={props.prefix} text={truncate(row, room(), true)} fg={color.tx3} />}</For>
      </Show>
    </>
  )
}

/** "xong · 4 tool · 12k token · 53s": một agent đã kết thúc ra sao, cho header thu gọn. */
function ended(info: AgentInfo): string {
  const word = info.status === "failed" ? "lỗi" : info.status === "stopped" ? "đã dừng" : "xong"
  const parts = [
    word,
    info.toolCount !== undefined ? `${info.toolCount} tool` : undefined,
    info.tokens !== undefined ? `${fmtTokens(info.tokens)} token` : undefined,
    info.durationMs !== undefined ? fmtSeconds(info.durationMs) : undefined,
  ].filter(Boolean)
  return ` · ${parts.join(" · ")}`
}

export function SubagentRow(props: { line: ToolLine; index: number; width: number }) {
  const group = createMemo(() => groupAt(props.index))
  const first = () => group()[0]?.callId === props.line.callId
  const last = () => group().at(-1)?.callId === props.line.callId
  const single = () => group().length <= 1
  const info = createMemo(() => infoFor(props.line))
  const infos = createMemo(() => (first() ? group().map(infoFor) : []))
  const running = () => (single() ? active(info().status) : infos().some((i) => active(i.status)))
  const frame = useSpinner(running)
  /** ctrl+o: toàn bộ cây. Nếu không thì một dòng: view trực tiếp là panel dưới prompt. */
  const expanded = () => state.expandTools

  const headerGlyph = () => (running() ? frame() : "●")
  const headerColor = () => {
    const all = single() ? [info()] : infos()
    if (all.some((i) => i.waitingApproval)) return color.tham
    if (all.some((i) => active(i.status))) return color.tham
    return all.some((i) => i.status === "failed") ? color.giam : color.tang
  }
  const headerText = () => {
    if (single()) return `${info().type} (${info().description})`
    const n = group().length
    const failed = infos().filter((i) => i.status === "failed").length
    return running() ? `Chạy ${n} subagent…` : `${n} subagent đã xong${failed > 0 ? ` · ${failed} lỗi` : ""}`
  }
  const headerStats = () => {
    if (expanded()) return single() ? stats(info()) : ""
    const bg = (single() ? info().background : infos().some((i) => i.background)) ? " · chạy nền" : ""
    if (running()) return `${bg} · ↓ để quản lý`
    return single() ? `${bg}${ended(info())}` : bg
  }

  const branch = () => (last() ? "  └─ " : "  ├─ ")
  const under = () => (single() ? "  ⎿  " : last() ? "     ⎿ " : "  │  ⎿ ")
  const detailPrefix = () => (single() ? "     " : last() ? "       " : "  │    ")
  const status = () => statusLine(info())
  /** Khi thu gọn, chỉ một lỗi mới nói nhiều hơn header. */
  const failure = () => (info().status === "failed" ? `${single() ? "" : `${info().type} (${info().description}): `}Lỗi: ${info().error ?? "không rõ"}` : undefined)

  return (
    <box flexDirection="column" marginTop={first() ? 1 : 0} flexShrink={0}>
      <Show when={first()}>
        <box flexDirection="row" height={1}>
          <text fg={headerColor()} width={2} flexShrink={0} selectable={false}>
            {headerGlyph()}
          </text>
          <text wrapMode="none">
            <span style={{ fg: color.tx, bold: true }}>{truncate(headerText(), props.width - 30)}</span>
            <span style={{ fg: color.tx3 }}>{headerStats()}</span>
          </text>
        </box>
      </Show>
      <Show
        when={expanded()}
        fallback={
          <>
            <Show when={failure()}>{(text) => <Prefixed prefix="  ⎿  " text={truncate(text(), props.width - 5)} fg={color.giam} />}</Show>
            <Show when={info().notice}>
              <Prefixed prefix="     " text={truncate(`△ ${info().notice}`, props.width - 5)} fg={color.tham} />
            </Show>
          </>
        }
      >
        <Show when={!single()}>
          <box flexDirection="row" height={1}>
            <text fg={color.tx3} width={5} flexShrink={0} selectable={false}>
              {branch()}
            </text>
            <text wrapMode="none">
              <span style={{ fg: color.tx }}>{truncate(`${info().type} (${info().description})`, props.width - 40)}</span>
              <span style={{ fg: color.tx3 }}>{stats(info())}</span>
            </text>
          </box>
        </Show>
        <Show when={status()}>
          {(s) => <Prefixed prefix={under()} text={truncate(s().text, props.width - under().length)} fg={s().fg} />}
        </Show>
        <Details info={info()} prefix={detailPrefix()} width={props.width} />
      </Show>
    </box>
  )
}
