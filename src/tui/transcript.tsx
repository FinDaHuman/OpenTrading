import { ScrollBoxRenderable } from "@opentui/core"
import { extend, useRenderer, useTerminalDimensions } from "@opentui/solid"
import { createMemo, createSignal, For, Match, onCleanup, Show, Switch } from "solid-js"
import { attachTranscript, scrollAcceleration, scrollTranscript } from "./scroll"
import { state, type Line } from "./state"
import { color, markdownStyle } from "./theme"
import { ChartBox } from "./ui/chart-box"
import { truncate } from "./ui/text"
import { STREAM_CURSOR, streamView } from "./ui/stream-view"
import { CardRow } from "./card-row"
import { useSpinner } from "./ui/clock"
import { fmtElapsed } from "./activity"
import { LEGACY_TODO_PREFIX, TODO_PREFIX } from "../core/tools/todos"
import { loadedPrefixOf } from "../core/tools/search"
import { SOURCE_FAILED_PREFIX } from "../core/tools/outcome"
import { AUTO_BLOCK_PREFIXES, prefixOf, USER_DENY_PREFIXES, userNoteOf } from "../core/permission/denial"
import { isSpawn, SubagentRow } from "./subagent-row"
import { DESK_RUN } from "../core/desk/tool"
import { DeskCard, deskRunIdOf, isLiveRun, runSummary } from "./desk-card"
import { linkMarkdown, linkSegments, useLinks } from "./file-links"

/**
 * Cuộc hội thoại, theo phong cách của Claude Code:
 *   ❯ những gì bạn đã gõ
 *   ● một câu trả lời, hoặc một tool call có dấu chấm thể hiện state của nó
 *     ⎿  kết quả của tool, vài dòng, "… +N dòng (ctrl+o để mở rộng)"
 */

type ToolLine = Extract<Line, { kind: "tool" }>

const COLLAPSED_LINES = 3
const COLLAPSED_ERROR_LINES = 10
const RESULT = "  ⎿  "
const RESULT_CONT = "     "

function duration(ms?: number) {
  if (ms === undefined) return ""
  return ms < 1000 ? ` · ${ms}ms` : ` · ${(ms / 1000).toFixed(1)}s`
}

/** Các dòng đầu của output một tool, hoặc toàn bộ khi ctrl+o bật. */
function preview(output: string, expanded: boolean, max: number) {
  const lines = output.replace(/\r\n/g, "\n").trimEnd().split("\n")
  // Claude Code: nếu chỉ đúng một dòng bị ẩn, hiển thị luôn dòng đó thay vì "+1 line".
  if (expanded || lines.length <= max + 1) return { lines, hidden: 0 }
  return { lines: lines.slice(0, max), hidden: lines.length - max }
}

const sourceFailed = (line: ToolLine) => line.status === "ok" && (line.output ?? "").startsWith(SOURCE_FAILED_PREFIX)

