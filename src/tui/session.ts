import { setConversation } from "../core/conversation"
import type { ModelMessage } from "ai"
import { label, visibleUserText } from "../core/agent"
import { promptVersion } from "../core/prompt/assemble"
import { samePathKey } from "../core/fs/path-safety"
import type { Runtime } from "../core/runtime"
import { listSessions, loadSession, Session, type SaveReceipt, type TurnInfo } from "../core/session/store"
import { formatTranscript } from "../core/session/export"
import { transcriptFromMessages } from "../core/session/transcript"
import { gapsLine } from "../core/loop/failures"
import { useResultSession } from "../core/tools/refs"
import { reconcile } from "solid-js/store"
import { NO_COMPACTION, providerName, pushLine, setState, state, type Line } from "./state"
import type { RedactionCheck } from "../core/memory/redaction/check"
import { redactHistory, temporaryNotice, type Redaction, type RedactItem } from "../core/memory/redaction/redact"

/**
 * Mọi đối tượng Session mà tiến trình này đã mở, theo id: mỗi session một đối tượng, nên mỗi file chỉ có một nơi ghi.
 * Rời một session vẫn giữ đối tượng của nó (nó có thể vẫn đang ghi, một tiêu đề đến muộn vẫn có thể tới);
 * mở lại session đó sẽ dùng lại đối tượng ấy, và khi thoát sẽ chờ tất cả chúng.
 */
const opened = new Map<string, Session>()
const track = (session: Session) => {
  opened.set(session.id, session)
  return session
}

/** Cuộc hội thoại đang được ghi. Bị thay thế bởi /new, /clear và resume. */
let current = track(Session.create())

export const currentSession = () => current

/** Một dòng thuần của transcript: thứ mà biên nhận lưu (save receipt) chuyển thành. */
type Notice = Extract<Line, { kind: "info" | "error" }>

/** Các session đã chạy tạo tiêu đề (lượt đầu lưu thất bại sẽ được retry, không đặt lại tiêu đề). */
const retitled = new WeakSet<Session>()
/** Các session đã được báo là ngừng lưu: chỉ báo một lần. */
const stopReported = new WeakSet<Session>()
/**
 * Theo từng session, các lượt mà người dùng được báo là chưa lưu (một lần ghi thất bại, hoặc một lần ghi vẫn
 * đang chạy khi rời session). Mỗi lượt được báo "đã lưu bù" đúng một lần, bởi báo cáo nào
 * đến trước sau khi nó được ghi xong: một lần drain có thể ghi các lượt do lời gọi khác xếp hàng, và một số
 * lần drain (của tiêu đề, của /export) không có báo cáo riêng.
 */
const toldUnsaved = new WeakMap<Session, Set<number>>()

/** Thời gian chuyển session và thoát chờ các lần ghi của một session. */
const SETTLE_MS = 2000

const sessionName = (session: Session) => session.title || session.id
const turnRange = (turns: number[]) => (turns.length === 1 ? `lượt ${turns[0]}` : `lượt ${turns[0]}–${turns[turns.length - 1]}`)
// Chỉ thông điệp của lỗi: không bao giờ là nội dung cuộc hội thoại.
const reason = (receipt: SaveReceipt) => receipt.error?.message ?? "lỗi không rõ"

function tellUnsaved(session: Session, turns: number[]) {
  const told = toldUnsaved.get(session) ?? new Set<number>()
  for (const turn of turns) told.add(turn)
  toldUnsaved.set(session, told)
}

/** Các lượt đã báo chưa lưu nay đã nằm trên đĩa (các lượt được ghi theo thứ tự), bị quên đi khi đã trả về. */
function caughtUp(session: Session, receipt: SaveReceipt) {
  const told = toldUnsaved.get(session)
  if (!told) return []
  const landed = [...told].filter((t) => t <= session.turns || receipt.saved.includes(t)).sort((a, b) => a - b)
  for (const turn of landed) told.delete(turn)
  return landed
}

