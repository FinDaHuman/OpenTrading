import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, createResource, createSignal, For, Match, Show, Switch } from "solid-js"
import { previewContext } from "../../core/agent"
import { describeError } from "../../core/chat"
import { cardsSwitchOn, loadConfig } from "../../core/config"
import type { ContextRow, ContextSection, SectionKind } from "../../core/context-report"
import { SKILLS_DIR } from "../../core/paths"
import { PROMPTS_DIR } from "../../core/prompt/assemble"
import type { Runtime } from "../../core/runtime"
import { groupDigits } from "../../core/subagents/result"
import { currentSession } from "../session"
import { toolChangeText } from "../cache-usage"
import { closeDialog, contextLimits, state } from "../state"
import { color } from "../theme"
import { gauge, mini, percent, stacked } from "../ui/bar"
import { useKeys } from "../ui/keys"
import { nextTab, TabRow } from "../ui/tabs"
import { pad, truncate, width } from "../ui/text"
import { DialogFrame } from "./frame"

export type ContextPreview = Awaited<ReturnType<typeof previewContext>>

type Tab = "overview" | "order" | "history"
const TABS: readonly Tab[] = ["overview", "order", "history"]
const TAB_LABEL: Record<Tab, string> = { overview: "Tổng quan", order: "Thứ tự gửi", history: "Lịch sử" }

export const LAYER_NAME: Record<string, string> = {
  identity: "Danh tính & bất biến",
  subagent: "Danh tính subagent",
  chi_dan_agent: "Chỉ dẫn của agent",
  tools: "Cách dùng tool",
  tool_hoan: "Danh sách tool hoãn",
  huong_dan_mcp: "Hướng dẫn từ MCP server",
  citations: "Trình bày số liệu",
  style: "Văn phong",
  skills_always: "Skill luôn bật",
  skill_catalog: "Danh sách skill",
  ho_so_nha_dau_tu: "Hồ sơ nhà đầu tư",
  rang_buoc: "Ràng buộc",
  nguon_chua_nap: "Nguồn chưa nạp",
  memory: "Memory (chỉ mục)",
  skill_dang_bat: "Skill bật tay",
  phien_giao_dich: "Đồng hồ phiên",
  quyen_tep: "Quyền tệp",
  goi_y_skill: "Gợi ý skill",
  memory_policy: "Cách dùng memory",
  memory_cards: "Thẻ gợi ý lưu memory",
  memory_lien_quan: "Memory liên quan",
  hook_context: "Ngữ cảnh từ hook",
  viec_can_lam: "Việc cần làm",
  ultradesk: "Ultradesk",
  history: "Lịch sử hội thoại",
  input: "Tin nhắn bạn gõ",
}

/** A row's name: a layer, or a tool group (`tools:builtin`, `tools:mcp:<server>`). */
export function rowName(id: string): string {
  if (id === "tools:builtin") return "Tool có sẵn"
  if (id === "tools:memory") return "Tool memory"
  if (id === "tools:mcp:resources") return "MCP · tài nguyên"
  if (id.startsWith("tools:mcp:")) return `MCP · ${id.slice("tools:mcp:".length)}`
  return LAYER_NAME[id] ?? id
}

const SECTION: Record<SectionKind, { title: string; fg: string }> = {
  system: { title: "SYSTEM PROMPT", fg: color.tang },
  tools: { title: "ĐỊNH NGHĨA TOOL", fg: color.san },
  messages: { title: "TIN NHẮN", fg: color.tham },
}
const MARK = ["①", "②", "③", "④"]

/** Colours of the request's parts (Tổng quan and the section headers agree). */
const PART = { system: color.tang, tools: color.san, context: color.tran, history: color.tham, turn: color.tx2 }

const tok = (n: number) => groupDigits(n)