/** Những gì một dòng tool nói dưới header của nó, ngoài output thô. */
function summary(line: ToolLine): { tone: "ok" | "denied" | "answers" | "warning"; lines: string[]; wrap?: boolean } | undefined {
  const out = line.output ?? ""
  // Nguồn thất bại dù lời gọi thành công: hiển thị thông báo, không phải phần envelope (ctrl+o hiển thị nó).
  if (sourceFailed(line) && !state.expandTools) return { tone: "warning", lines: [out.split("\n", 1)[0]!], wrap: true }
  // Panel được ghim hiển thị danh sách; transcript giữ một dòng (ctrl+o để xem danh sách).
  if (line.status === "ok" && (out.startsWith(TODO_PREFIX) || out.startsWith(LEGACY_TODO_PREFIX)) && !state.expandTools) return { tone: "ok", lines: [] }
  // Một deferred tool được gọi trước khi nạp: chính lời gọi đã nạp nó. Một câu; ctrl+o hiển thị
  // các tham số mà model nhận được cùng nó.
  if (line.status === "error" && loadedPrefixOf(out) && !state.expandTools) {
    return { tone: "ok", lines: [out.split("\n")[1] ?? out], wrap: true }
  }
  // Thẻ trực tiếp dưới dòng nói phần còn lại.
  if (line.name === DESK_RUN && line.status === "ok" && deskRunIdOf(out)) return { tone: "ok", lines: [out.split("\n")[0] ?? out] }
  // Khối bị chặn của auto mode: dòng tóm tắt của nó; ctrl+o hiển thị những gì model đã được báo.
  // Cả hai ngôn ngữ: các session lưu trước 20/11/2026 chứa các tiền tố tiếng Việt.
  if (line.status === "error" && prefixOf(out, AUTO_BLOCK_PREFIXES) && !state.expandTools) {
    return { tone: "denied", lines: [`✘ ${out.split("\n")[0]} · /permissions để cho thử lại`], wrap: true }
  }
  const denied = line.status === "error" ? prefixOf(out, USER_DENY_PREFIXES) : undefined
  if (denied) {
    const note = userNoteOf(out)
    // Một lần chuyển giao mà người dùng từ chối giữ lại lý do của auto mode: "(auto mode đã chặn [nhãn]: lý do)".
    const auto = /^ \(auto mode (?:had blocked it|đã chặn)[^\n]*\)(?=\.)/.exec(out.slice(denied.length))?.[0] ?? ""
    return { tone: "denied", lines: [`✘ Đã từ chối${auto}${note ? ` — "${note}"` : ""}`], wrap: Boolean(auto) }
  }
  if (line.status === "ok" && (out.startsWith("The user answered:") || out.startsWith("Người dùng đã trả lời:"))) {
    const pairs = [...out.matchAll(/("(?:[^"\\]|\\.)*")=("(?:[^"\\]|\\.)*")/g)].map((m) => `· ${JSON.parse(m[1]!)} → ${JSON.parse(m[2]!)}`)
    if (pairs.length > 0) return { tone: "answers", lines: pairs }
  }
  return undefined
}

function ToolRow(props: { line: ToolLine; first: boolean; width: number }) {
  // Chỉ các dòng đang chạy mới đăng ký theo đồng hồ; các dòng đã xong không tốn gì.
  const frame = useSpinner(() => props.line.status === "running")

  const waiting = () =>
    props.line.status === "running"
      ? state.approval?.callId === props.line.callId
        ? "Đang chờ bạn xác nhận…"
        : state.question?.callId === props.line.callId
          ? "Đang chờ bạn trả lời…"
          : undefined
      : undefined
  const dot = () => (waiting() ? "△" : props.line.status === "running" ? frame() : "●")
  const dotColor = () => (waiting() ? color.tham : props.line.status === "running" || sourceFailed(props.line) ? color.tham : props.line.status === "ok" ? color.tang : color.giam)
  const special = () => summary(props.line)
  const out = () =>
    preview(props.line.output ?? "", state.expandTools, props.line.status === "error" ? COLLAPSED_ERROR_LINES : COLLAPSED_LINES)
  const textWidth = () => Math.max(10, props.width - RESULT.length)
  // Một deferred tool vừa được lời gọi nạp không phải là lỗi: màu xám, không phải đỏ.
  const loaded = () => Boolean(loadedPrefixOf(props.line.output ?? ""))
  const outColor = () => (props.line.status === "error" && !loaded() ? color.giam : color.tx3)

  /** Dòng kết quả đầu tiên có "  ⎿  ", các dòng còn lại thẳng hàng bên dưới nó. */
  const prefix = (first: boolean) => (first && !props.line.decision ? RESULT : RESULT_CONT)

  return (
    <box flexDirection="column" marginTop={props.first ? 1 : 0} flexShrink={0}>
      {/* ctrl+o hiển thị toàn bộ lời gọi: nhãn xuống dòng dưới chính nó thay vì kết thúc bằng "…". */}
      <box flexDirection="row" height={state.expandTools ? undefined : 1} flexShrink={0}>
        <Gutter glyph={dot()} fg={dotColor()} />
        <text wrapMode={state.expandTools ? "word" : "none"} flexGrow={state.expandTools ? 1 : 0} flexShrink={state.expandTools ? 1 : 0}>
          <Linked text={state.expandTools ? props.line.label.replace(/\s+/g, " ") : truncate(props.line.label, props.width - 14)} fg={color.tx} bold />
          <span style={{ fg: color.tx3 }}>{duration(props.line.durationMs)}</span>
        </text>
      </box>
      <Show when={props.line.decision}>
        <ResultLine prefix={RESULT} text={props.line.decision!} fg={color.tx3} />
      </Show>
      <Switch>
        <Match when={waiting()}>
          <ResultLine prefix={prefix(true)} text={waiting()!} fg={color.tham} />
        </Match>
        <Match when={special()}>
          {(s) => (
            <For each={s().lines}>
              {(row, i) =>
                s().wrap ? (
                  <ResultLine prefix={prefix(i() === 0)} text={row} fg={s().tone === "warning" ? color.tham : color.tx2} wrap />
                ) : (
                  <ResultLine prefix={prefix(i() === 0)} text={truncate(row, textWidth())} fg={s().tone === "denied" ? color.giam : color.tx2} />
                )
              }
            </For>
          )}
        </Match>
        <Match when={props.line.output}>
          {/* ctrl+o hiển thị mọi ký tự: dòng dài xuống dòng dưới cột ⎿ thay vì kết thúc bằng "…". */}
          <For each={out().lines}>
            {(row, i) => (
              <Show
                when={state.expandTools}
                fallback={<ResultLine prefix={prefix(i() === 0)} text={truncate(row, textWidth(), true)} fg={outColor()} />}
              >
                <ResultLine prefix={prefix(i() === 0)} text={row.replace(/\t/g, "  ").trimEnd()} fg={outColor()} wrap />
              </Show>
            )}
          </For>
          <Show when={out().hidden > 0}>
            <ResultLine prefix={RESULT_CONT} text={`… +${out().hidden} dòng (ctrl+o để mở rộng)`} fg={color.tx3} />
          </Show>
        </Match>
      </Switch>
    </box>
  )
}