/**
 * Điều cần báo người dùng về một lần ghi. Một session khác với session hiện tại (bị rời bởi /new
 * hoặc resume) sẽ được nêu tên; `named` buộc điều đó cho một session đang bị rời.
 */
export function receiptLines(session: Session, receipt: SaveReceipt, opts: { named?: boolean } = {}): Notice[] {
  const isCurrent = session === current && !opts.named
  const named = (text: string) =>
    isCurrent ? text : `Phiên "${sessionName(session)}": ${text[0]!.toLowerCase()}${text.slice(1)}`
  // Một session bị bỏ lại không có lượt kế tiếp: nó được retry khi thoát, hoặc khi được mở lại.
  const later = isCurrent ? "Sẽ thử lại ở lượt sau." : "Sẽ thử lại khi thoát hoặc khi mở lại phiên này."
  const out: Notice[] = []
  const landed = caughtUp(session, receipt)
  if (landed.length > 0) out.push({ kind: "info", text: named(`Đã lưu bù ${turnRange(landed)}.`) })
  if (receipt.stopped) {
    if (!stopReported.has(session)) {
      stopReported.add(session)
      // Nêu tên chính session đó, dù hiện tại hay không; chỉ nêu số lượt khi một lượt là thứ đã dừng.
      const from = receipt.pending.length > 0 ? ` từ lượt ${receipt.pending[0]}` : ""
      out.push({
        kind: "error",
        text:
          `Ngừng lưu phiên "${sessionName(session)}"${from}: không khôi phục được file sau lần ghi lỗi (${reason(receipt)}). ` +
          "Các lượt sau của phiên này không được lưu.",
      })
    }
    return out
  }
  if (receipt.pending.length > 0) {
    tellUnsaved(session, receipt.pending)
    out.push({ kind: "error", text: named(`Chưa lưu được ${turnRange(receipt.pending)}: ${reason(receipt)}. ${later}`) })
  } else if (receipt.pendingCompactions > 0) {
    out.push({ kind: "error", text: named(`Chưa lưu được bản nén hội thoại: ${reason(receipt)}. ${later}`) })
  } else if (receipt.pendingRedactions > 0) {
    // Tách khỏi lời của chính thao tác xoá: lịch sử đang mở đã được che và mọi lần đọc đều che theo store.
    out.push({ kind: "error", text: named(`Chưa lưu được dòng che mục memory đã xoá: ${reason(receipt)}. ${later}`) })
  }
  if (receipt.indexPending) {
    const retry = isCurrent ? "Sẽ thử lại." : later
    out.push({ kind: "error", text: named(`Đã lưu lượt nhưng chưa cập nhật được danh sách phiên: ${reason(receipt)}. ${retry}`) })
  }
  return out
}

/** Báo khi rời một session (chuyển, thoát, export) mà còn thứ chưa lưu; undefined khi mọi thứ đã lưu. */
export function leavingLine(session: Session, receipt: SaveReceipt): Notice | undefined {
  const waiting = [
    ...(receipt.pending.length > 0 ? [`${receipt.pending.length} lượt`] : []),
    ...(receipt.pendingCompactions > 0 ? [`${receipt.pendingCompactions} bản nén hội thoại`] : []),
    ...(receipt.pendingRedactions > 0 ? [`${receipt.pendingRedactions} dòng che mục memory đã xoá`] : []),
  ]
  const parts = [
    ...(waiting.length > 0 ? [`còn ${waiting.join(" và ")} chưa lưu được`] : []),
    ...(receipt.indexPending ? ["chưa vào được danh sách phiên (/sessions)"] : []),
  ]
  if (parts.length === 0 && receipt.stopped) parts.push("đã ngừng lưu sau lần ghi lỗi")
  if (parts.length === 0) return undefined
  return { kind: "error", text: `Phiên "${sessionName(session)}" ${parts.join("; ")}: ${reason(receipt)}.` }
}

/** In ra khi thoát nếu các lần ghi của session chưa xong trong thời gian chờ. */
export const exitTimeoutText = (session: Session) =>
  `Phiên "${sessionName(session)}": chưa ghi xong trong ${SETTLE_MS / 1000} giây khi thoát; lượt cuối có thể chưa được lưu.`