/** What the next request would carry, in the order it goes out (HarnessPlan §10.2 observability). */
export function ContextDialog(props: { runtime: Runtime }) {
  const [preview] = createResource(async () =>
    previewContext({
      input: "",
      // The card guide as the next turn would send it (spec 007).
      cards: props.runtime.memory.id === "notebook" && cardsSwitchOn(await loadConfig()),
      skills: state.skills,
      sticky: state.activeSkills,
      prevClock: state.clock,
      history: state.history,
      registry: props.runtime.registry,
      memory: props.runtime.memory,
      // The constraints block as the next turn would send it; a source that fails to read is listed
      // apart (the next turn would be held, not sent without it).
      constraints: props.runtime.constraints,
      serverInstructions: () => props.runtime.mcp.instructions(),
      sessionId: currentSession().id,
    }),
  )

  return (
    <Switch>
      <Match when={preview.loading}>
        <Loading text="Đang tính…" />
      </Match>
      <Match when={preview.error}>
        <Loading text={describeError(preview.error)} fg={color.giam} />
      </Match>
      <Match when={preview()}>{(p) => <ContextView preview={p()} />}</Match>
    </Switch>
  )
}

function Loading(props: { text: string; fg?: string }) {
  useKeys((evt) => {
    if (evt.eventType !== "release" && evt.name === "escape") closeDialog()
  })
  return (
    <DialogFrame title="Ngữ cảnh" hint="esc đóng">
      <text fg={props.fg ?? color.tx2}>{props.text}</text>
    </DialogFrame>
  )
}

/** One line of the Thứ tự gửi list: a section header, a block, or a detail under a block. */
type OrderLine =
  | { kind: "header"; section: ContextSection; mark: string; note: string }
  | { kind: "row"; row: ContextRow; n: number; fg: string; max: number }
  | { kind: "sub"; text: string; fg: string }
  /** The blank line between sections: a line of its own, so the list's height is what it counts. */
  | { kind: "gap" }