/** Dưới một dòng desk_run: thẻ trực tiếp khi lần chạy đang diễn ra, một dòng khi nó đã kết thúc (ctrl+o: thẻ). */
function DeskRunBlock(props: { line: ToolLine; width: number }) {
  const run = () => {
    const id = deskRunIdOf(props.line.output)
    return id ? state.deskRuns[id] : undefined
  }
  return (
    <Show when={run()}>
      {(r) => (
        <Show
          when={isLiveRun(r()) || state.expandTools}
          fallback={<ResultLine prefix={RESULT_CONT} text={truncate(`◆ ${runSummary(r())} · ctrl+o xem · /desk`, Math.max(10, props.width - RESULT.length))} fg={r().status === "done" ? color.tang : color.tham} />}
        >
          <DeskCard run={r()} width={props.width} />
        </Show>
      )}
    </Show>
  )
}

/**
 * Các phần trang trí (❯ ● ⎿ · ✘ và thụt lề) không chọn được: bôi đen một câu trả lời bằng
 * chuột chỉ sao chép phần chữ.
 */
function Gutter(props: { glyph: string; fg: string }) {
  return (
    <text fg={props.fg} width={2} flexShrink={0} selectable={false}>
      {props.glyph}
    </text>
  )
}

/**
 * Một dòng kết quả dưới một tool call: tiền tố "  ⎿  " cố định, không chọn được, và văn bản.
 * `wrap`: văn bản có thể chiếm nhiều dòng, mỗi dòng treo dưới dòng đầu (không phải dưới ⎿).
 */
function ResultLine(props: { prefix: string; text: string; fg: string; wrap?: boolean }) {
  return (
    <box flexDirection="row" height={props.wrap ? undefined : 1} flexShrink={0}>
      <text fg={color.tx3} width={RESULT.length} flexShrink={0} selectable={false}>
        {props.prefix}
      </text>
      <text fg={props.fg} wrapMode={props.wrap ? "word" : "none"} flexGrow={props.wrap ? 1 : 0} flexShrink={props.wrap ? 1 : 0}>
        <Linked text={props.text} fg={props.fg} />
      </text>
    </box>
  )
}