/** Thứ được in khi thoát lúc hết thời gian chờ: chỉ cho session vẫn còn lần ghi đang chờ. */
export function exitTimeoutLine(session = current): string | undefined {
  return session.hasPending ? exitTimeoutText(session) : undefined
}

const report = (session: Session, receipt: SaveReceipt) => {
  for (const line of receiptLines(session, receipt)) pushLine(line)
}

/**
 * Chờ các lần ghi của một session tối đa `ms`: một ổ đĩa bị treo (ổ mạng, thư mục
 * đồng bộ) không được làm đứng /new hay thoát. Khi timeout, session tiếp tục ghi vào file
 * riêng của nó ở nền; các lượt chưa nằm trên đĩa được tính là đã báo chưa lưu, nên báo cáo nào
 * đến sau khi chúng được ghi sẽ nói điều đó, và `onLate` nhận biên nhận của lần ghi nền.
 */
export async function settleSession(
  session: Session,
  ms = SETTLE_MS,
  onLate: (receipt: SaveReceipt) => void = (r) => report(session, r),
): Promise<SaveReceipt | "timeout"> {
  const flushing = session.flush()
  let timer: ReturnType<typeof setTimeout> | undefined
  const timeout = new Promise<"timeout">((r) => (timer = setTimeout(() => r("timeout"), ms)))
  try {
    const result = await Promise.race([flushing, timeout])
    if (result === "timeout") {
      tellUnsaved(
        session,
        Array.from({ length: session.lastTurn - session.turns }, (_, i) => session.turns + i + 1),
      )
      void flushing.then(onLate)
    }
    return result
  } finally {
    clearTimeout(timer)
  }
}

/**
 * Cho lúc thoát: settleSession trên session hiện tại và trên mọi session đã mở trong lần chạy này (một
 * session bị rời khi còn lần ghi đang chạy sẽ tiếp tục ghi ở nền); các dòng cần in cho
 * những session vẫn chưa lưu.
 */
export async function settleForExit(ms = SETTLE_MS, session = current): Promise<string | undefined> {
  const sessions = [...new Set([session, ...opened.values()])]
  const lines = await Promise.all(
    sessions.map(async (s) => {
      const result = await settleSession(s, ms, () => {})
      return result === "timeout" ? exitTimeoutText(s) : leavingLine(s, result)?.text
    }),
  )
  return lines.filter((line) => line !== undefined).join("\n") || undefined
}

/** Lưu một lượt đã xong (fire-and-forget: lỗi đĩa không được làm hỏng cuộc chat; biên nhận được báo cáo). */
export function recordTurn(
  messages: ModelMessage[],
  contextTokens?: number,
  gate?: Pick<TurnInfo, "recoveries" | "unanswered" | "retiredTodos" | "dataGaps" | "ungrounded">,
) {
  if (messages.length === 0) return
  const session = current
  const firstTurn = session.turns === 0 && !retitled.has(session)
  void session
    .appendTurn(messages, {
      cwd: process.cwd(),
      provider: state.provider,
      model: state.model,
      promptVersion: promptVersion(),
      skills: state.skills.map((s) => ({ name: s.name, version: s.version })),
      contextTokens,
      ...gate,
    })
    .then((receipt) => report(session, receipt))
  // Sau lượt đầu, thay tiêu đề fallback 60 ký tự bằng một tiêu đề
  // được tạo (fire-and-forget; nếu thất bại thì giữ fallback).
  if (firstTurn) {
    retitled.add(session)
    void retitleOnce(session, messages)
  }
}

/** Tạo tiêu đề một lần cho session mới; không bao giờ throw. */
async function retitleOnce(session: Session, messages: ModelMessage[]) {
  try {
    const { generateTitle } = await import("../core/session/title")
    // Những gì người dùng đã gõ (tin nhắn có ảnh là một mảng; các reminder bị bỏ ra).
    const first = messages.map(visibleUserText).find((t) => t.trim())
    const title = await generateTitle(first ?? "")
    // Session mà nó được yêu cầu cho, kể cả khi /new hoặc /resume đã chuyển trong lúc đó.
    // Lần ghi của nó cũng retry bất cứ thứ gì đang chờ, nên biên nhận của nó được báo như mọi lần khác.
    if (title) report(session, await session.setTitle(title))
  } catch {
    // giữ tiêu đề fallback
  }
}