export function ContextView(props: { preview: ContextPreview }) {
  const dims = useTerminalDimensions()
  const [tab, setTab] = createSignal<Tab>("overview")
  const [cursor, setCursor] = createSignal(0)
  const [top, setTop] = createSignal(0)
  const [open, setOpen] = createSignal<ContextRow>()
  const [scroll, setScroll] = createSignal(0)
  /** First row shown in Tổng quan / Lịch sử. */
  const [offset, setOffset] = createSignal(0)
  const p = () => props.preview

  /** Rows the frame can hold under the tab row (frame and hint take the rest; DialogFrame clips silently). */
  const room = () => Math.max(6, dims().height - 12)
  /** Columns inside the frame's padding. */
  const cols = () => Math.max(40, dims().width - 4)

  const lines = createMemo(() => orderLines(p()))
  const tabRows = createMemo(() => (tab() === "overview" ? overviewRows(p(), cols()) : tab() === "history" ? historyRows(p(), cols()) : []))
  const scrollRows = (n: number) => setOffset(Math.max(0, Math.min(n, Math.max(0, tabRows().length - room()))))
  const selectable = createMemo(() => lines().flatMap((l, i) => (l.kind === "row" ? [i] : [])))

  // Keep the selected row in view when it moves.
  const follow = (index: number) => {
    const line = selectable()[index] ?? 0
    // Its section header too, when the row is the first of a section.
    const from = lines()[line - 1]?.kind === "header" ? line - 1 : line
    if (index === 0) return setTop(0)
    if (from < top()) setTop(from)
    else if (line >= top() + room()) setTop(line - room() + 1)
  }

  const viewer = createMemo(() => {
    const row = open()
    if (!row) return []
    return wrapText(row.text ?? "", cols())
  })
  const page = () => Math.max(1, room() - 2)
  const scrollTo = (n: number) => setScroll(Math.max(0, Math.min(n, Math.max(0, viewer().length - page()))))

  useKeys((evt) => {
    if (evt.eventType === "release" || evt.ctrl || evt.meta) return
    if (open()) {
      if (evt.name === "escape") setOpen(undefined)
      else if (evt.name === "up") scrollTo(scroll() - 1)
      else if (evt.name === "down") scrollTo(scroll() + 1)
      else if (evt.name === "pageup") scrollTo(scroll() - page())
      else if (evt.name === "pagedown" || evt.name === "space") scrollTo(scroll() + page())
      else if (evt.name === "home") scrollTo(0)
      else if (evt.name === "end") scrollTo(viewer().length)
      return
    }
    const to = nextTab(TABS, tab(), evt)
    if (to) {
      evt.preventDefault()
      setOffset(0)
      return setTab(to)
    }
    if (evt.name === "escape") return closeDialog()
    if (tab() !== "order") {
      if (evt.name === "up") scrollRows(offset() - 1)
      else if (evt.name === "down") scrollRows(offset() + 1)
      else if (evt.name === "pageup") scrollRows(offset() - room())
      else if (evt.name === "pagedown") scrollRows(offset() + room())
      return
    }
    const count = selectable().length
    if (count === 0) return
    if (evt.name === "up" || evt.name === "down") {
      const next = (cursor() + (evt.name === "up" ? -1 : 1) + count) % count
      setCursor(next)
      follow(next)
    } else if (evt.name === "return") {
      const line = lines()[selectable()[cursor()]!]
      // The history has a tab of its own.
      if (line?.kind === "row" && line.row.id === "history") {
        evt.preventDefault()
        setOffset(0)
        return setTab("history")
      }
      if (line?.kind === "row" && line.row.text) {
        evt.preventDefault()
        setScroll(0)
        setOpen(line.row)
      }
    }
  })

  const header = () => <TabRow title="Ngữ cảnh" tabs={TABS.map((id) => ({ id, label: TAB_LABEL[id] }))} selected={tab()} />

  return (
    <Show
      when={open()}
      fallback={
        <DialogFrame
          title="Ngữ cảnh"
          header={header()}
          hint={
            tab() === "order"
              ? "↑↓ chọn · enter xem nội dung · ←/→ đổi tab · esc đóng"
              : `${tabRows().length > room() ? "↑↓ cuộn · " : ""}←/→ đổi tab · esc đóng`
          }
        >
          <Switch>
            <Match when={tab() === "overview"}>
              <Rows rows={tabRows()} top={offset()} room={room()} />
            </Match>
            <Match when={tab() === "order"}>
              <OrderList lines={lines()} selected={selectable()[cursor()] ?? -1} top={top()} room={room()} cols={cols()} />
            </Match>
            <Match when={tab() === "history"}>
              <Rows rows={tabRows()} top={offset()} room={room()} />
            </Match>
          </Switch>
        </DialogFrame>
      }
    >
      {(row) => (
        <DialogFrame
          title={`${rowName(row().id)} · ${row().tokens !== undefined ? `~${tok(row().tokens!)} token` : ""}`}
          subtitle={`dòng ${Math.min(viewer().length, scroll() + 1)}–${Math.min(viewer().length, scroll() + page())} / ${viewer().length} · đúng văn bản sẽ gửi${row().truncated ? " (đã cắt theo ngân sách)" : ""}`}
          hint="↑↓ pgup/pgdn cuộn · esc quay lại"
        >
          <For each={viewer().slice(scroll(), scroll() + page())}>
            {(line) => (
              <text fg={color.tx} wrapMode="none" flexShrink={0}>
                {line || " "}
              </text>
            )}
          </For>
        </DialogFrame>
      )}
    </Show>
  )
}

/** Wrap to `cols` cells, grapheme by grapheme (JSON schemas are one long line). */
export function wrapText(text: string, cols: number): string[] {
  const out: string[] = []
  for (const raw of text.replace(/\t/g, "  ").split(/\r?\n/)) {
    if (width(raw) <= cols) {
      out.push(raw)
      continue
    }
    let line = ""
    let used = 0
    for (const { segment } of new Intl.Segmenter().segment(raw)) {
      const w = width(segment)
      if (used + w > cols) {
        out.push(line)
        line = ""
        used = 0
      }
      line += segment
      used += w
    }
    out.push(line)
  }
  return out
}

