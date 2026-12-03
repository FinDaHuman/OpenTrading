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
import { closeDialog, contextLimits, state } from "../state"
import { color } from "../theme"
import { gauge, mini, percent, stacked, type Part, type Span } from "../ui/bar"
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
  const p = () => props.preview

  /** Rows the frame can hold under the tab row (frame and hint take the rest; DialogFrame clips silently). */
  const room = () => Math.max(6, dims().height - 12)
  /** Columns inside the frame's padding. */
  const cols = () => Math.max(40, dims().width - 4)

  const lines = createMemo(() => orderLines(p()))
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
      return setTab(to)
    }
    if (evt.name === "escape") return closeDialog()
    if (tab() !== "order") return
    const count = selectable().length
    if (count === 0) return
    if (evt.name === "up" || evt.name === "down") {
      const next = (cursor() + (evt.name === "up" ? -1 : 1) + count) % count
      setCursor(next)
      follow(next)
    } else if (evt.name === "return") {
      const line = lines()[selectable()[cursor()]!]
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
          hint={tab() === "order" ? "↑↓ chọn · enter xem nội dung · ←/→ đổi tab · esc đóng" : "←/→ đổi tab · esc đóng"}
        >
          <Switch>
            <Match when={tab() === "overview"}>
              <Overview preview={p()} cols={cols()} />
            </Match>
            <Match when={tab() === "order"}>
              <OrderList lines={lines()} selected={selectable()[cursor()] ?? -1} top={top()} room={room()} cols={cols()} />
            </Match>
            <Match when={tab() === "history"}>
              <HistoryTab preview={p()} cols={cols()} />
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
              <text fg={color.tx} wrapMode="none">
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

/** A bar and its legend: "■ name number · share" for each part. */
function Legend(props: { items: { label: string; value: number; fg: string; total: number; approx?: boolean; hide?: boolean }[] }) {
  return (
    <text wrapMode="word">
      <For each={props.items.filter((i) => !i.hide)}>
        {(item, i) => (
          <>
            <span style={{ fg: item.fg }}>{`${i() > 0 ? "   " : ""}■ `}</span>
            <span style={{ fg: color.tx }}>{item.label}</span>
            <span style={{ fg: color.tx2 }}>{` ${item.approx ? "~" : ""}${tok(item.value)}`}</span>
            <span style={{ fg: color.tx3 }}>{item.total > 0 && item.value > 0 ? ` · ${percent(item.value, item.total)}` : ""}</span>
          </>
        )}
      </For>
    </text>
  )
}

function Bar(props: { spans: Span[] }) {
  return (
    <text wrapMode="none">
      <For each={props.spans}>{(s) => <span style={{ fg: s.fg }}>{s.text}</span>}</For>
    </text>
  )
}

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

function Overview(props: { preview: ContextPreview; cols: number }) {
  const limits = () => contextLimits()
  const parts = () => composition(props.preview)
  const estimate = () => Object.values(parts()).reduce((n, v) => n + v, 0)
  const barCols = () => Math.min(props.cols, 120)
  const used = () => state.contextTokens
  const request = () => state.lastRequest
  const turn = () => state.lastTurnCache

  const compositionParts = (): Part[] => [
    { value: parts().system, fg: PART.system },
    { value: parts().tools, fg: PART.tools },
    { value: parts().context, fg: PART.context },
    { value: parts().history, fg: PART.history },
    { value: parts().turn, fg: PART.turn },
  ]

  return (
    <>
      <text fg={color.tx2} wrapMode="none">
        {truncate(`${props.preview.model} · hạng ${props.preview.tier}`, props.cols)}
      </text>

      {/* The window: what the provider counted, the auto-compaction threshold, the answer reserve. */}
      <Show
        when={limits()}
        fallback={
          <text fg={color.tx3} marginTop={1} wrapMode="word">
            Chưa biết cửa sổ context của model này (catalog không ghi), nên không vẽ thanh cửa sổ.
          </text>
        }
      >
        {(l) => (
          <>
            <text marginTop={1} wrapMode="none">
              <span style={{ fg: color.tx, bold: true }}>Cửa sổ </span>
              <span style={{ fg: color.tx2 }}>{`${tok(l().window)} token${l().capped ? " (trần compactWindow)" : ""}`}</span>
            </text>
            <Bar
              spans={gauge(
                {
                  total: l().window,
                  used: used() ?? estimate(),
                  marker: state.autoCompactOff ? undefined : l().threshold,
                  reserve: l().reserve,
                  colors: { used: used() !== undefined ? color.tang : color.tx2, free: color.rule, marker: color.tham, reserve: color.tx3 },
                },
                barCols(),
              )}
            />
            <text wrapMode="word">
              <span style={{ fg: used() !== undefined ? color.tang : color.tx2 }}>■ </span>
              <span style={{ fg: color.tx }}>
                {used() !== undefined
                  ? `đang dùng ${tok(used()!)} (${percent(used()!, l().window)}) · ${state.contextEstimated ? "ước lượng" : "provider đếm"}`
                  : `chưa có request · ước lượng ~${tok(estimate())} (${percent(estimate(), l().window)})`}
              </span>
              <span style={{ fg: color.tham }}>{state.autoCompactOff ? "   tự nén tắt" : `   │ tự nén ở ${tok(l().threshold)} (${state.compactPercent}%)`}</span>
              <span style={{ fg: color.tx3 }}>{`   ▒ chừa ${tok(l().reserve)} cho trả lời`}</span>
            </text>
          </>
        )}
      </Show>

      {/* What the next request is made of: the parts in send order. */}
      <text marginTop={1} wrapMode="none">
        <span style={{ fg: color.tx, bold: true }}>Lượt tới gồm </span>
        <span style={{ fg: color.tx2 }}>{`~${tok(estimate())} token`}</span>
        <span style={{ fg: color.tx3 }}>{" · ước lượng chars/4, chưa gồm tin bạn sắp gõ"}</span>
      </text>
      <Bar spans={stacked(compositionParts(), barCols())} />
      <Legend
        items={[
          { label: "System prompt", value: parts().system, fg: PART.system, total: estimate() },
          { label: "Tool", value: parts().tools, fg: PART.tools, total: estimate(), hide: parts().tools === 0 },
          { label: "Ngữ cảnh", value: parts().context, fg: PART.context, total: estimate(), hide: parts().context === 0 },
          { label: "Lịch sử", value: parts().history, fg: PART.history, total: estimate() },
          { label: "Nhắc nhở lượt mới", value: parts().turn, fg: PART.turn, total: estimate(), hide: parts().turn === 0 },
        ]}
      />

      {/* The provider's prompt cache on the last request: what was read, written, and sent uncached. */}
      <text marginTop={1} wrapMode="none">
        <span style={{ fg: color.tx, bold: true }}>Cache request trước</span>
        <span style={{ fg: color.tx3 }}>{" · provider đếm"}</span>
      </text>
      <Show
        when={request()?.noCache !== undefined || request()?.cacheRead !== undefined ? request() : undefined}
        fallback={
          <text fg={color.tx3} wrapMode="word">
            {request() ? "Provider không báo số token cache cho request trước." : "Chưa có request nào trong phiên (hoặc vừa nén / đổi model)."}
          </text>
        }
      >
        {(r) => {
          const read = () => r().cacheRead ?? 0
          const write = () => r().cacheWrite ?? 0
          const uncached = () => r().noCache ?? Math.max(0, r().input - read() - write())
          return (
            <>
              <Bar
                spans={stacked(
                  [
                    { value: read(), fg: color.tang },
                    { value: write(), fg: color.san },
                    { value: uncached(), fg: color.tham },
                  ],
                  barCols(),
                )}
              />
              <Legend
                items={[
                  { label: "đọc từ cache", value: read(), fg: color.tang, total: r().input },
                  { label: "ghi vào cache", value: write(), fg: color.san, total: r().input, hide: write() === 0 },
                  { label: "uncached", value: uncached(), fg: color.tham, total: r().input },
                ]}
              />
              <Show when={turn()}>
                {(t) => (
                  <text fg={color.tx2} wrapMode="word">
                    {`Cả lượt trước: ${t().requests} request · ${tok(t().input)} token vào` +
                      (t().uncached !== undefined ? ` · uncached ${tok(t().uncached!)} (${percent(t().uncached!, t().input)})` : " · có request không báo phần uncached")}
                  </text>
                )}
              </Show>
            </>
          )
        }}
      </Show>

      <Show when={Object.keys(state.agents).length > 0}>
        <text fg={color.tx2} marginTop={1} wrapMode="word">
          {subagentLine()}
        </text>
      </Show>
      <For each={props.preview.unreadable}>
        {(line) => (
          <text fg={color.tham} marginTop={1} wrapMode="word">
            {line}
          </text>
        )}
      </For>
      <text fg={color.tx3} marginTop={1} wrapMode="word">
        {`Prompt: ${PROMPTS_DIR} · hồ sơ: INVESTOR.md (/profile) · skill: ${SKILLS_DIR}`}
      </text>
    </>
  )
}

/** One part of the history: name, tokens, a mini bar against the largest part, a note. */
function HistoryRow(props: { label: string; tokens: number; max: number; fg: string; note?: string; cols: number; indent?: boolean }) {
  const nameCols = 24
  const barCols = () => (props.cols >= 100 ? 24 : 12)
  return (
    <text wrapMode="none">
      <span style={{ fg: props.indent ? color.tx2 : color.tx }}>{pad(`${props.indent ? "  · " : ""}${props.label}`, nameCols)}</span>
      <span style={{ fg: color.tx2 }}>{`~${tok(props.tokens)}`.padStart(9)}</span>
      <span style={{ fg: props.fg }}>{"  " + pad(mini(props.tokens, props.max, barCols()), barCols())}</span>
      <span style={{ fg: color.tx3 }}>{props.note ? "  " + truncate(props.note, Math.max(0, props.cols - nameCols - 9 - barCols() - 4)) : ""}</span>
    </text>
  )
}

function HistoryTab(props: { preview: ContextPreview; cols: number }) {
  const h = () => props.preview.history
  const parts = () => [
    { label: "Bản tóm tắt nén", value: h().summary ?? 0, fg: color.tran },
    { label: "Bạn gõ", value: h().user, fg: color.tx },
    { label: "Nhắc nhở đã gửi", value: h().reminders, fg: color.tx2 },
    { label: "Model trả lời", value: h().assistant, fg: color.tang },
    { label: "Gọi tool", value: h().toolCalls.tokens, fg: color.san },
    { label: "Kết quả tool", value: h().toolResults.tokens, fg: color.tham },
  ]
  const max = () => Math.max(1, ...parts().map((x) => x.value))
  const shares = () => parts().reduce((n, x) => n + x.value, 0)
  const barCols = () => Math.min(props.cols, 120)

  return (
    <Show
      when={h().messages > 0}
      fallback={
        <text fg={color.tx2} wrapMode="word">
          Chưa có lịch sử: lượt tới chỉ gồm system prompt, tool và tin bạn gõ.
        </text>
      }
    >
      <text wrapMode="none">
        <span style={{ fg: color.tx, bold: true }}>{`${h().turns} lượt`}</span>
        <span style={{ fg: color.tx2 }}>{`${h().summary !== undefined ? " + bản tóm tắt" : ""} · ${h().messages} tin nhắn · ~${tok(h().total)} token`}</span>
        <span style={{ fg: color.tx3 }}>{" · ước lượng chars/4"}</span>
      </text>
      <Bar spans={stacked(parts().map((x) => ({ value: x.value, fg: x.fg })), barCols())} />
      <Legend items={parts().map((x) => ({ label: x.label, value: x.value, fg: x.fg, total: shares(), approx: true, hide: x.value === 0 }))} />
      <box marginTop={1} flexDirection="column">
        <For each={parts().filter((x) => x.value > 0)}>
          {(x) => (
            <>
              <HistoryRow
                label={x.label === "Gọi tool" ? `Gọi tool (${h().toolCalls.count})` : x.label === "Kết quả tool" ? `Kết quả tool (${h().toolResults.count})` : x.label}
                tokens={x.value}
                max={max()}
                fg={x.fg}
                note={x.label === "Kết quả tool" && h().toolResults.pruned > 0 ? `${h().toolResults.pruned} kết quả cũ đã cắt bớt` : undefined}
                cols={props.cols}
              />
              <Show when={x.label === "Kết quả tool"}>
                <For each={h().byTool.slice(0, 5)}>
                  {(t) => <HistoryRow label={`${t.name} (${t.count})`} tokens={t.tokens} max={max()} fg={x.fg} cols={props.cols} indent />}
                </For>
                <Show when={h().byTool.length > 5}>
                  <text fg={color.tx3} wrapMode="none">{`    … ${h().byTool.length - 5} tool khác`}</text>
                </Show>
              </Show>
            </>
          )}
        </For>
      </box>
      <Show when={h().images > 0}>
        <text fg={color.tx2} wrapMode="none">{`Ảnh: ${h().images} (mỗi ảnh tính ~1.600 token)`}</text>
      </Show>
      <text fg={color.tx3} marginTop={1} wrapMode="word">
        {`Từng phần ước lượng riêng nên cộng lại có thể lệch tổng một chút.${
          state.contextTokens !== undefined && !state.contextEstimated ? ` Provider đếm cả request trước: ${tok(state.contextTokens)} token.` : ""
        }`}
      </text>
    </Show>
  )
}

/** Subagents of this session: count and billed tokens (sum over their requests, not comparable to ctx %). */
function subagentLine() {
  const all = Object.values(state.agents)
  const tokens = all.reduce((n, a) => n + a.usage.input + a.usage.output, 0)
  return `Subagent: ${all.length} lần · ${groupDigits(tokens)} token tính phí (cộng mọi request của subagent, không tính vào ctx)`
}