/** Xếp hàng một dòng redact (các mục store xác nhận đã xoá) sau bất cứ thứ gì session đang chờ. */
export function recordRedaction(items: RedactItem[]) {
  if (items.length === 0) return
  const session = current
  void session.appendRedaction(items).then((receipt) => report(session, receipt))
}

/** Các thông báo khối bị giữ đã nói, theo session và state: mỗi thông báo nói một lần. */
const heldTold = new WeakMap<Session, Set<string>>()

/** Thông báo cho các khối bị giữ trong nội dung gửi đi, một lần cho mỗi state của session hiện tại. */
export function heldLine(temporary: Redaction["temporary"]): Line | undefined {
  if (!temporary) return undefined
  const told = heldTold.get(current) ?? new Set<string>()
  heldTold.set(current, told)
  const key = `${temporary.state}:${temporary.reason ?? ""}`
  if (told.has(key)) return undefined
  told.add(key)
  return { kind: "info", text: temporaryNotice(temporary) }
}

/**
 * Ngay sau một thao tác xoá trong /memory: che lịch sử đang mở ngay và ghi lại. Không làm khi một lượt hoặc một
 * lần compaction đang chạy: nó giữ lịch sử lúc bắt đầu, và lượt kế tiếp sẽ che (một lần).
 */
export async function redactOpen(check: RedactionCheck | undefined): Promise<void> {
  if (!check || state.streaming || state.compacting) return
  const before = state.history
  const masked = await redactHistory(before, check)
  // Có thứ đã bắt đầu hoặc thay đổi lịch sử trong lúc đó: lượt kế tiếp sẽ che thay.
  if (state.streaming || state.compacting || state.history !== before || masked.record.length === 0) return
  setState("history", masked.kept)
  recordRedaction(masked.record)
}

/** Lưu một lần compaction, để --resume bắt đầu từ lịch sử đã compact. */
export function recordCompact(entry: { trigger: "auto" | "manual"; before: number; after: number; messages: ModelMessage[] }) {
  const session = current
  void session.appendCompact(entry).then((receipt) => report(session, receipt))
}

/** Trước khi chuyển đi: chờ (có giới hạn) các lần ghi của session cũ; các dòng hiển thị sau khi chuyển. */
async function leave(session: Session, ms = SETTLE_MS): Promise<Notice[]> {
  const result = await settleSession(session, ms)
  if (result === "timeout") {
    return [{ kind: "info", text: `Phiên "${sessionName(session)}" chưa ghi xong; sẽ ghi tiếp ở nền và báo khi xong.` }]
  }
  // Các lỗi được leavingLine tổng hợp; từ biên nhận có các lần lưu bù, và
  // thông báo dừng khi session đã dừng trong lúc chờ này (nó được nói một lần, nên ở đây hoặc không bao giờ).
  const lines = receiptLines(session, result, { named: true }).filter((line) => line.kind === "info" || result.stopped)
  const unsaved = leavingLine(session, result)
  return unsaved ? [...lines, unsaved] : lines
}

/**
 * Throw khi `session` không được mở lại lúc này: file đọc lại sẽ thiếu những phần mà
 * queue của nó ghi sau, hoặc nó đã ngừng lưu (YC-018) và không được có nơi ghi thứ hai.
 */
async function refuseUnsaved(session: Session, ms: number) {
  const settled = await settleSession(session, ms)
  if (settled !== "timeout" && settled.stopped) {
    throw new Error(
      `Phiên "${sessionName(session)}" đã ngừng lưu trong lần chạy này nên không mở lại được; ` +
        "phần đã lưu sẽ mở lại được sau khi khởi động lại OpenTrading.",
    )
  }
  const unsaved =
    settled === "timeout" ? `Phiên "${sessionName(session)}" chưa ghi xong.` : leavingLine(session, settled)?.text
  if (unsaved) throw new Error(`${unsaved} Mở lại bây giờ sẽ thiếu phần đó; thử lại sau.`)
}