function sectionNote(section: ContextSection, preview: ContextPreview): string {
  if (section.kind === "system") return "prefix cố định, provider cache được"
  if (section.kind === "tools") {
    const note = preview.report.find((r) => r.id === "tool_schemas")?.note
    const where = preview.toolsFirst ? "Anthropic: đứng trước system trong cache" : "trường tools riêng của request"
    return [where, note].filter(Boolean).join(" · ")
  }
  return "ngữ cảnh → lịch sử → lượt mới"
}

/** The list as lines: each section's header, its blocks, and what sits under a block (servers, deferred tools). */
export function orderLines(preview: ContextPreview): OrderLine[] {
  const out: OrderLine[] = []
  const max = Math.max(1, ...preview.sections.flatMap((s) => s.rows.map((r) => (r.dropped ? 0 : (r.tokens ?? 0)))))
  let n = 0
  preview.sections.forEach((section, i) => {
    if (i > 0) out.push({ kind: "gap" })
    out.push({ kind: "header", section, mark: MARK[i] ?? "•", note: sectionNote(section, preview) })
    for (const row of section.rows) {
      n++
      const fg = section.kind === "messages" ? (row.channel === "context" ? PART.context : row.id === "history" ? PART.history : PART.turn) : SECTION[section.kind].fg
      out.push({ kind: "row", row, n, fg, max })
      if (row.id === "huong_dan_mcp") {
        for (const m of preview.mcp) {
          out.push({ kind: "sub", text: `· ${m.server}: ${tok(m.chars)} ký tự${m.cut ? " · bị cắt ở 2.048 ký tự lúc kết nối" : ""}`, fg: m.cut ? color.tham : color.tx3 })
        }
      }
      if (row.id === "tool_hoan") {
        for (const g of preview.deferredByServer) out.push({ kind: "sub", text: `· ${g.server}: ${g.tools.length} tool chỉ gửi tên`, fg: color.tx3 })
        if (preview.loaded.length > 0) out.push({ kind: "sub", text: `· đã nạp trong hội thoại: ${preview.loaded.join(", ")}`, fg: color.tx3 })
      }
    }
  })
  return out
}

function rowNote(row: ContextRow): { text: string; fg: string } {
  if (row.dropped) return { text: "bỏ (hết ngân sách)", fg: color.tx3 }
  if (row.pending) return { text: row.id === "input" ? "nội dung, @file, ảnh" : "tính lúc gửi", fg: color.tx3 }
  if (row.truncated) return { text: row.note ? `đã cắt bớt · ${row.note}` : "đã cắt bớt", fg: color.tham }
  if (row.count !== undefined) return { text: `${row.count} tool`, fg: color.tx3 }
  return { text: row.note ?? "", fg: color.tx3 }
}