/**
 * Văn bản có các đường dẫn file là link OSC 8 (#345) khi terminal hỗ trợ; nếu không thì là văn bản thuần.
 * Nằm bên trong một <text>.
 */
function Linked(props: { text: string; fg: string; bold?: boolean }) {
  const links = useLinks(useRenderer())
  const parts = createMemo(() => (links() ? linkSegments(props.text) : [{ text: props.text }]))
  return (
    <For each={parts()}>
      {(part) =>
        part.href ? (
          <a href={part.href} style={{ fg: props.fg, bold: props.bold, underline: true }}>
            {part.text}
          </a>
        ) : (
          <span style={{ fg: props.fg, bold: props.bold }}>{part.text}</span>
        )
      }
    </For>
  )
}

/** Một cột ký hiệu và văn bản xuống dòng treo dưới chính nó, không phải dưới ký hiệu. */
function Hanging(props: { glyph: string; glyphColor: string; text: string; fg: string; marginTop?: number; bg?: string }) {
  return (
    <box flexDirection="row" marginTop={props.marginTop ?? 1} flexShrink={0} backgroundColor={props.bg} paddingRight={props.bg ? 1 : 0}>
      <Gutter glyph={props.glyph} fg={props.glyphColor} />
      <text fg={props.fg} flexGrow={1} flexShrink={1} wrapMode="word">
        {props.text}
      </text>
    </box>
  )
}

function Row(props: { line: Line; prev?: Line; index: number; width: number }) {
  return (
    <Switch>
      <Match when={props.line.kind === "user" && props.line}>
        {(line) => {
          const l = line() as Extract<Line, { kind: "user" }>
          return (
            <box flexDirection="column" flexShrink={0}>
              <Hanging glyph="❯" glyphColor={color.tx3} text={l.text} fg={color.tx} bg={color.panel2} />
              {/* Các file mà tin nhắn đã @-đính kèm: được đọc trước lượt, giống "⎿ Read …" của Claude Code. */}
              <For each={l.files ?? []}>
                {(file, i) => (
                  <ResultLine prefix={i() === 0 ? RESULT : RESULT_CONT} text={truncate(file.note, Math.max(10, props.width - RESULT.length))} fg={file.ok ? color.tx3 : color.giam} />
                )}
              </For>
            </box>
          )
        }}
      </Match>
      <Match when={props.line.kind === "assistant" && ((props.line as { text: string }).text.trim() || !(props.line as { done: boolean }).done) && props.line}>
        {(line) => <AssistantRow line={line() as Extract<Line, { kind: "assistant" }>} />}
      </Match>
      <Match when={isSpawn(props.line) && props.line}>
        {(line) => <SubagentRow line={line() as ToolLine} index={props.index} width={props.width} />}
      </Match>
      <Match when={props.line.kind === "tool" && props.line}>
        {/* Các tool call liên tiếp nằm cạnh nhau; một nhóm mới có một dòng trống phía trên. */}
        {(line) => (
          <>
            <ToolRow line={line() as ToolLine} first={props.prev?.kind !== "tool" || isSpawn(props.prev)} width={props.width} />
            <Show when={(line() as ToolLine).name === DESK_RUN}>
              <DeskRunBlock line={line() as ToolLine} width={props.width} />
            </Show>
          </>
        )}
      </Match>
      <Match when={props.line.kind === "card" && props.line}>
        {(line) => <CardRow line={line() as Extract<Line, { kind: "card" }>} />}
      </Match>
      <Match when={props.line.kind === "chart" && props.line}>
        {(line) => <ChartBox data={(line() as Extract<Line, { kind: "chart" }>).data} width={props.width} />}
      </Match>
      <Match when={props.line.kind === "info"}>
        <Hanging glyph="·" glyphColor={color.tx3} text={(props.line as Extract<Line, { kind: "info" }>).text} fg={color.tx3} />
      </Match>
      <Match when={props.line.kind === "compact" && props.line}>
        {(line) => <CompactRow line={line() as Extract<Line, { kind: "compact" }>} />}
      </Match>
      <Match when={props.line.kind === "agent-notice" && props.line}>
        {(line) => {
          const l = line() as Extract<Line, { kind: "agent-notice" }>
          const fg = l.status === "xong" || l.status === "completed" || l.status === "done" ? color.tang : l.status === "lỗi" || l.status === "failed" ? color.giam : color.tx3
          return <Hanging glyph="◆" glyphColor={fg} text={l.text} fg={color.tx2} />
        }}
      </Match>
      <Match when={props.line.kind === "done" && props.line}>
        {(line) => {
          const l = line() as Extract<Line, { kind: "done" }>
          const bg = l.background ? ` · ${l.background} subagent nền vẫn chạy` : ""
          const head = l.unanswered ? "Dừng khi chưa có câu trả lời" : "Xong"
          return <Hanging glyph="✻" glyphColor={l.unanswered ? color.tham : color.tx3} text={`${head} sau ${fmtElapsed(l.ms)}${bg}`} fg={color.tx3} />
        }}
      </Match>
      <Match when={props.line.kind === "warning"}>
        <Hanging glyph="▲" glyphColor={color.tham} text={(props.line as Extract<Line, { kind: "warning" }>).text} fg={color.tx2} />
      </Match>
      <Match when={props.line.kind === "error"}>
        <Hanging glyph="✘" glyphColor={color.giam} text={(props.line as Extract<Line, { kind: "error" }>).text} fg={color.giam} />
      </Match>
    </Switch>
  )
}