/**
 * Rời `old` và đọc lại session `id`. Đích được kiểm tra trước, nên một id sai hoặc một
 * session không được mở lại không làm `old` mất gì. Sau đó `old` được rời (các lần ghi đang chờ
 * của nó được ghi xong) trước khi đọc file. Một session đã mở trước đó trong lần chạy này dùng lại đối tượng của nó: một
 * nơi ghi cho mỗi file, số lượt của nó tiếp tục. Một lỗi xảy ra sau khi `old` đã được rời mang theo `left`, các
 * dòng do việc rời nó tạo ra, để nơi gọi hiển thị.
 */
export async function openForResume(old: Session, id: string, ms = SETTLE_MS, check?: RedactionCheck) {
  track(old)
  const matches = (s: { id: string }) => s.id === id || s.id.startsWith(id)
  const listed = (await listSessions()).filter(matches)
  // Một session đã mở trong lần chạy này có thể không có trong danh sách (dòng index của nó chưa được ghi).
  const ids = [...new Set([...listed.map((s) => s.id), ...[...opened.values()].filter(matches).map((s) => s.id)])]
  // Một tiền tố khớp nhiều session sẽ không chọn session nào, như session_get: đoán có thể hiển thị lịch sử
  // của một session và ghi nối vào file của session khác.
  if (ids.length > 1 && !ids.includes(id)) {
    throw new Error(`Tiền tố "${id}" khớp ${ids.length} phiên: ${ids.slice(0, 5).join(", ")}. Dùng id dài hơn.`)
  }
  const target = ids.includes(id) ? id : ids[0]
  const summary = listed.find((s) => s.id === target)
  // Nơi ghi đang mở của chính session đó; các session đang mở chỉ được xét cho nó, không bao giờ cho kết quả khớp khác.
  const live = target === undefined ? undefined : opened.get(target)
  if (!summary && !live) throw new Error(`Không tìm thấy phiên "${id}". Gõ /sessions để xem danh sách.`)
  if (live && live !== old) await refuseUnsaved(live, ms)
  const left = await leave(old, ms)
  try {
    if (live === old) await refuseUnsaved(old, ms)
    const loaded = await loadSession(summary?.id ?? live!.id, { check })
    return { session: live ?? track(Session.continue(loaded.summary, loaded.lastTurn)), loaded, left }
  } catch (error) {
    throw Object.assign(error instanceof Error ? error : new Error(String(error)), { left })
  }
}

/**
 * Cuộc hội thoại hiện tại dưới dạng Markdown (/save, /export), đọc lại từ file session của nó để
 * các lượt trước một lần compaction cũng có mặt. Undefined trước khi lượt đầu được ghi.
 * `unsaved`: những gì transcript còn thiếu, được nói kèm kết quả.
 */
export async function transcriptOfCurrent(runtime: Runtime, session = current) {
  const settled = await settleSession(session)
  const unsaved =
    settled === "timeout"
      ? `Phiên "${sessionName(session)}" chưa ghi xong trong ${SETTLE_MS / 1000} giây; bản lưu có thể thiếu lượt cuối.`
      : leavingLine(session, settled)?.text
  if (!session.file) {
    if (unsaved) throw new Error(unsaved)
    return undefined
  }
  // Được che, không bao giờ ghi ra: /export không hiển thị những gì người dùng đã xoá, cũng như model không thấy chúng.
  const loaded = await loadSession(session.id, { check: runtime.redaction }).catch((error) => {
    // Chưa có trong index (dòng của nó không ghi được): nói lý do, không nói "not found".
    throw unsaved ? new Error(unsaved) : error
  })
  // Các khối bị giữ trong transcript được nói ra, một lần cho mỗi state của session, như khi resume.
  const held = session === current ? heldLine(loaded.redaction.temporary) : undefined
  if (held) pushLine(held)
  return {
    id: session.id,
    // Số đếm riêng của session: dòng index chậm một lần ghi khi lần ghi cuối của nó thất bại.
    turns: session.turns,
    text: formatTranscript(loaded, { label: (name, input) => label(runtime.registry, name, input) }),
    unsaved,
  }
}