function OrderList(props: { lines: OrderLine[]; selected: number; top: number; room: number; cols: number }) {
  // Columns: cursor 2, number 3, name (the longest, so none is cut), tokens 8, bar, note.
  const nameCols = createMemo(() => {
    const longest = Math.max(...props.lines.map((l) => (l.kind === "row" ? width(rowName(l.row.id)) : 0)), 8)
    return Math.min(longest, Math.max(12, Math.floor(props.cols * 0.4)))
  })
  const barCols = () => (props.cols >= 110 ? 20 : props.cols >= 80 ? 12 : 6)
  const noteCols = () => Math.max(0, props.cols - 2 - 3 - nameCols() - 1 - 8 - 2 - barCols() - 2)
  // A section gap at the top of the window would only push the list down.
  const shown = () =>
    props.lines
      .slice(props.top, props.top + props.room)
      .map((line, i) => ({ line, index: props.top + i }))
      .filter((x, i) => i > 0 || x.line.kind !== "gap")
  const above = () => props.top
  const below = () => Math.max(0, props.lines.length - props.top - props.room)

  return (
    <>
      <For each={shown()}>
        {({ line, index: at }) => {
          const index = () => at
          if (line.kind === "gap") return <text flexShrink={0}> </text>
          if (line.kind === "header") {
            return (
              <text wrapMode="none" flexShrink={0}>
                <span style={{ fg: SECTION[line.section.kind].fg, bold: true }}>{`${line.mark} ${SECTION[line.section.kind].title}`}</span>
                <span style={{ fg: color.tx2 }}>{`  ${tok(line.section.tokens)} token`}</span>
                <span style={{ fg: color.tx3 }}>{truncate(`  · ${line.note}`, Math.max(0, props.cols - 30))}</span>
              </text>
            )
          }
          if (line.kind === "sub") {
            return (
              <text fg={line.fg} wrapMode="none" flexShrink={0}>
                {truncate(`${" ".repeat(5)}${line.text}`, props.cols, true)}
              </text>
            )
          }
          const row = line.row
          const on = () => index() === props.selected
          const note = rowNote(row)
          const dim = row.dropped || row.pending
          const tokens = row.tokens === undefined ? "?" : `${row.pending ? "" : "~"}${tok(row.tokens)}`
          return (
            <text wrapMode="none" flexShrink={0}>
              <span style={{ fg: color.tang, bold: true }}>{on() ? "❯ " : "  "}</span>
              <span style={{ fg: color.tx3 }}>{String(line.n).padStart(2) + " "}</span>
              <span style={{ fg: on() ? color.tang : dim ? color.tx3 : color.tx, bold: on() }}>{pad(rowName(row.id), nameCols())}</span>
              <span style={{ fg: dim ? color.tx3 : color.tx2 }}>{tokens.padStart(9)}</span>
              <span style={{ fg: line.fg }}>{"  " + pad(row.dropped ? "" : mini(row.tokens ?? 0, line.max, barCols()), barCols())}</span>
              <span style={{ fg: note.fg }}>{"  " + truncate(note.text, noteCols())}</span>
            </text>
          )
        }}
      </For>
      <Show when={above() > 0 || below() > 0}>
        <text fg={color.tx3} wrapMode="none">
          {[above() > 0 ? `↑ ${above()} dòng` : "", below() > 0 ? `↓ ${below()} dòng` : ""].filter(Boolean).join(" · ")}
        </text>
      </Show>
    </>
  )
}

/** One terminal row of a tab, as coloured pieces; [] is a blank row. Prebuilt rows let a tab scroll instead of being clipped. */
export type Seg = { text: string; fg: string; bold?: boolean }
export type Row = Seg[]

/** A text wrapped on word boundaries to `cols` cells, as rows of one colour. */
function textRows(text: string, fg: string, cols: number): Row[] {
  const rows: Row[] = []
  let line = ""
  for (const word of text.split(/\s+/).filter(Boolean)) {
    const next = line ? `${line} ${word}` : word
    if (width(next) <= cols) line = next
    else {
      if (line) rows.push([{ text: line, fg }])
      // A word longer than a row (a long path) is cut by cells.
      const parts = wrapText(word, cols)
      rows.push(...parts.slice(0, -1).map((p) => [{ text: p, fg }]))
      line = parts.at(-1) ?? ""
    }
  }
  if (line) rows.push([{ text: line, fg }])
  return rows
}

interface LegendItem {
  label: string
  value: number
  fg: string
  total: number
  approx?: boolean
}

/** "■ name number · share" for each part, packed into rows of `cols` cells. */
export function legendRows(items: LegendItem[], cols: number): Row[] {
  const rows: Row[] = []
  let row: Row = []
  let used = 0
  for (const item of items) {
    const share = item.total > 0 && item.value > 0 ? ` · ${percent(item.value, item.total)}` : ""
    const parts: Seg[] = [
      { text: "■ ", fg: item.fg },
      { text: item.label, fg: color.tx },
      { text: ` ${item.approx ? "~" : ""}${tok(item.value)}`, fg: color.tx2 },
      { text: share, fg: color.tx3 },
    ]
    const cells = parts.reduce((n, p) => n + width(p.text), 0)
    const gap = row.length > 0 ? 3 : 0
    if (row.length > 0 && used + gap + cells > cols) {
      rows.push(row)
      row = []
      used = 0
    }
    if (row.length > 0) row.push({ text: "   ", fg: color.tx3 })
    row.push(...parts)
    used += (row.length > parts.length ? 3 : 0) + cells
  }
  if (row.length > 0) rows.push(row)
  return rows
}