/**
 * Một câu trả lời, render dưới dạng markdown (in đậm, danh sách, bảng, code) thay vì ** và * thô. Khi nó
 * đang stream, chỉ những gì `streamView` chốt mới đến renderer, và memo chỉ trao cho nó một
 * chuỗi mới khi điều đó thay đổi, nên một token bên trong một heading chưa xong không tốn gì.
 */
function AssistantRow(props: { line: Extract<Line, { kind: "assistant" }> }) {
  const renderer = useRenderer()
  const scene = renderer.nativeScene
  const links = useLinks(renderer)
  const view = createMemo(() => streamView(props.line.text, props.line.done), undefined, {
    equals: (a, b) => a.markdown === b.markdown && a.heldTableRows === b.heldTableRows,
  })
  return (
    <box flexDirection="row" marginTop={1} flexShrink={0}>
      <Gutter glyph="●" fg={color.tx} />
      <box flexDirection="column" flexGrow={1} flexShrink={1}>
        <Show when={view().markdown}>
          {/* Props được áp dụng theo thứ tự: content sau cùng, nếu không các mục danh sách lồng nhau được dựng
              trước khi style đến được chúng (khi đó phần tô sáng của chúng hỏng thành thô). */}
          <markdown
            flexGrow={1}
            flexShrink={1}
            syntaxStyle={markdownStyle(scene)}
            conceal
            fg={color.tx}
            bg={color.bg}
            tableOptions={{ style: "grid" }}
            streaming={!props.line.done}
            content={links() && props.line.done ? linkMarkdown(view().markdown) : view().markdown}
          />
        </Show>
        {/* Bên ngoài <markdown>: ở trong đó văn bản sẽ bị parse. */}
        <Show when={view().heldTableRows > 0}>
          <text fg={color.tx3} marginTop={view().markdown ? 1 : 0}>
            {`đang dựng bảng… (${view().heldTableRows} hàng)`}
          </text>
        </Show>
        <Show when={!view().markdown && !view().heldTableRows}>
          <text fg={color.tx3}>{STREAM_CURSOR.trim()}</text>
        </Show>
      </box>
    </box>
  )
}

const kTokens = (n: number) => (n >= 1000 ? `${Math.round(n / 1000)}k` : String(n))