/**
 * Transcript của subagent nằm cạnh session đang được ghi; các tham chiếu dữ liệu (`rN`) được phân giải trong đó.
 * `history`: một cuộc hội thoại được resume, mà kết quả mới không được dùng lại các tham chiếu của nó.
 */
export function attachSubagents(runtime: Runtime, history?: string) {
  // Các gateway cache theo cuộc hội thoại (OpenCode) nhận session id trên mọi request.
  setConversation(current.id)
  runtime.subagents.attachSession({ id: current.id, dir: current.dir })
  runtime.workspace.scratch?.attach(current.id)
  runtime.desk.attachSession({ id: current.id, dir: current.dir })
  useResultSession(current.id, history, current.dir)
}

/** Bắt đầu một session mới (khởi động, /new, /clear). */
export async function startSession(runtime: Runtime, source: "startup" | "clear") {
  if (source === "clear") await runtime.hooks.emit({ type: "session-end", sessionId: current.id })
  const left = source === "clear" ? await leave(current) : []
  current = track(Session.create())
  attachSubagents(runtime)
  setState("agents", reconcile({}))
  setState("deskRuns", reconcile({}))
  setState({ notices: [], noticeHold: false })
  // Một cuộc hội thoại mới chưa thấy đồng hồ thị trường.
  setState({ lines: left, history: [], clock: undefined, ...NO_COMPACTION })
  runtime.auto.reset()
  runtime.history.newConversation()
  await runtime.hooks.emit({ type: "session-start", sessionId: current.id, source })
}