const title = (text: string, rest: Seg[] = []): Row => [{ text, fg: color.tx, bold: true }, ...rest]

/** Tokens of the next request by part, estimated (chars/4). */
export function composition(preview: ContextPreview) {
  const of = (kind: SectionKind) => preview.sections.find((s) => s.kind === kind)
  const messages = of("messages")?.rows ?? []
  const count = (rows: ContextRow[]) => rows.reduce((n, r) => n + (r.dropped ? 0 : (r.tokens ?? 0)), 0)
  return {
    system: of("system")?.tokens ?? 0,
    tools: of("tools")?.tokens ?? 0,
    context: count(messages.filter((r) => r.channel === "context")),
    history: count(messages.filter((r) => r.id === "history")),
    turn: count(messages.filter((r) => r.channel === "reminder")),
  }
}

/** Tổng quan: the window, what the next request is made of, the provider's cache split. */
export function overviewRows(preview: ContextPreview, cols: number): Row[] {
  const rows: Row[] = []
  const bar = Math.min(cols, 120)
  const parts = composition(preview)
  const estimate = Object.values(parts).reduce((n, v) => n + v, 0)
  rows.push([{ text: truncate(`${preview.model} · hạng ${preview.tier}`, cols), fg: color.tx2 }])

  // The window: what the provider counted, the auto-compaction threshold, the answer reserve.
  const l = contextLimits()
  rows.push([])
  if (!l) rows.push(...textRows("Chưa biết cửa sổ context của model này (catalog không ghi), nên không vẽ thanh cửa sổ.", color.tx3, cols))
  else {
    const used = state.contextTokens
    const measured = used !== undefined
    rows.push(title("Cửa sổ ", [{ text: `${tok(l.window)} token${l.capped ? " (trần compactWindow)" : ""}`, fg: color.tx2 }]))
    rows.push(
      gauge(
        {
          total: l.window,
          used: used ?? estimate,
          marker: state.autoCompactOff ? undefined : l.threshold,
          reserve: l.reserve,
          colors: { used: measured ? color.tang : color.tx2, free: color.rule, marker: color.tham, reserve: color.tx3 },
        },
        bar,
      ),
    )
    const usedText = measured
      ? `đang dùng ${tok(used!)} (${percent(used!, l.window)}) · ${state.contextEstimated ? "ước lượng" : "provider đếm"}`
      : `chưa có request · ước lượng ~${tok(estimate)} (${percent(estimate, l.window)})`
    const legend: Seg[][] = [
      [
        { text: "■ ", fg: measured ? color.tang : color.tx2 },
        { text: usedText, fg: color.tx },
      ],
      [{ text: state.autoCompactOff ? "tự nén tắt" : `│ tự nén ở ${tok(l.threshold)} (${state.compactPercent}%)`, fg: color.tham }],
      [{ text: `▒ chừa ${tok(l.reserve)} cho trả lời`, fg: color.tx3 }],
    ]
    rows.push(...packRows(legend, cols))
  }

  // What the next request is made of: the parts in send order.
  rows.push([])
  rows.push(title("Lượt tới gồm ", [{ text: `~${tok(estimate)} token`, fg: color.tx2 }, { text: " · ước lượng chars/4, chưa gồm tin bạn sắp gõ", fg: color.tx3 }]))
  const items: (LegendItem & { show: boolean })[] = [
    { label: "System prompt", value: parts.system, fg: PART.system, total: estimate, show: true },
    { label: "Tool", value: parts.tools, fg: PART.tools, total: estimate, show: parts.tools > 0 },
    { label: "Ngữ cảnh", value: parts.context, fg: PART.context, total: estimate, show: parts.context > 0 },
    { label: "Lịch sử", value: parts.history, fg: PART.history, total: estimate, show: true },
    { label: "Nhắc nhở lượt mới", value: parts.turn, fg: PART.turn, total: estimate, show: parts.turn > 0 },
  ]
  rows.push(stacked(items.map((i) => ({ value: i.value, fg: i.fg })), bar))
  rows.push(...legendRows(items.filter((i) => i.show), cols))

  // The provider's prompt cache on the last request: what was read, written, and sent uncached.
  rows.push([])
  rows.push(title("Cache request trước", [{ text: " · provider đếm", fg: color.tx3 }]))
  const r = state.lastRequest
  if (!r || (r.noCache === undefined && r.cacheRead === undefined)) {
    rows.push(...textRows(r ? "Provider không báo số token cache cho request trước." : "Chưa có request nào trong phiên (hoặc vừa nén / đổi model).", color.tx3, cols))
  } else {
    const read = r.cacheRead ?? 0
    const write = r.cacheWrite ?? 0
    const uncached = r.noCache ?? Math.max(0, r.input - read - write)
    rows.push(
      stacked(
        [
          { value: read, fg: color.tang },
          { value: write, fg: color.san },
          { value: uncached, fg: color.tham },
        ],
        bar,
      ),
    )
    rows.push(
      ...legendRows(
        [
          { label: "đọc từ cache", value: read, fg: color.tang, total: r.input },
          ...(write > 0 ? [{ label: "ghi vào cache", value: write, fg: color.san, total: r.input }] : []),
          { label: "uncached", value: uncached, fg: color.tham, total: r.input },
        ],
        cols,
      ),
    )
    const t = state.lastTurnCache
    if (t) {
      rows.push(
        ...textRows(
          `Cả lượt trước: ${t.requests} request · ${tok(t.input)} token vào` +
            (t.uncached !== undefined ? ` · uncached ${tok(t.uncached)} (${percent(t.uncached, t.input)})` : " · có request không báo phần uncached"),
          color.tx2,
          cols,
        ),
      )
    }
  }
  // Why the request cached its whole prompt again, when its tools differ from the previous request's.
  if (r?.toolChange) rows.push(...textRows(toolChangeText(r.toolChange), color.tham, cols))

  if (Object.keys(state.agents).length > 0) rows.push([], ...textRows(subagentLine(), color.tx2, cols))
  for (const line of preview.unreadable) rows.push([], ...textRows(line, color.tham, cols))
  rows.push([], ...textRows(`Prompt: ${PROMPTS_DIR} · hồ sơ: INVESTOR.md (/profile) · skill: ${SKILLS_DIR}`, color.tx3, cols))
  return rows
}