/** "● Đã nén hội thoại (42k → 6k token)"; ctrl+o hiển thị bản tóm tắt đã thay thế phần đầu. */
function CompactRow(props: { line: Extract<Line, { kind: "compact" }> }) {
  const scene = useRenderer().nativeScene
  const sizes = () =>
    props.line.before !== undefined && props.line.after !== undefined ? ` (~${kTokens(props.line.before)} → ~${kTokens(props.line.after)} token)` : ""
  const title = () =>
    props.line.summary !== undefined
      ? `Đã nén hội thoại${sizes()}${state.expandTools ? "" : " · ctrl+o xem tóm tắt"}`
      : `Đã dọn ${props.line.pruned ?? 0} kết quả tool cũ${sizes()}`
  return (
    <box flexDirection="column" marginTop={1} flexShrink={0}>
      <box flexDirection="row" height={1}>
        <Gutter glyph="●" fg={color.san} />
        <text fg={color.tx2} wrapMode="none">
          {title()}
        </text>
      </box>
      <Show when={state.expandTools && props.line.summary}>
        <box flexDirection="row" flexShrink={0}>
          <text fg={color.tx3} width={RESULT.length} flexShrink={0} selectable={false}>
            {RESULT}
          </text>
          <markdown flexGrow={1} flexShrink={1} content={props.line.summary!} syntaxStyle={markdownStyle(scene)} conceal fg={color.tx3} bg={color.bg} />
        </box>
      </Show>
    </box>
  )
}

/** Scrollbox của cuộc chat; nó ping sau mỗi frame để view có thể kiểm tra mình đang ở đâu. */
class TranscriptBox extends ScrollBoxRenderable {
  onFrame?: () => void

  protected override onUpdate(deltaTime: number): void {
    super.onUpdate(deltaTime)
    this.onFrame?.()
  }

  /** Đã cuộn lên khỏi đáy (nhiều hơn số dòng mà sticky scrolling chấp nhận). */
  get away() {
    return this.scrollTop < Math.max(0, this.scrollHeight - this.viewport.height) - 1
  }
}

declare module "@opentui/solid" {
  interface OpenTUIComponents {
    ot_transcript: typeof TranscriptBox
  }
}

extend({ ot_transcript: TranscriptBox })

/** Cột dễ đọc căn giữa trên băng; băng (vẫn) hiện ở các lề hai bên. */
export function Transcript() {
  const dims = useTerminalDimensions()
  const width = () => Math.min(dims().width - 4, 110)
  // Đã cuộn lên: một chip ở đáy cho biết cách quay lại, và liệu có thêm nội dung đến trong lúc đó.
  const [away, setAway] = createSignal(false)
  const [fresh, setFresh] = createSignal(false)
  let seenHeight = 0
  let pending: ReturnType<typeof setTimeout> | undefined
  // Được ping trong một frame, trước layout của nó: xem lại một lần khi frame xong, để chiều cao
  // tăng lên ngay trong frame này cũng được tính (một renderer rảnh có thể không vẽ frame tiếp theo để báo nó).
  const check = (box: TranscriptBox) => {
    pending ??= setTimeout(() => {
      pending = undefined
      if (box.isDestroyed) return
      const isAway = box.away
      if (isAway !== away()) {
        seenHeight = box.scrollHeight
        setFresh(false)
        setAway(isAway)
      } else if (isAway && !fresh() && box.scrollHeight > seenHeight) setFresh(true)
    }, 0)
  }
  onCleanup(() => {
    clearTimeout(pending)
    attachTranscript(undefined)
  })
  return (
    <box flexGrow={1} flexShrink={1} minHeight={0} flexDirection="row" justifyContent="center">
      <ot_transcript
        ref={(box: TranscriptBox) => {
          box.onFrame = () => check(box)
          attachTranscript(box)
        }}
        width={width()}
        stickyScroll
        stickyStart="bottom"
        scrollAcceleration={scrollAcceleration(state.scroll)}
        backgroundColor={color.bg}
        paddingLeft={2}
        paddingRight={2}
        paddingBottom={1}
      >
        <For each={state.lines}>{(line, i) => <Row line={line} prev={state.lines[i() - 1]} index={i()} width={width() - 4} />}</For>
      </ot_transcript>
      <Show when={away()}>
        <box position="absolute" bottom={0} right={4} zIndex={2}>
          <text fg={color.bg} bg={fresh() ? color.san : color.tx3} wrapMode="none" selectable={false} onMouseDown={() => scrollTranscript("bottom")}>
            {fresh() ? " ↓ có nội dung mới · ctrl+end " : " ↓ ctrl+end xuống cuối "}
          </text>
        </box>
      </Show>
    </box>
  )
}