/** Mở lại một session đã lưu: dựng lại lịch sử và transcript, rồi tiếp tục ghi nối vào file của nó. */
export async function resumeSession(runtime: Runtime, id: string) {
  const target = await openForResume(current, id, SETTLE_MS, runtime.redaction).catch((error) => {
    // Bị từ chối sau khi session hiện tại đã được rời: những gì việc rời nó đã nói vẫn được hiển thị.
    for (const line of (error as { left?: Notice[] }).left ?? []) pushLine(line)
    throw error
  })
  const { session, loaded, left } = target
  await runtime.hooks.emit({ type: "session-end", sessionId: current.id })
  current = session
  attachSubagents(runtime, JSON.stringify(loaded.display))
  setState("agents", reconcile({}))
  setState("deskRuns", reconcile({}))
  setState({ notices: [], noticeHold: false })

  const toLines = (item: ReturnType<typeof transcriptFromMessages>[number]): Line[] => {
    if (item.kind === "compact") return [{ kind: "compact", summary: item.text }]
    if (item.kind === "note") return [{ kind: "info", text: item.text }]
    if (item.kind === "agent-notice") {
      return [{ kind: "agent-notice", agentId: item.agentId, status: item.status, text: `Subagent nền ${item.type} (${item.description}) · ${item.status} · ${item.stats}` }]
    }
    if (item.kind === "tool") {
      const row: Line = {
        kind: "tool",
        callId: item.callId,
        name: item.name,
        label: label(runtime.registry, item.name, item.input),
        status: item.ok ? "ok" : "error",
        output: item.output,
      }
      // Biểu đồ người dùng đã thấy cho lời gọi này (lưu cùng lượt), ngay sau dòng của nó.
      const chart = loaded.charts.get(item.callId)
      return chart ? [row, { kind: "chart", data: chart }] : [row]
    }
    return [item.kind === "user" ? { kind: "user", text: item.text, files: item.files } : { kind: "assistant", text: item.text, done: true }]
  }
  // Các thẻ gợi ý (spec 007) quay lại dưới câu trả lời mà chúng theo sau, ở state cuối cùng của chúng, và
  // dòng "! N nguồn lỗi" của một lượt (#342) cũng vậy, phía trên thẻ của lượt đó như lúc nó chạy. Transcript được
  // dựng theo từng lượt xung quanh chúng: chúng nằm giữa hai lượt, không bao giờ bên trong một lượt.
  const between: { at: number; order: number; line: Line }[] = [
    ...loaded.gaps.map((g) => ({ at: g.at, order: 0, line: { kind: "info", text: gapsLine(g.gaps) } as Line })),
    ...loaded.cards.map((c) => ({ at: c.at, order: 1, line: { kind: "card", card: c.card, state: c.state, ...(c.saved ? { saved: c.saved } : {}) } as Line })),
  ]
  const lines: Line[] = []
  let fromMessage = 0
  for (const b of between.sort((x, y) => x.at - y.at || x.order - y.order)) {
    lines.push(...transcriptFromMessages(loaded.display.slice(fromMessage, b.at)).flatMap(toLines))
    lines.push(b.line)
    fromMessage = b.at
  }
  lines.push(...transcriptFromMessages(loaded.display.slice(fromMessage)).flatMap(toLines))
  const notes: Line[] = [...left, { kind: "info", text: `Mở lại phiên "${loaded.summary.title}" · ${session.turns} lượt` }]
  const from = loaded.meta?.cwd
  if (from && samePathKey(from) !== samePathKey(process.cwd())) {
    notes.push({ kind: "info", text: `Phiên này tạo ở ${from}; workspace bây giờ là thư mục đang mở (${runtime.workspace.primary}).` })
  }
  // Các mục store xác nhận đã xoá mà chưa dòng nào của file che: được che ngay, ghi lại một lần.
  if (loaded.redaction.confirmed.length > 0) {
    recordRedaction(loaded.redaction.confirmed)
    notes.push({ kind: "info", text: `Đã che ${loaded.redaction.confirmed.length} mục memory đã xoá trong phiên này.` })
  }
  const held = heldLine(loaded.redaction.temporary)
  if (held) notes.push(held)
  if (loaded.patched > 0) notes.push({ kind: "info", text: `${loaded.patched} lần gọi tool bị ngắt ở phiên trước đã được đánh dấu là lỗi.` })
  const saved = loaded.summary.provider && loaded.summary.model ? `${loaded.summary.provider}/${loaded.summary.model}` : undefined
  if (saved && saved !== `${state.provider}/${state.model}`) {
    notes.push({
      kind: "info",
      text: `Phiên này được tạo với ${providerName(loaded.summary.provider)} · ${loaded.summary.model}; đang dùng ${providerName(state.provider)} · ${state.model ?? "chưa chọn"}.`,
    })
  }

  // Bộ phân loại auto mode đọc toàn bộ cuộc hội thoại, kể cả phần trước mọi lần /compact.
  runtime.auto.reset(loaded.display, (name) => runtime.registry.get(name), visibleUserText, loaded.harness)
  runtime.history.newConversation()
  // Snapshot đồng hồ chưa biết sau khi resume, nên lượt kế tiếp gửi lại nó.
  setState({ lines: [...notes, ...lines], history: loaded.messages, clock: undefined, ...NO_COMPACTION, contextTokens: loaded.contextTokens })
  await runtime.hooks.emit({ type: "session-start", sessionId: current.id, source: "resume" })
}

/**
 * `--continue` → session mới nhất đã mở trong thư mục này (Claude Code giữ session theo từng dự án);
 * `--resume <id>` → session đó, từ bất kỳ thư mục nào (chỉ cần tiền tố id).
 */
export async function resumeFromArgs(runtime: Runtime, target: string) {
  const id = target === "latest" ? (await listSessions({ cwd: process.cwd() }))[0]?.id : target
  if (!id) return pushLine({ kind: "info", text: "Chưa có phiên nào ở thư mục này để mở lại. /sessions → tab để xem phiên ở thư mục khác." })
  try {
    await resumeSession(runtime, id)
  } catch (error) {
    pushLine({ kind: "error", text: error instanceof Error ? error.message : String(error) })
  }
}