/** Pieces of one legend packed into rows, 3 spaces apart. */
function packRows(pieces: Seg[][], cols: number): Row[] {
  const rows: Row[] = []
  let row: Row = []
  let used = 0
  for (const piece of pieces) {
    const cells = piece.reduce((n, p) => n + width(p.text), 0)
    if (row.length > 0 && used + 3 + cells > cols) {
      rows.push(row)
      row = []
      used = 0
    }
    if (row.length > 0) {
      row.push({ text: "   ", fg: color.tx3 })
      used += 3
    }
    row.push(...piece.map((p) => ({ ...p, text: truncate(p.text, cols, true) })))
    used += cells
  }
  if (row.length > 0) rows.push(row)
  return rows
}

/** One part of the history: name, tokens, a mini bar against the largest part, a note. */
function historyRow(label: string, tokens: number, max: number, fg: string, cols: number, note?: string, indent = false): Row {
  const nameCols = 24
  const barCols = cols >= 100 ? 24 : 12
  return [
    { text: pad(`${indent ? "  · " : ""}${label}`, nameCols), fg: indent ? color.tx2 : color.tx },
    { text: `~${tok(tokens)}`.padStart(9), fg: color.tx2 },
    { text: "  " + pad(mini(tokens, max, barCols), barCols), fg },
    { text: note ? "  " + truncate(note, Math.max(0, cols - nameCols - 9 - barCols - 4)) : "", fg: color.tx3 },
  ]
}

/** Lịch sử: what the history is made of, tool results per tool. */
export function historyRows(preview: ContextPreview, cols: number): Row[] {
  const h = preview.history
  if (h.messages === 0) return textRows("Chưa có lịch sử: lượt tới chỉ gồm system prompt, tool và tin bạn gõ.", color.tx2, cols)
  const parts = [
    { label: "Bản tóm tắt nén", value: h.summary ?? 0, fg: color.tran },
    { label: "Bạn gõ", value: h.user, fg: color.tx },
    { label: "Nhắc nhở đã gửi", value: h.reminders, fg: color.tx2 },
    { label: "Model trả lời", value: h.assistant, fg: color.tang },
    { label: `Gọi tool (${h.toolCalls.count})`, value: h.toolCalls.tokens, fg: color.san },
    { label: `Kết quả tool (${h.toolResults.count})`, value: h.toolResults.tokens, fg: color.tham, results: true },
  ]
  const max = Math.max(1, ...parts.map((x) => x.value))
  const shares = parts.reduce((n, x) => n + x.value, 0)
  const rows: Row[] = [
    title(`${h.turns} lượt`, [
      { text: `${h.summary !== undefined ? " + bản tóm tắt" : ""} · ${h.messages} tin nhắn · ~${tok(h.total)} token`, fg: color.tx2 },
      { text: " · ước lượng chars/4", fg: color.tx3 },
    ]),
    stacked(parts.map((x) => ({ value: x.value, fg: x.fg })), Math.min(cols, 120)),
    ...legendRows(parts.filter((x) => x.value > 0).map((x) => ({ label: x.label.replace(/ \(\d+\)$/, ""), value: x.value, fg: x.fg, total: shares, approx: true })), cols),
    [],
  ]
  for (const x of parts) {
    if (x.value <= 0) continue
    const pruned = x.results && h.toolResults.pruned > 0 ? `${h.toolResults.pruned} kết quả cũ đã cắt bớt` : undefined
    rows.push(historyRow(x.label, x.value, max, x.fg, cols, pruned))
    if (!x.results) continue
    for (const t of h.byTool.slice(0, 5)) rows.push(historyRow(`${t.name} (${t.count})`, t.tokens, max, x.fg, cols, undefined, true))
    if (h.byTool.length > 5) rows.push([{ text: `    … ${h.byTool.length - 5} tool khác`, fg: color.tx3 }])
  }
  if (h.images > 0) rows.push([{ text: `Ảnh: ${h.images} (mỗi ảnh tính ~1.600 token)`, fg: color.tx2 }])
  rows.push([])
  rows.push(
    ...textRows(
      `Từng phần ước lượng riêng nên cộng lại có thể lệch tổng một chút.${
        state.contextTokens !== undefined && !state.contextEstimated ? ` Provider đếm cả request trước: ${tok(state.contextTokens)} token.` : ""
      }`,
      color.tx3,
      cols,
    ),
  )
  return rows
}

/** A window of prebuilt rows; never taller than `room` (+ the scroll line), so nothing is clipped. */
function Rows(props: { rows: Row[]; top: number; room: number }) {
  const overflow = () => props.rows.length > props.room
  const shown = () => props.rows.slice(props.top, props.top + (overflow() ? props.room : props.rows.length))
  const below = () => Math.max(0, props.rows.length - props.top - props.room)
  return (
    <>
      <For each={shown()}>
        {(row) => (
          <text wrapMode="none" flexShrink={0}>
            {row.length === 0 ? " " : ""}
            <For each={row}>{(s) => <span style={{ fg: s.fg, bold: s.bold }}>{s.text}</span>}</For>
          </text>
        )}
      </For>
      <Show when={overflow()}>
        <text fg={color.tx3} wrapMode="none" flexShrink={0}>
          {[props.top > 0 ? `↑ ${props.top} dòng` : "", below() > 0 ? `↓ ${below()} dòng` : ""].filter(Boolean).join(" · ")}
        </text>
      </Show>
    </>
  )
}

/** Subagents of this session: count and billed tokens (sum over their requests, not comparable to ctx %). */
function subagentLine() {
  const all = Object.values(state.agents)
  const tokens = all.reduce((n, a) => n + a.usage.input + a.usage.output, 0)
  return `Subagent: ${all.length} lần · ${groupDigits(tokens)} token tính phí (cộng mọi request của subagent, không tính vào ctx)`
}
