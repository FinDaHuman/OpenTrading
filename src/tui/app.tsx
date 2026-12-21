import type { KeyEvent, TextareaRenderable } from "@opentui/core"
import { useKeyboard, useRenderer, useTerminalDimensions } from "@opentui/solid"
import { createEffect, createMemo, createSignal, For, Match, on, onCleanup, onMount, Show, Switch } from "solid-js"
import { produce, reconcile } from "solid-js/store"
import { REMINDER_TAG, runAgent, summarizeConversation } from "../core/agent"
import { redactHistory } from "../core/memory/redaction/redact"
import {
  COMPACT_LEAN_TOKENS,
  IMAGE_TOKENS,
  MAX_AUTO_FAILURES,
  compactHistory,
  compactPrompt,
  formatCompactSummary,
  isContextOverflow,
  clampPercent,
  pruneAttachmentsForRequest,
  shouldAutoCompact,
  tokensOf,
} from "../core/compact"
import { estimateTokens } from "../core/prompt/budget"
import { acceptsImageInput } from "../core/agent"
import { attachMentions, mentionText } from "../core/mentions"
import { INDEX_MISS_MS, matchPaths, WorkspaceIndex } from "../core/fs/file-index"
import { connectedProviders } from "../core/auth"
import { describeError } from "../core/chat"
import { TurnHeldError, type BoundSource, type Waiver } from "../core/memory/binding/bind"
import { waiveLabel } from "../core/memory/binding/render"
import type { AgentEvent } from "../core/events"
import { cardsAutoSave, cardsSwitchOn, loadConfig, saveConfig } from "../core/config"
import { idleCompactSettings, IdleTimer } from "../core/idle-compact"
import { currentCatalog, loadCatalog, onCatalogChange } from "../core/catalog"
import { closeMemory, type Runtime } from "../core/runtime"
import { ensureProfile } from "../core/profile"
import { loadSkills, skillRoots } from "../core/skills/loader"
import { FolderTrust, projectExtras } from "../core/folder-trust"
import { Background } from "./background"
import { ApprovalPrompt } from "./approval"
import { AskPrompt } from "./ask"
import { McpPanel, STATUS } from "./mcp/panel"
import { rank, truncate } from "./ui/text"
import { aliasMatched, canonicalCommandLine, closestCommand, commandFor, COMMANDS, parseCommand, parsePromptArgs, promptUsage, withPlaybooks, type CommandInfo } from "./commands"
import { ConfigDialog } from "./dialogs/config"
import { announceUpdate } from "./update-notice"
import { ConnectDialog } from "./dialogs/connect"
import { ContextDialog } from "./dialogs/context"
import { HelpDialog } from "./dialogs/help"
import { MemoryDialog } from "./dialogs/memory"
import { migrateLegacyMemory } from "../core/memory/legacy"
import { cardStreamFilter } from "../core/memory/cards/stream"
import type { Card, CardDraft } from "../core/memory/cards/types"
import { autoSaveCard, cardOutcomes, pendingCards, takeCard } from "./cards"
import { NotebookFormDialog } from "./dialogs/notebook-form/forms"
import { offWithConstraints, openNotebookForm } from "./dialogs/notebook-form/open"
import { notebookCommandOf } from "../core/memory/notebook/commands"
import { PermissionsDialog } from "./dialogs/permissions"
import { SessionsDialog } from "./dialogs/sessions"
import { ModelDialog } from "./dialogs/model"
import { SkillsDialog, toggleSkill } from "./dialogs/skills"
import { AgentsDialog, reloadAgents } from "./dialogs/agents"
import { TasksDialog } from "./dialogs/tasks"
import { focusWatchlist, WatchlistDialog } from "./dialogs/watchlist"
import { watchlistOps } from "../core/tools/watchlist/local"
import { noticesMessage, notificationText } from "../core/subagents/notification"
import { DESK_NOTE, deskNotification } from "../core/desk/notification"
import { deskReminder, deskSkippedNote, hasDeskKeyword, type DeskOptIn } from "../core/desk/keyword"
import { deskSettings } from "../core/desk/settings"
import { DESK_RUN } from "../core/desk/tool"
import { PLAYBOOKS } from "../core/desk/playbooks"
import { DeskApprovalCard } from "./dialogs/desk-approval"
import { HoldCard } from "./hold-card"
import { DESK_STATUS, DeskDialog, runStats } from "./dialogs/desk"
import { currentTarget, EffortDialog, effortText, rememberedEffort, saveEffortFor, supportNote } from "./dialogs/effort"
import { EFFORT_LEVELS, EFFORT_SYMBOL, effectiveEffort, effortChoices, isEffort, stepEffort, supportedEfforts, UnsupportedEffort, type Effort } from "../core/effort"
import { KeywordMark } from "./prompt/keyword"
import { fmtSeconds, fmtTokens } from "../core/subagents/result"
import { ToolsDialog } from "./dialogs/tools"
import { Home } from "./home"
import {
  attachSubagents,
  currentSession,
  exitTimeoutLine,
  recordCompact,
  recordRedaction,
  heldLine,
  recordTurn,
  resumeFromArgs,
  settleForExit,
  startSession,
  transcriptOfCurrent,
} from "./session"
import { resolveExportPath, writeExport } from "../core/session/export"
import { cycleMode } from "../core/permission/mode"

import { armExit, type HoldChoice, type Queued, closeDialog, contextLimits, EXIT_WINDOW_MS, NO_CACHE_USAGE, onExitRequest, providerName, pushLine, setState, state, type Line } from "./state"
import { addToTurn, requestCache, type TurnCache } from "./cache-usage"
import { flash, notify, say } from "./notify"
import { watchAutoBlocks } from "./auto-notice"
import { ModeLine } from "./mode-line"
import { terminalAttention, type Attention } from "./attention"
import { ShortcutsPane } from "./shortcuts"
import { loadModelPrefs } from "../core/model-prefs"
import { AgentPanel, isDeskRow, panelAgents } from "./agent-panel"
import { AutoOptInDialog } from "./dialogs/auto-optin"
import { probeSandbox, sandboxNotice } from "../core/tools/shell/sandbox"
import { YoloWarningDialog } from "./dialogs/yolo-warning"
import { FolderTrustDialog } from "./dialogs/folder-trust"
import { announceMcp } from "./mcp/notices"
import { Toasts } from "./toast"
import { ActivityRow, activeMs, startActivity } from "./activity"
import { now, useNow } from "./ui/clock"
import { pruneOldScratch, scratchCommand, scratchTurnStart, scratchTurnWarning } from "./scratch"
import { color, promptStyle } from "./theme"
import { cleanSelection, writeClipboard } from "./clipboard"
import { ArgumentHint, commandItem, Suggestions } from "./suggestions"
import { Transcript } from "./transcript"
import { setLinkRoots } from "./file-links"
import { scrollSetting, scrollTranscript } from "./scroll"
import { TodoPanel } from "./todo-panel"
import { PromptInput, undoKeyKind } from "./prompt/input"
import { addHistory, HistoryCursor, loadHistory, pastesFor, searchHistory } from "./prompt/history"
import { imagePath, MAX_IMAGE_BASE64, readClipboardImage, readImageFile, type PromptImage } from "./prompt/image"
import { isLargePaste, offsetSlice, offsetWidth, pasteLabel, PromptParts, type DraftSnapshot, type ExpandedPrompt } from "./prompt/parts"
import { BURST_HOLD_MS, PasteBurst } from "./prompt/burst"
import { editInEditor } from "./prompt/editor"
import { TODO_WRITE, TodoWriteInput } from "../core/tools/todos"
import { gapsLine } from "../core/loop/failures"
import { stripEchoes } from "../core/loop/stop-gate"

let abort: AbortController | undefined
/** /save bỏ qua OSC52 khi vượt quá mức này: hàng megabyte chuỗi escape có thể làm treo terminal. */
const MAX_OSC52_CHARS = 100_000
/** Được tăng bởi /clear để một stream vẫn đang tháo dỡ không bao giờ chạm vào transcript mới. */
let epoch = 0

/** /new (cũng gõ được /clear, /reset): dừng mọi lượt đang chạy và bắt đầu một session mới. */
export async function clearTranscript(runtime: Runtime) {
  epoch++
  // Thẻ của một lượt bị giữ lại thuộc về session cũ: trả lời nó sau epoch++ không mang lại gì.
  state.turnHold?.choose("cancel")
  setState("queue", [])
  abort?.abort()
  // Các lượt chạy desk trước tiên: bị cắt ở trạng thái đã dừng, chúng không khởi động agent mới nào trong khi các agent của chúng dừng.
  runtime.desk.stopAll()
  runtime.subagents.stopAll()
  await startSession(runtime, "clear")
}

function lineIndex(predicate: (line: Line) => boolean) {
  for (let i = state.lines.length - 1; i >= 0; i--) if (predicate(state.lines[i]!)) return i
  return -1
}

/**
 * Nén (compact) cuộc hội thoại (xem core/compact.ts). Chạy giống một lượt: esc dừng nó, /new
 * hủy bỏ nó. Khi thất bại, lịch sử được giữ nguyên (hoặc chỉ được cắt tỉa). "idle": người dùng đã
 * vắng mặt (idleCompact); nó tóm tắt khi vượt `state.idleCompactMinTokens` thay vì
 * ngưỡng auto, và được ghi lại và đếm như một lần nén tự động.
 */
export async function compact(runtime: Runtime, trigger: "auto" | "manual" | "idle", instructions?: string, projected?: number, force = false): Promise<boolean> {
  if (state.history.length === 0) {
    if (trigger === "manual") say("Chưa có hội thoại để nén.")
    return true
  }
  const mine = epoch
  const controller = new AbortController()
  abort = controller
  const limits = contextLimits()
  setState({ streaming: true, compacting: true, activity: startActivity({ compacting: true }) })
  try {
    // Request tóm tắt không được mang theo những gì người dùng đã xóa: che (mask) trước (ghi lại một lần), và đưa cho
    // bước nén những gì sẽ được gửi đi. Các block bị giữ lúc đó vẫn bị giữ trong phần được giữ lại sau khi nén.
    const masked = await redactHistory(state.history, runtime.redaction)
    // /new hoặc một lần dừng trong lúc đọc store: lịch sử và session không còn là của lần này nữa.
    if (epoch !== mine || controller.signal.aborted) return false
    if (masked.record.length > 0) {
      setState("history", masked.kept)
      recordRedaction(masked.record)
    }
    const held = heldLine(masked.temporary)
    if (held) pushLine(held)
    const result = await compactHistory(masked.sent, {
      // Auto: những gì request tiếp theo sẽ chứa, bao gồm cả tin nhắn đang được gửi.
      contextTokens: projected ?? state.contextTokens,
      onSummarize: () =>
        pushLine({
          kind: "info",
          text:
            trigger === "auto"
              ? "Context gần đầy: đang tóm tắt phần đầu hội thoại (dùng 1 request)…"
              : trigger === "idle"
                ? `Bạn vắng ${state.idleCompactMinutes} phút: đang tóm tắt phần đầu hội thoại để tin nhắn sau không phải gửi lại toàn bộ (dùng 1 request)…`
                : "Đang tóm tắt hội thoại (dùng 1 request)…",
        }),
      limits,
      // Bị ép sau một lỗi tràn context: tóm tắt ngay cả khi ước lượng thấp hơn ngưỡng.
      manual: trigger === "manual" || force,
      summarizeAbove: trigger === "idle" ? state.idleCompactMinTokens : undefined,
      instructions,
      summarize: async (head, extra) => {
        // Một request: scratchpad <analysis> rồi đến <summary> (Claude Code); bản gọn khi phần đầu quá lớn.
        const lean = tokensOf(head) > COMPACT_LEAN_TOKENS
        const text = await summarizeConversation({
          head,
          prompt: compactPrompt(extra, lean ? "lean" : "full"),
          skills: state.skills,
          sticky: state.activeSkills,
          registry: runtime.registry,
          sessionId: currentSession().id,
          memory: runtime.memory,
          // Đọc theo cách dễ dãi ở đó: bước nén không bao giờ giữ lại, và dùng chung tiền tố system của lượt.
          constraints: runtime.constraints,
          serverInstructions: () => runtime.mcp.instructions(),
          signal: controller.signal,
        })
        const summary = formatCompactSummary(text)
        if (summary === undefined) throw new Error("Bản tóm tắt bị cắt giữa chừng; hội thoại giữ nguyên.")
        return summary
      },
    })
    if (epoch !== mine) return false
    if (controller.signal.aborted) {
      pushLine({ kind: "info", text: "Đã dừng nén; hội thoại giữ nguyên." })
      return false
    }
    if (result.summary !== undefined || result.pruned > 0) {
      // Lời nhắc đồng hồ nằm trong các lượt đã bị bỏ: gửi lại nó ở lượt tiếp theo.
      // Tiền tố đã cache mất cùng với các tin nhắn cũ.
      setState({ history: result.messages, contextTokens: result.after, contextEstimated: true, clock: undefined, ...NO_CACHE_USAGE })
      recordCompact({ trigger: trigger === "manual" ? "manual" : "auto", before: result.before, after: result.after, messages: result.messages })
      pushLine({ kind: "compact", summary: result.summary, before: result.before, after: result.after, pruned: result.pruned })
    }
    if (result.error) {
      pushLine({ kind: "error", text: `Không tóm tắt được hội thoại: ${result.error}` })
      if (trigger !== "manual") {
        setState("compactFailures", (n) => n + 1)
        if (state.compactFailures >= MAX_AUTO_FAILURES) {
          pushLine({ kind: "info", text: `Tự nén lỗi ${MAX_AUTO_FAILURES} lần liên tiếp nên đã tắt cho phiên này; gõ /compact để thử lại.` })
        }
      }
    } else setState("compactFailures", 0)
    // Vẫn trên ngưỡng: không trả tiền cho một lần nén nữa cho đến khi context tăng lên.
    setState("compactFloor", limits && result.after >= limits.threshold ? result.after : undefined)
  } finally {
    if (epoch === mine) setState({ streaming: false, compacting: false, activity: undefined })
    if (abort === controller) abort = undefined
  }
  return true
}

/** Lượt đang được trả lời, để lúc thoát có thể chờ nó được lưu. */
let inflight: Promise<void> | undefined

/** Nén khi rảnh (core/idle-compact.ts): được kích hoạt khi không có gì chạy, nhiều nhất một lần mỗi đợt rảnh. */
const idleTimer = new IdleTimer()
let idleSpent = false
let armedMinutes = 0
/** Session mà timer và idleSpent thuộc về: một session khác (/resume, /clear) bắt đầu lại từ đầu. */
let armedFor: string | undefined

/** Các test kích hoạt ngay lần nén khi rảnh đang chờ thay vì đợi vài phút. */
export function idleTimerForTests() {
  return idleTimer
}

/** Giữ timer rảnh đồng bộ với app: được kích hoạt khi rảnh và có cuộc hội thoại, nếu không thì không. */
function syncIdleTimer(runtime: Runtime) {
  const session = currentSession().id
  if (armedFor !== session) {
    armedFor = session
    idleSpent = false
    idleTimer.disarm()
  }
  const idle = !state.streaming && !state.compacting && state.history.length > 0
  if (!idle || idleSpent || state.autoCompactOff || state.idleCompactMinutes <= 0) return idleTimer.disarm()
  // Một thiết lập mới từ /config có hiệu lực ngay lập tức.
  if (!idleTimer.armed || armedMinutes !== state.idleCompactMinutes) {
    armedMinutes = state.idleCompactMinutes
    idleTimer.arm(armedMinutes * 60_000, () => void idleCompact(runtime))
  }
}

/**
 * Người dùng đã vắng mặt `idleCompactMinutes`: tóm tắt một cuộc hội thoại lớn ngay bây giờ, để tin nhắn
 * tiếp theo không gửi lại toàn bộ nó tới một provider có prompt cache đã hết hạn. Thay vào đó sẽ chờ
 * khi có thứ cần người dùng (một prompt, một hộp thoại) hoặc vẫn còn việc đang chạy ở
 * nền; một cuộc hội thoại nhỏ, hoặc quá ngắn để tóm tắt, thì được để yên.
 */
async function idleCompact(runtime: Runtime) {
  if (state.streaming || state.compacting || state.history.length === 0) return
  if (state.autoCompactOff || state.compactFailures >= MAX_AUTO_FAILURES) return
  const busy =
    state.dialog || state.approval || state.question || state.deskApproval || inflight || state.queue.length > 0 || state.notices.length > 0
  const working = Object.values(state.agents).some((a) => a.status === "running" || a.status === "queued")
  // Không phải lúc này: thử lại sau một đợt rảnh khác.
  if (busy || working) return syncIdleTimer(runtime)
  if ((state.contextTokens ?? tokensOf(state.history)) < state.idleCompactMinTokens) return
  idleSpent = true
  await compact(runtime, "idle")
}

/** Một tin nhắn để gửi: văn bản cho model, những gì transcript hiển thị, các ảnh đã dán. */
type Outgoing = {
  text: string
  display?: string
  images?: PromptImage[]
  notice?: boolean
  desk?: DeskOptIn
  /** Các pill của ô nhập (nội dung dán, ảnh), để đặt lại nếu lượt bị giữ rồi bị hủy. */
  saved?: Queued["saved"]
  /** Các kết quả nền mà tin nhắn này mang theo, để xếp hàng lại nếu nó bị giữ rồi bị hủy. */
  noticeTexts?: string[]
}

/**
 * Kết quả của subagent chạy nền được gửi tới model trong một lượt riêng khi không có gì khác
 * đang diễn ra (task notifications của Claude Code). Chúng chờ khi một câu trả lời đang chạy, khi một prompt
 * đang nắm bàn phím hoặc có tin nhắn đang xếp hàng, và sau một lượt thất bại cho đến khi người dùng gửi
 * gì đó (một lỗi 429 không được lặp vòng).
 */
export function deliverNotices(runtime: Runtime) {
  if (state.notices.length === 0 || state.noticeHold || state.streaming || state.compacting) return
  if (state.approval || state.question || state.deskApproval || inflight || state.queue.length > 0) return
  const texts = [...state.notices]
  setState("notices", [])
  void send(runtime, { text: noticesMessage(texts), notice: true, noticeTexts: texts })
}

function send(runtime: Runtime, message: string | Outgoing) {
  // Bất kỳ lượt nào (tin nhắn đã gõ, tin nhắn đang xếp hàng, một kết quả nền) cũng kết thúc việc chờ rảnh.
  idleTimer.disarm()
  idleSpent = false
  let msg: Outgoing = typeof message === "string" ? { text: message } : message
  // Các kết quả subagent chưa được chuyển đi đi kèm phía trước những gì người dùng đã gõ.
  if (!msg.notice && state.notices.length > 0) {
    msg = { ...msg, display: msg.display ?? msg.text, text: `${noticesMessage(state.notices)}\n\n${msg.text}`, noticeTexts: [...state.notices] }
    setState("notices", [])
  }
  if (!msg.notice) setState("noticeHold", false)
  const turn = (async () => {
    // Các file được @-đính kèm từ nhiều lượt trước: nội dung của chúng bị bỏ một khi tích lũy đủ lớn (được gửi lại ở mọi request).
    const cleared = pruneAttachmentsForRequest(state.history, state.contextTokens)
    if (cleared) {
      setState({ history: cleared.messages, contextTokens: cleared.contextTokens, contextEstimated: true })
      say(`Đã dọn nội dung ${cleared.pruned} file gắn ở các lượt cũ để tiết kiệm context.`, "info")
    }
    // Gần chạm cửa sổ context: nén trước, để lượt này vẫn vừa.
    const config = await loadConfig()
    const projected =
      (state.contextTokens ?? tokensOf(state.history)) + estimateTokens(msg.text) + (msg.images?.length ?? 0) * IMAGE_TOKENS
    const auto = shouldAutoCompact({
      contextTokens: projected,
      limits: contextLimits(),
      floor: state.compactFloor,
      failures: state.compactFailures,
      disabled: config.autoCompact === "off",
    })
    if (auto) await compact(runtime, "auto", undefined, projected)
    const first = await turnWithHolds(runtime, msg, { recover: config.autoCompact !== "off" })
    if (typeof first === "boolean") return first
    return recoverOverflow(runtime, msg, first)
  })()
  const settled = turn.then(
    (ok) => ok,
    () => false,
  )
  const done = settled.then(() => {})
  inflight = done
  return settled.then((ok) => {
    if (inflight === done) inflight = undefined
    afterTurn(runtime, ok)
  })
}

/**
 * Được gửi sau một lượt đã chạy tool rồi bị tràn, một khi cuộc hội thoại đã được nén.
 * Một block nhắc nhở: văn bản của harness, không bao giờ hiển thị như thứ người dùng đã gõ (transcript.ts).
 */
const CONTINUE_AFTER_OVERFLOW = `<${REMINDER_TAG}>
Lượt trước bị ngắt vì hội thoại quá dài cho model; harness đã nén hội thoại. Tiếp tục yêu cầu gần nhất của người dùng từ chỗ đã làm được, không gọi lại tool đã có kết quả.
</${REMINDER_TAG}>`

/**
 * Provider báo request không vừa (reactive compact của Claude Code, ContextOverflowError của
 * opencode): nén ngay cả khi dưới ngưỡng, rồi thử thêm một lần. Một lượt
 * thất bại trước khi có tool nào chạy được gửi lại y nguyên; một lượt mà tool đã chạy thì được giữ và
 * tiếp tục, nên không tool nào chạy hai lần.
 */
async function recoverOverflow(runtime: Runtime, msg: Outgoing, how: "resend" | "continue"): Promise<boolean> {
  const mine = epoch
  const size = tokensOf(state.history)
  const finished = await compact(runtime, "auto", undefined, undefined, true)
  if (!finished || epoch !== mine) return false
  if (tokensOf(state.history) >= size) {
    pushLine({ kind: "info", text: "Không nén được hội thoại để gửi lại: gõ /compact với hướng dẫn ngắn hơn, hoặc /new để bắt đầu phiên mới." })
    return false
  }
  const again =
    how === "resend"
      ? await turnWithHolds(runtime, msg, { resend: true })
      : await turnWithHolds(runtime, { text: CONTINUE_AFTER_OVERFLOW, notice: true }, {})
  return again === true
}

let returnQueue: ((items: Queued[]) => void) | undefined
/** Đặt các tin nhắn trở lại ô nhập, phía trước bản nháp của nó, không có hiệu ứng nháy "queued messages". */
let restoreInput: ((items: Queued[]) => void) | undefined

/**
 * Một lượt, và thẻ của nó khi nó bị giữ lại trước khi gửi (memory/binding: không đọc được profile hoặc các ràng buộc):
 * thử lại, chạy mà không có các nguồn bị lỗi (chỉ cho lượt này và các sub-agent nó
 * khởi động), hoặc hủy. Một lần thử lại sau khi nén cũng đi qua đây, nên nó nhận cùng một thẻ.
 */
async function turnWithHolds(runtime: Runtime, msg: Outgoing, mode: { recover?: boolean; resend?: boolean }): Promise<boolean | "resend" | "continue"> {
  const mine = epoch
  let waive: Waiver | undefined
  let resend = mode.resend
  for (;;) {
    const result = await sendTurn(runtime, msg, { ...mode, resend, waive })
    // Bị dừng trong lúc đọc: chưa có gì được gửi, nên nó quay lại như một lần hủy ("Đã dừng." đang trên màn hình).
    if (result === "held-stopped") {
      giveBack(msg)
      return false
    }
    if (!(result instanceof TurnHeldError)) return result
    if (epoch !== mine) return false
    // Quá lớn đối với model: không lựa chọn nào giúp được (các ràng buộc không bao giờ bị cắt); dòng hiển thị cho biết lý do.
    if (result.hold.kind === "too-large") {
      giveBack(msg)
      return false
    }
    const hold = result.hold
    const sources: BoundSource[] = []
    if (hold.profile) sources.push("profile")
    if (hold.constraints) sources.push("constraints")
    const choice = await new Promise<HoldChoice>((resolve) =>
      setState("turnHold", {
        text: result.message,
        waive: waiveLabel(sources),
        choose: (c: HoldChoice) => {
          setState("turnHold", undefined)
          resolve(c)
        },
      }),
    )
    if (epoch !== mine) return false
    if (choice === "cancel") {
      giveBack(msg)
      return false
    }
    // Chỉ những gì bị lỗi mới bị bỏ ra; một nguồn đọc lại được ở lần sau thì được gửi.
    if (choice === "waive") waive = { profile: waive?.profile || !!hold.profile, constraints: waive?.constraints || !!hold.constraints }
    // Dòng của câu hỏi đã có trên màn hình rồi.
    resend = true
  }
}

/**
 * Một lượt bị giữ sẽ không được gửi: dòng của nó rời khỏi màn hình (model chưa bao giờ thấy nó) và lời của nó
 * quay lại ô nhập một lần, phía trước những gì đã gõ trong lúc đó và bản nháp. Các kết quả nền nó
 * mang theo sẽ chờ lại tin nhắn tiếp theo.
 */
function giveBack(msg: Outgoing) {
  if (!msg.notice) {
    const at = lineIndex((l) => l.kind === "user" && l.text === (msg.display ?? msg.text))
    if (at >= 0) setState("lines", (lines) => lines.filter((_, i) => i !== at))
  }
  if (msg.noticeTexts && msg.noticeTexts.length > 0) setState("notices", (n) => [...msg.noticeTexts!, ...n])
  const items: Queued[] = msg.notice
    ? []
    : [{ text: msg.text, display: msg.display ?? msg.text, images: msg.images ?? [], saved: msg.saved ?? {}, ...(msg.desk ? { desk: msg.desk } : {}) }]
  items.push(...state.queue)
  setState("queue", [])
  if (items.length > 0) restoreInput?.(items)
}

/**
 * Một lượt đã kết thúc. Các tin nhắn gõ trong lúc đó được gửi tiếp, mỗi lượt một tin; sau một lần dừng hoặc lỗi
 * chúng quay lại ô nhập thay vào đó, để được kiểm tra trước khi gửi (Claude Code).
 */
function afterTurn(runtime: Runtime, ok: boolean) {
  if (state.streaming) return
  if (!ok) setState("noticeHold", true)
  if (state.queue.length === 0) return deliverNotices(runtime)
  if (!ok) {
    const items = [...state.queue]
    setState("queue", [])
    return returnQueue?.(items)
  }
  const [next, ...rest] = state.queue
  setState("queue", rest)
  void send(runtime, next!)
}

/** Phía terminal của app (attention.ts), được đặt trong lúc app được mount. */
let attention: Attention | undefined

/** Thời gian lần nhấn x đầu tiên trên một dòng panel subagent chờ lần nhấn thứ hai. */
const STOP_WINDOW_MS = 2000

/** Các lượt ngắn hơn mức này kết thúc mà không có dòng "✻ Xong sau …". */
const DONE_LINE_MS = 5000
/** Thời gian văn bản được stream được giữ trong buffer trước khi tới transcript (một frame ở 30 fps). */
const FLUSH_MS = 32

/**
 * Cập nhật dòng đang làm việc: bất kỳ sự kiện nào cũng là dấu hiệu còn sống và kết thúc việc chờ retry; các delta và
 * input của tool ước lượng output đến lúc này, và số đếm của provider thay thế ước lượng theo từng bước.
 */
function track(event: AgentEvent) {
  if (!state.activity) return
  setState(
    produce((s) => {
      const a = s.activity
      if (!a) return
      a.lastProgressAt = now()
      if (event.type !== "retry") a.retry = undefined
      switch (event.type) {
        case "text-delta":
          a.streamedOut += event.text.length / 4
          a.phase = "writing"
          break
        case "progress":
          a.phase = "reasoning"
          break
        case "tool-start":
          a.tools[event.callId] = event.name
          a.phase = undefined
          a.streamedOut += (JSON.stringify(event.input ?? "")?.length ?? 0) / 4
          break
        case "tool-end":
          delete a.tools[event.callId]
          a.phase = undefined
          break
        case "step":
          a.phase = undefined
          break
        case "step-usage":
          a.billedOut += event.outputTokens
          a.streamedOut = 0
          break
        case "retry":
          a.retry = { attempt: event.attempt, max: event.max, until: event.until, label: event.label }
          // Một request bị cắt giữa bước có thể không bao giờ gửi tool-end cho các lời gọi của nó: không để lại tên tool nào trên dòng.
          a.tools = {}
          a.phase = undefined
          break
        case "error":
          a.tools = {}
          a.phase = undefined
          break
      }
    }),
  )
}

/** Các file mà tin nhắn @-nhắc tới, được đọc cho model; ảnh chỉ cho model nhìn được ảnh. */
function mentionsOf(runtime: Runtime, text: string) {
  if (!text.includes("@")) return undefined
  const target = state.provider && state.model ? { provider: state.catalog[state.provider]!, model: state.model } : undefined
  return attachMentions(text, {
    workspace: runtime.workspace,
    files: runtime.files,
    history: state.history,
    images: !!target?.provider && acceptsImageInput(target),
  })
}

/**
 * Một lượt; true khi nó chạy đến cuối (không bị dừng, không lỗi, không có /clear trong lúc đó).
 * `recover`: một lỗi tràn context trả về cách retry sau khi nén (recoverOverflow)
 * thay vì false; một lượt thất bại trước khi có tool nào chạy khi đó bị bỏ ra khỏi lịch sử.
 * `resend`: gửi lại cùng tin nhắn, dòng của nó đã có trong transcript.
 */
async function sendTurn(
  runtime: Runtime,
  msg: Outgoing,
  mode: { recover?: boolean; resend?: boolean; waive?: Waiver } = {},
): Promise<boolean | "resend" | "continue" | TurnHeldError | "held-stopped"> {
  // Một lượt thông báo đã có các dòng "◆ Subagent nền …" của nó.
  if (!msg.notice && !mode.resend) pushLine({ kind: "user", text: msg.display ?? msg.text })
  const userLine = msg.notice || mode.resend ? -1 : state.lines.length - 1
  const mine = epoch
  const live = () => epoch === mine
  let failed = false
  /** Các request của lượt này, được cộng dồn khi usage của chúng đến. */
  let turnCache: TurnCache | undefined
  /** Bị giữ trước khi gửi (memory/binding): turnWithHolds hiển thị thẻ. */
  let held: TurnHeldError | undefined
  /** Bị giữ, nhưng người dùng đã dừng lượt trong lúc các nguồn đang được đọc: không có thẻ. */
  let heldStopped = false
  let overflow: "resend" | "continue" | undefined
  // Request đã yêu cầu ultradesk (từ khóa, /<playbook>) và model đã bắt đầu một lượt chạy.
  let deskStarted = false
  /** Cổng dừng (stop gate) đã bỏ cuộc: lượt kết thúc mà không có câu trả lời (dòng hoàn tất nói rõ điều đó). */
  let unanswered = false
  // Chỉ số của dòng assistant đang nhận văn bản; -1 sau một tool call.
  let current = -1
  // Các block thẻ không bao giờ hiển thị, kể cả khi đang stream (spec 007): mỗi dòng assistant một bộ lọc.
  let cards = cardStreamFilter()
  /** Thẻ mà câu trả lời của lượt này kết thúc bằng (core đã kiểm tra nó); được đặt tên và ghi chú khi lượt được ghi lại. */
  let cardDraft: CardDraft | undefined
  let madeCard: Card | undefined
  const edit = (index: number, fn: (line: any) => void) => {
    if (live() && index >= 0) setState(produce((s) => fn(s.lines[index])))
  }
  // Các delta văn bản được giữ trong buffer và ghi một lần mỗi frame (opencode gộp các sự kiện của nó theo cùng
  // cách): mỗi token một lần ghi store sẽ dàn lại bố cục câu trả lời cho từng token. Mọi sự kiện khác
  // đều flush trước, để các dòng giữ đúng thứ tự.
  let pending = ""
  let flushTimer: ReturnType<typeof setTimeout> | undefined
  const flush = () => {
    if (flushTimer) clearTimeout(flushTimer)
    flushTimer = undefined
    const text = pending
    pending = ""
    if (!text || !live()) return
    track({ type: "text-delta", text })
    if (current < 0) {
      pushLine({ kind: "assistant", text: "", done: false })
      current = state.lines.length - 1
    }
    edit(current, (l) => (l.text += text))
  }
  /**
   * Màn hình đang ở đâu khi mỗi request model gần nhất bắt đầu: số dòng tới lúc đó, và
   * dòng assistant đang mở lúc đó cùng độ dài của nó; [trước request áp chót, trước request cuối, hiện tại].
   * Một lần rút lại (retract — stop gate đã bỏ văn bản của `steps` request cuối) cắt màn hình trở lại:
   * tới trước request cuối, hoặc, khi request đó không viết gì và lịch sử đã mất phần mở đầu
   * bên cạnh các tool call của request trước, tới trước request đó.
   */
  type StepMark = { lines: number; current: number; length: number }
  const mark = (): StepMark => {
    const open = state.lines[current]
    return { lines: state.lines.length, current, length: open?.kind === "assistant" ? open.text.length : 0 }
  }
  let stepMarks: [StepMark, StepMark, StepMark] = [mark(), mark(), mark()]
  const retract = (steps: 0 | 1 | 2) => {
    pending = ""
    if (flushTimer) clearTimeout(flushTimer)
    flushTimer = undefined
    cards = cardStreamFilter()
    // stepMarks[2] là nơi request vẫn đang stream bắt đầu (0: một stream bị cắt giữa bước).
    const from = stepMarks[2 - steps]!
    if (live()) {
      setState(
        produce((s) => {
          const open = s.lines[from.current]
          if (from.current >= 0 && open?.kind === "assistant") open.text = open.text.slice(0, from.length)
          // Chỉ văn bản của request bị bỏ mới bị xóa: các dòng tool của nó (một todo_write cạnh một bản nháp) vẫn ở lại.
          s.lines = s.lines.filter((l, i) => i < from.lines || l.kind !== "assistant")
        }),
      )
    }
    current = from.current >= 0 && from.current < from.lines ? from.current : -1
    stepMarks = [mark(), mark(), mark()]
  }
  const closeText = () => {
    pending += cards.end()
    cards = cardStreamFilter()
    flush()
    // Các dòng trạng thái todo được lặp lại rời khỏi màn hình khi chúng rời khỏi lịch sử (loop/stop-gate.ts).
    edit(current, (l) => {
      l.text = stripEchoes(l.text)
      l.done = true
    })
    current = -1
  }

  // Input của todo_write theo call id; panel chỉ cập nhật một khi lời gọi được chấp nhận.
  const todoCalls = new Map<string, unknown>()

  const controller = new AbortController()
  abort = controller
  setState({ streaming: true, activity: startActivity() })
  // Thư mục tạm được tạo ở lượt đầu tiên (không có thư mục rỗng cho một session không bao giờ
  // chat), và lại được tạo sau khi OS dọn sạch thư mục temp; kích thước của nó thỉnh thoảng được đo.
  await scratchTurnStart(runtime)
  try {
    // Các @-mention trong những gì người dùng đã gõ (không tính trong văn bản dán vào: code ở đó đầy dấu "@").
    const attached = msg.notice ? undefined : await mentionsOf(runtime, msg.display ?? msg.text)
    if (attached && attached.files.length > 0) edit(userLine, (l) => (l.files = attached.files))
    if (!live() || controller.signal.aborted) return false
    // Các lượt chạy desk được cho phép bởi hành động của người dùng (từ khóa, /desk on, /<playbook>), không bao giờ bởi một thông báo.
    const optIn: DeskOptIn | undefined = msg.notice || PLAYBOOKS.length === 0 ? undefined : (msg.desk ?? (state.deskMode ? "session" : undefined))
    runtime.deskOptIn = optIn
    // Các sub-agent khởi động trong lượt này nhận cùng lựa chọn (SubagentManager đọc nó lúc khởi động).
    runtime.turnWaiver = mode.waive
    // Các thẻ theo công tắc của notebook trong /config, được đọc cho mỗi lượt (spec 007).
    const cardConfig = await loadConfig()
    const cardsOn = runtime.memory.id === "notebook" && cardsSwitchOn(cardConfig)
    const autoSave = cardsOn && cardsAutoSave(cardConfig)
    const turn = runAgent({
      history: state.history,
      input: msg.text,
      cards: cardsOn,
      cardOutcomes: cardOutcomes(),
      ...(optIn ? { preload: [DESK_RUN], desk: deskReminder(optIn, PLAYBOOKS) } : {}),
      images: [...(msg.images ?? []), ...(attached?.images ?? [])],
      attachments: attached?.parts,
      skills: state.skills,
      sticky: state.activeSkills,
      prevClock: state.clock,
      registry: runtime.registry,
      signal: controller.signal,
      sessionId: currentSession().id,
      // Một thông báo là văn bản của harness, không phải của người dùng: không chạy hook user-prompt nào trên nó.
      hooks: msg.notice ? undefined : runtime.hooks,
      memory: runtime.memory,
      constraints: runtime.constraints,
      waive: mode.waive,
      redaction: runtime.redaction,
      serverInstructions: () => runtime.mcp.instructions(),
      compactAt: state.autoCompactOff ? undefined : contextLimits()?.threshold,
    })
    for await (const event of turn) {
      if (!live()) continue
      if (event.type === "text-delta") {
        pending += cards.push(event.text)
        flushTimer ??= setTimeout(flush, FLUSH_MS)
        continue
      }
      flush()
      track(event)
      switch (event.type) {
        case "tool-start":
          closeText()
          pushLine({ kind: "tool", callId: event.callId, name: event.name, label: event.label, status: "running", step: event.step })
          if (event.name === TODO_WRITE) todoCalls.set(event.callId, event.input)
          if (event.name === DESK_RUN) deskStarted = true
          break
        case "tool-end":
          edit(
            lineIndex((l) => l.kind === "tool" && l.callId === event.callId),
            (l) => Object.assign(l, { status: event.ok ? "ok" : "error", output: event.output, durationMs: event.durationMs }),
          )
          if (event.ok && event.chart) {
            pushLine({ kind: "chart", data: event.chart })
            currentSession().noteChart(event.callId, event.chart)
          }
          if (event.ok && todoCalls.has(event.callId)) {
            const parsed = TodoWriteInput.safeParse(todoCalls.get(event.callId))
            if (parsed.success) setState("liveTodos", parsed.data.todos)
          }
          break
        case "card":
          cardDraft = event.card
          break
        case "notice":
          pushLine({ kind: "info", text: event.text })
          break
        case "step":
          // Văn bản đang chờ đã được flush ở trên: màn hình lúc request tiếp theo bắt đầu.
          stepMarks = [stepMarks[1], stepMarks[2], mark()]
          break
        case "retract":
          retract(event.steps)
          break
        case "memory-redaction": {
          // Các mask mà store đã xác nhận thay thế lịch sử vĩnh viễn; các mask bị giữ chỉ nằm trong những gì đã gửi.
          if (event.record.length > 0) {
            setState("history", event.kept)
            recordRedaction(event.record)
          }
          const held = heldLine(event.temporary)
          if (held) pushLine(held)
          break
        }
        case "step-usage": {
          // Cập nhật trực tiếp trong một vòng lặp tool dài: prompt của mỗi bước cộng với câu trả lời của nó (opencode).
          if (event.inputTokens > 0) setState({ contextTokens: event.inputTokens + event.outputTokens, contextEstimated: false })
          // Phần chia cache của provider cho request này, và cho lượt tính đến giờ (/context).
          const request = requestCache(event, Date.now(), state.lastRequest)
          turnCache = addToTurn(turnCache, request)
          setState({ lastRequest: request, lastTurnCache: turnCache })
          break
        }
        case "error":
          failed = true
          pushLine({ kind: "error", text: event.message })
          if (isContextOverflow(event.message)) {
            if (mode.recover) {
              overflow = "resend"
              pushLine({ kind: "info", text: "Hội thoại quá dài cho model: đang nén rồi thử lại một lần." })
            } else pushLine({ kind: "info", text: "Hội thoại có thể đã quá dài cho model này: gõ /compact để nén rồi hỏi lại." })
          }
          break
        case "done":
          // Bị tràn trước khi có tool nào chạy: không có gì đáng giữ, tin nhắn được gửi lại.
          if (overflow && !event.messages.some((m) => m.role === "tool")) break
          if (overflow) overflow = "continue"
          if (event.usage) setState({ contextTokens: event.usage.contextTokens, contextEstimated: event.usage.estimated })
          if (event.messages.length > 0) {
            setState("history", (history) => [...history, ...event.messages])
            // Trước khi lượt được đưa vào hàng đợi: thẻ được ghi cùng với nó, đặt tên theo số thứ tự của nó.
            if (cardDraft) madeCard = takeCard(cardDraft)
            cardDraft = undefined
            recordTurn(event.messages, event.usage?.contextTokens, { recoveries: event.recoveries, unanswered: event.unanswered, retiredTodos: event.retiredTodos, dataGaps: event.dataGaps, ungrounded: event.ungrounded })
          }
          if (event.dataGaps) {
            closeText()
            pushLine({ kind: "info", text: gapsLine(event.dataGaps) })
          }
          if (event.clock) setState("clock", event.clock)
          if (event.unanswered) unanswered = true
          break
      }
    }
    flush()
    if (live() && madeCard) {
      closeText()
      // Không bao giờ chiếm phím: lần gõ phím tiếp theo của người dùng thuộc về prompt (một chữ "x" ở đó không được làm đóng
      // thẻ). Nó được lưu hoặc bỏ đi trong /memory, ở tab Gợi ý.
      pushLine({ kind: "card", card: madeCard, state: "pending" })
      if (autoSave) autoSaveCard(runtime.memory, madeCard)
    }
    madeCard = undefined
    if (live() && controller.signal.aborted) pushLine({ kind: "info", text: "Đã dừng." })
  } catch (error) {
    // Các lỗi thiết lập (không có provider, model hoặc key) được ném ra trước khi lượt bắt đầu.
    failed = true
    flush()
    if (error instanceof TurnHeldError && error.role === "main" && controller.signal.aborted) {
      heldStopped = true
      if (live()) pushLine({ kind: "info", text: "Đã dừng." })
    } else if (error instanceof TurnHeldError && error.role === "main") {
      held = error
      // Không đọc được: thẻ sẽ nói điều đó. Quá lớn: không có thẻ, dòng này nói điều đó.
      if (live() && error.hold.kind === "too-large") pushLine({ kind: "error", text: error.message })
    } else if (live()) pushLine({ kind: "error", text: describeError(error) })
  } finally {
    runtime.turnWaiver = undefined
    // Sau /clear, buffer không thuộc về gì cả; không bao giờ để timer của nó kích hoạt vào một lượt sau.
    clearTimeout(flushTimer)
    if (!live()) pending = ""
    const worked = state.activity ? activeMs(state.activity, now()) : 0
    if (live()) {
      closeText()
      // Người dùng đã yêu cầu ultradesk trong tin nhắn này nhưng model không chạy playbook nào: nói ra điều đó,
      // nếu không thì không có gì trên màn hình cho biết lượt chạy chưa bao giờ bắt đầu (/desk on có pill riêng trên dòng mode).
      if (msg.desk && msg.desk !== "session" && !deskStarted && !failed && !controller.signal.aborted && PLAYBOOKS.length > 0) {
        pushLine({ kind: "info", text: deskSkippedNote(msg.desk, PLAYBOOKS) })
      }
      // Người đang nhìn sang một cửa sổ khác sẽ nghe báo rằng câu trả lời (hoặc lỗi) đã có.
      // Một lượt bị giữ cho biết vì sao nó chờ (dòng cuối cùng trên màn hình là câu trả lời trước đó).
      if (held && !msg.notice) attention?.attention("error", held.message.replace(/\s+/g, " ").trim().slice(0, 120))
      else if (!controller.signal.aborted && !msg.notice && !overflow) {
        const last = state.lines.findLast((l) => l.kind === "assistant" || l.kind === "error")
        const text = last && "text" in last ? last.text.replace(/\s+/g, " ").trim().slice(0, 120) : ""
        attention?.attention(failed ? "error" : "done", failed ? `Lỗi: ${text}` : text || "Đã trả lời xong")
      }
      // Một lượt dài đã chạy đến cuối cho biết nó mất bao lâu ("Worked for" của Claude Code).
      if (!failed && !controller.signal.aborted && (worked >= DONE_LINE_MS || unanswered)) {
        pushLine({ kind: "done", ms: worked, background: backgroundRunning() || undefined, ...(unanswered ? { unanswered } : {}) })
      }
      // Thư mục tạm đã vượt qua một mốc kích thước: được báo dưới câu trả lời này, mỗi mốc một lần.
      const scratchWarning = await scratchTurnWarning(runtime)
      if (scratchWarning && live()) pushLine({ kind: "warning", text: scratchWarning })
      // Các tool vẫn đang được đánh dấu là đang chạy chưa bao giờ nhận được kết quả (lượt bị hủy giữa chừng).
      setState(
        produce((s) => {
          for (const l of s.lines) if (l.kind === "tool" && l.status === "running") Object.assign(l, { status: "error", output: "Đã dừng." })
        }),
      )
    }
    // Lịch sử lúc này chứa các lời gọi đã được chấp nhận (hoặc, sau một lần hủy, không có lời gọi nào của lượt này).
    setState("liveTodos", undefined)
    setState({ streaming: false, activity: undefined })
    if (abort === controller) abort = undefined
  }
  if (heldStopped && live()) return "held-stopped"
  if (held && live()) return held
  if (overflow && live() && !controller.signal.aborted) return overflow
  return live() && !failed && !controller.signal.aborted
}

export function App(props: {
  runtime: Runtime
  resume?: string
  /** Các test thay thế bước cuối cùng (hủy renderer, kết thúc process). */
  onExit?: () => void
}) {
  const renderer = useRenderer()
  const dims = useTerminalDimensions()
  const [draft, setDraft] = createSignal("")
  const [selected, setSelected] = createSignal(0)
  /**
   * Ai nắm bàn phím thay cho prompt: một yêu cầu chấp thuận hoặc một câu hỏi từ model.
   * Mọi quy tắc ẩn prompt, đóng hộp thoại hoặc chuyển hướng Esc đều đi qua đây.
   */
  const owner = () => (state.yoloWarning ? "yolo" : undefined) ?? state.approval ?? state.question ?? state.folderTrust ?? state.autoOptIn ?? state.deskApproval ?? state.turnHold
  /** Các dòng của panel subagent (tick mỗi giây một lần để các agent đã xong rời đi). */
  const panelTick = useNow(1000)
  const panelList = createMemo(() => panelAgents(panelTick()))
  // Dòng đang chọn vẫn nằm trong danh sách khi danh sách thay đổi; một panel trống trả lại phím.
  createEffect(() => {
    const at = state.panelFocus
    if (at === undefined) return
    const n = panelList().length
    if (n === 0 || owner() || state.dialog) setState("panelFocus", undefined)
    else if (at >= n) setState("panelFocus", n - 1)
  })
  /** Bản nháp tại thời điểm Esc đóng danh sách "/"; nó mở lại ngay khi bản nháp thay đổi. */
  const [dismissedFor, setDismissedFor] = createSignal<string>()
  let input: TextareaRenderable | undefined

  /**
   * Rời đi: dừng câu trả lời đang chạy và chờ — trong một hạn chót 2 s duy nhất — cho nó được lưu,
   * hook session-end và các MCP server dừng lại (không để lại process con mồ côi), rồi khôi phục
   * terminal.
   */
  const exit = async () => {
    if (state.exiting) return
    if (props.onExit) return props.onExit()
    setState("exiting", true)
    abort?.abort()
    props.runtime.desk.stopAll()
    props.runtime.subagents.stopAll()
    const deadline = Date.now() + 2000
    // Được báo sau khi terminal đã được khôi phục; được đặt khi không phải mọi thao tác ghi của session đều hoàn tất.
    let unsaved: string | undefined
    let settled = false
    await Promise.race([
      Promise.all([
        // Cũng chờ cả câu trả lời đã bị hủy: nó đưa lượt của nó vào hàng đợi khi kết thúc, nên việc chờ
        // các thao tác ghi bắt đầu sau nó.
        (inflight ?? Promise.resolve()).then(async () => {
          unsaved = await settleForExit(Math.max(100, deadline - Date.now() - 50))
          settled = true
        }),
        props.runtime.subagents.flush(),
        props.runtime.desk.flush(),
        props.runtime.hooks.emit({ type: "session-end", sessionId: currentSession().id }),
        props.runtime.mcp.stop(),
      ]),
      new Promise((r) => setTimeout(r, 2000)),
    ])
    // Hết thời gian chờ trước khi các thao tác ghi được kiểm tra (một câu trả lời bị hủy kết thúc chậm): chỉ báo ra
    // khi session thật sự có thứ đang chờ.
    if (!settled) unsaved = exitTimeoutLine(currentSession())
    // Store của notebook bị khóa trên Windows khi đang mở; session-end cũng kích hoạt khi /clear, nên không đặt ở đó.
    closeMemory(props.runtime)
    attention?.clear()
    renderer.destroy()
    if (unsaved) process.stderr.write(unsaved + "\n")
    process.exit(0)
  }
  onExitRequest(() => void exit())
  onCleanup(() => onExitRequest(undefined))

  /**
   * Sao chép những gì chuột đã bôi đen (copy-on-select của opencode); true khi có gì đó được
   * sao chép. `keep` giữ nguyên vùng bôi đen.
   */
  function copySelection(keep = false) {
    // Bên trong prompt, một pill được sao chép thành nội dung nó chứa, không phải nhãn của nó (#353).
    const selected = renderer.getSelection()?.selectedRenderables ?? []
    const inPrompt = !!input && input.hasSelection() && selected.length > 0 && selected.every((r) => r === input)
    const range = inPrompt ? input!.getSelection() : null
    const text = range ? parts.copyText(range.start, range.end) : cleanSelection(renderer.getSelection()?.getSelectedText() ?? "")
    if (!keep) renderer.clearSelection()
    if (!text) return false
    writeClipboard(text, (t) => renderer.copyToClipboardOSC52(t))
    flash(`Đã copy ${[...text].length} ký tự`, 2000, "success")
    return true
  }
  // Một thao tác kéo đã xong được sao chép ngay — không cần gõ phím, giống Claude Code trong terminal.
  const onSelection = () => {
    // Văn bản bôi đen bên trong prompt vẫn được bôi đen, nên gõ phím hoặc Backspace
    // sẽ thay thế nó như trong một trình soạn thảo văn bản.
    const selected = renderer.getSelection()?.selectedRenderables ?? []
    copySelection(selected.length > 0 && selected.every((r) => r === input))
    // Một cú click/kéo chuyển focus tới thứ được click; việc gõ phím vẫn phải đi vào prompt.
    if (!state.dialog && !owner()) input?.focus()
  }
  renderer.on("selection", onSelection)
  onCleanup(() => renderer.off("selection", onSelection))

  const offMcp = props.runtime.mcp.onChange((status) => {
    announceMcp(state.mcp, status)
    setState("mcp", status)
  })
  onCleanup(() => offMcp())

  // Các tool có tác dụng phụ hỏi trước. Một câu hỏi đang chờ chiếm bàn phím: mọi hộp thoại
  // đang mở đều đóng để các phím của nó không thể đồng thời tác động lên prompt.
  props.runtime.permissions.interactive = true
  // Các câu hỏi từ model (ask_user) chiếm bàn phím theo cùng cách; yêu cầu chấp thuận được ưu tiên trước.
  props.runtime.questions.interactive = true
  // Terminal được báo những gì agent làm: vòng tiến trình, trạng thái chương trình, thông báo.
  attention = terminalAttention(renderer, () => state.terminalNotify)
  const onFocus = () => attention?.focus(true)
  const onBlur = () => attention?.focus(false)
  renderer.on("focus", onFocus)
  renderer.on("blur", onBlur)
  createEffect(() => attention?.setBusy(state.approval ? "permission" : state.question ? "question" : state.streaming ? "working" : "idle"))
  onCleanup(() => {
    renderer.off("focus", onFocus)
    renderer.off("blur", onBlur)
    attention?.clear()
    attention = undefined
  })
  const offQuestion = props.runtime.questions.onChange((head) => {
    if (head) attention?.attention("question", "Model đang hỏi bạn một câu")
    setState("question", head)
    if (!head) deliverNotices(props.runtime)
  })
  const offPending = props.runtime.permissions.onPending((pending) => setState("approvals", pending))
  const subagents = props.runtime.subagents
  // Các lượt chạy của một session không còn hiển thị (/clear, /new) vẫn báo cáo trong lúc dừng: bỏ qua chúng.
  const offAgents = subagents.onChange((view) => {
    if (view.sessionId === currentSession().id) setState("agents", view.id, reconcile(view))
  })
  const offSlots = subagents.limiter.onChange(() => setState("agentSlots", subagents.limiter.stats()))
  const offCharts = subagents.onChart((chart, view, callId) => {
    if (view.sessionId !== currentSession().id) return
    pushLine({ kind: "chart", data: chart })
    currentSession().noteChart(callId, chart)
  })
  // Một subagent chạy nền đã xong: một dòng ngay bây giờ, kết quả của nó tới model khi rảnh.
  const offFinished = subagents.onFinished((view) => {
    if (view.sessionId !== currentSession().id) return
    const stats = `${view.toolCount} tool · ${fmtTokens(view.usage.input + view.usage.output)} token · ${fmtSeconds((view.endedAt ?? Date.now()) - (view.startedAt ?? view.createdAt))}`
    const status = { completed: "xong", failed: "lỗi", stopped: "đã dừng" }[view.status as string] ?? view.status
    pushLine({ kind: "agent-notice", agentId: view.id, status, text: `Subagent nền ${view.type} (${view.description}) · ${status} · ${stats}${view.error ? ` · ${view.error}` : ""}` })
    setState("notices", (n) => [...n, notificationText(view)])
    deliverNotices(props.runtime)
  })
  const desk = props.runtime.desk
  const offDesk = desk.onChange((view) => {
    if (view.sessionId === currentSession().id) setState("deskRuns", view.id, reconcile(view))
  })
  // Một lượt chạy desk đã xong: một dòng và một thông báo cho cả lượt chạy, không bao giờ mỗi agent một cái.
  const offDeskDone = desk.onFinished((view) => {
    if (view.sessionId !== currentSession().id) return
    const status = DESK_STATUS[view.status]
    pushLine({ kind: "agent-notice", agentId: view.id, status, text: `Ultradesk ${view.playbook} (${view.id}) · ${status} · ${runStats(view)}${view.error ? ` · ${view.error}` : ""}` })
    setState("notices", (n) => [...n, `${deskNotification(view)}\n${DESK_NOTE}`])
    deliverNotices(props.runtime)
  })
  const offDeskAsk = props.runtime.deskApprovals.onChange((head) => {
    if (head) attention?.attention("question", `Ultradesk cần bạn duyệt: ${head.playbook}`)
    setState("deskApproval", head)
    if (!head) deliverNotices(props.runtime)
  })
  desk.onPersistError = (error) => pushLine({ kind: "error", text: `Không lưu được journal của ultradesk: ${error instanceof Error ? error.message : String(error)}` })
  onCleanup(() => {
    offDesk()
    offDeskDone()
    offDeskAsk()
  })
  subagents.onPersistError = (error) =>
    pushLine({ kind: "error", text: `Không lưu được transcript của subagent: ${error instanceof Error ? error.message : String(error)}` })
  onCleanup(() => {
    offPending()
    offAgents()
    offSlots()
    offCharts()
    offFinished()
  })
  setState("permissionMode", props.runtime.permissions.mode)
  const offAuto = props.runtime.auto.onChange(() => setState("autoPausedUntil", props.runtime.auto.paused()))
  const offAutoBlocks = watchAutoBlocks(props.runtime.auto, notify)
  onCleanup(() => {
    offAuto()
    offAutoBlocks()
  })
  const offMode = props.runtime.permissions.onModeChange((mode) => setState("permissionMode", mode))
  onCleanup(() => offMode())
  createEffect(
    on(
      () => [Boolean(state.approval || state.question), Boolean(state.activity)] as const,
      ([waiting, active]) => {
        const a = state.activity
        if (!active || !a) return
        if (waiting && a.pausedAt === undefined) setState("activity", "pausedAt", now())
        else if (!waiting && a.pausedAt !== undefined) setState("activity", { pausedMs: a.pausedMs + (now() - a.pausedAt), pausedAt: undefined })
      },
    ),
  )
  const offApproval = props.runtime.permissions.onChange((head) => {
    if (head) attention?.attention("approval", `Cần bạn duyệt: ${truncate(head.label, 80)}`)
    setState("approval", head)
    if (!head) queueMicrotask(() => deliverNotices(props.runtime))
  })
  onCleanup(() => {
    offApproval()
    offQuestion()
    props.runtime.questions.interactive = false
    props.runtime.questions.cancelAll()
    props.runtime.permissions.interactive = false
    props.runtime.permissions.denyAll()
  })

  // Được đăng ký trước khi bất cứ thứ gì bên dưới await: một bản tải xuống đến trong lúc session khởi động sẽ
  // không bị mất. Một bản mới thay thế toàn bộ bản cũ (các model nó bỏ đi cũng bị bỏ theo), và các provider
  // có key được đếm lại: một provider mới với catalog có thể đã có env var được đặt.
  // Cho đến khi onMount đặt catalog đầu tiên, nó tự lấy bản mới nhất (currentCatalog), nên một
  // bản đến sớm hơn chỉ đánh dấu các provider cần đếm lại lúc đó: đặt catalog
  // trước sẽ khiến nó bị coi là "khởi động xong" trong khi provider và model vẫn chưa được đặt.
  let catalogSet = false
  let catalogMissed = false
  const recountConnected = () => void connectedProviders().then((connected) => setState({ connected }))
  const offCatalog = onCatalogChange((catalog) => {
    if (!catalogSet) return void (catalogMissed = true)
    setState({ catalog })
    recountConnected()
  })
  onCleanup(offCatalog)

  onMount(async () => {
    void props.runtime.mcp.start()
    // Các skill/agent riêng của thư mục chờ người dùng tin cậy nó (src/core/folder-trust.ts).
    const folder = props.runtime.mcp.cwd
    const extras = await projectExtras(folder)
    const allowed = !extras || (await new FolderTrust().isTrusted(folder))
    setState({ projectAllowed: allowed, folderTrust: allowed ? undefined : extras })
    const [config, skillSet, catalog, modelPrefs] = await Promise.all([
      loadConfig(),
      loadSkills(skillRoots(folder, { project: allowed })),
      loadCatalog(),
      loadModelPrefs(),
    ])
    const connected = await connectedProviders()
    // Một key từ env var được tính là đã kết nối ngay cả trước khi dùng /connect.
    setState({
      provider: config.provider ?? connected[0],
      model: config.model,
      skills: skillSet.skills,
      skillProblems: skillSet.problems,
      // Một bản mới hơn có thể đã đến trong lúc phần còn lại đang tải.
      catalog: currentCatalog() ?? catalog,
      connected,
      compactCap: config.compactWindow,
      compactPercent: clampPercent(config.autoCompactPercent),
      tips: config.ui?.tips !== false,
      askEffort: config.ui?.askEffort !== false,
      terminalNotify: config.ui?.terminalNotify !== false,
      pasteBurst: config.ui?.pasteBurst === true,
      scroll: scrollSetting(config.ui),
      autoCompactOff: config.autoCompact === "off",
      // Thiết lập thô: "Tự nén hội thoại" tắt là state.autoCompactOff, thứ mà timer tuân theo.
      idleCompactMinutes: idleCompactSettings({ idleCompact: config.idleCompact }).minutes,
      idleCompactMinTokens: idleCompactSettings({ idleCompact: config.idleCompact }).minTokens,
      autoAcknowledged: config.permissions?.autoAcknowledged === true,
      modelPrefs,
      deskKeywordOn: deskSettings(config).keyword,
      deskMode: deskSettings(config).alwaysOn,
      effortSettings: { effort: config.effort, efforts: config.efforts },
    })
    catalogSet = true
    if (catalogMissed) recountConnected()
    // Mức được lưu cho model mà session mở ra (cần catalog vừa được đặt ngay phía trên).
    setState("effort", rememberedEffort(state.provider, state.model))
    void announceUpdate(config)
    // Được đặt để mở ở ▸▸ auto mà chưa từng đồng ý (config hoặc /config): hỏi ngay bây giờ.
    if (config.permissions?.defaultMode === "auto" && !state.autoAcknowledged) setState("autoOptIn", { from: props.runtime.permissions.mode })
    attachSubagents(props.runtime)
    await reloadAgents(props.runtime)
    if (state.agentProblems.length > 0) {
      pushLine({ kind: "error", text: `${state.agentProblems.length} file subagent bị lỗi và không được nạp. Xem /agents.` })
    }
    if (config.subagents?.maxConcurrent) props.runtime.subagents.setMax(config.subagents.maxConcurrent)
    setState("agentSlots", props.runtime.subagents.limiter.stats())
    if (props.resume) await resumeFromArgs(props.runtime, props.resume)
    else await props.runtime.hooks.emit({ type: "session-start", sessionId: currentSession().id, source: "startup" })
    // Sau khi đã biết session: một session được resume giữ thư mục tạm của nó dù cũ đến đâu.
    void pruneOldScratch(props.runtime)
    if (skillSet.problems.length > 0) {
      pushLine({ kind: "error", text: `${skillSet.problems.length} skill bị lỗi và không được nạp. Xem /skills.` })
    }
    // Một config vẫn nêu tên memory cũ đã bị gỡ bỏ: được ghi lại thành notebook và báo một lần (spec 007).
    const moved = await migrateLegacyMemory(props.runtime.home).catch(() => undefined)
    if (moved) pushLine({ kind: "info", text: moved })
    // Sandbox của shell (#352): báo một lần lúc khởi động, cảnh báo khi nó không thể cô lập (Windows) hoặc không thể chạy.
    const sandboxLine = sandboxNotice(props.runtime.shellSandbox, props.runtime.shellSandbox ? probeSandbox() : undefined, { bypass: props.runtime.permissions.bypassAvailable })
    if (sandboxLine) pushLine({ kind: sandboxLine.level, text: sandboxLine.text })
    // Một notebook không mở được sẽ báo lý do ngay (chat vẫn hoạt động); điều đó cũng có trong /config và /memory.
    if (props.runtime.memory.id === "notebook") {
      for (const problem of props.runtime.memory.problems?.() ?? []) pushLine({ kind: "error", text: problem })
    }
  })

  /** Các MCP prompt dưới dạng lệnh `/server:prompt`, từ mọi server đã kết nối. */
  const promptCommands = createMemo<(CommandInfo & { server: string; prompt: string })[]>(() =>
    state.mcp.flatMap((s) =>
      s.state === "connected"
        ? s.prompts.map((p) => ({
            name: `${s.name}:${p.name}`,
            args: promptUsage(p.arguments) || undefined,
            argsRequired: p.arguments.some((a) => a.required),
            description: p.description?.split("\n")[0] ?? `Prompt của MCP server ${s.name}`,
            server: s.name,
            prompt: p.name,
          }))
        : [],
    ),
  )

  /** /<playbook>: yêu cầu model chạy playbook đó cho phần còn lại của dòng (một lựa chọn chủ động bật). */
  const playbookCommands: CommandInfo[] = PLAYBOOKS.map((p) => ({ name: p.meta.name, args: "<yêu cầu>", argsRequired: true, description: `Ultradesk: ${p.meta.description.split("\n")[0]}` }))
  const allCommands = createMemo<CommandInfo[]>(() => [...withPlaybooks(COMMANDS, playbookCommands), ...promptCommands()])

  /**
   * Danh sách "/", theo kiểu Claude Code: mở khi bản nháp là "/" + một tên lệnh (chưa có
   * dấu cách), được xếp hạng (khớp chính xác, tiền tố, chuỗi con, mô tả), và bị Esc đóng cho đến khi
   * bản nháp thay đổi.
   */
  const suggestions = createMemo(() => {
    const d = draft()
    if (!d.startsWith("/") || /\s/.test(d) || d === dismissedFor()) return []
    return rank(allCommands(), d.slice(1), (c) => c.name, (c) => c.description, (c) => c.aliases ?? [])
  })
  const commandItems = createMemo(() => suggestions().map((c) => commandItem(c, aliasMatched(c, draft().slice(1)))))
  const allCommandItems = createMemo(() => allCommands().map((c) => commandItem(c)))

  /**
   * Danh sách `@` (Claude Code, opencode): mở khi từ trước con trỏ bắt đầu bằng
   * `@`, các file và thư mục của workspace được xếp hạng theo phần phía sau, bị Esc đóng cho đến khi
   * bản nháp thay đổi.
   */
  const [cursor, setCursor] = createSignal(0)
  // Mọi thư mục gốc: các thư mục /add-dir cũng được đánh chỉ mục, theo đường dẫn tuyệt đối (#345).
  const fileIndex = new WorkspaceIndex(() => props.runtime.workspace.roots(), props.runtime.workspace.env())
  // Các đường dẫn trong transcript liên kết tới file của cùng các thư mục gốc (OSC 8).
  setLinkRoots(() => props.runtime.workspace.roots())
  const [indexed, setIndexed] = createSignal(0)
  const mention = createMemo(() => {
    const d = draft()
    if (d.startsWith("/") || d === dismissedFor()) return undefined
    const before = offsetSlice(d, 0, cursor())
    const m = /(^|\s)@("?)([^\s"]*)$/.exec(before)
    if (!m) return undefined
    return { query: m[3]!, start: offsetWidth(before) - offsetWidth(`@${m[2]}${m[3]}`), end: cursor() }
  })
  // Mở danh sách sẽ (dựng lại) một chỉ mục đã cũ ở nền; danh sách được điền khi việc đó kết thúc.
  createEffect(
    on(
      () => mention() !== undefined,
      (open) => {
        if (open) void fileIndex.refresh().then((rebuilt) => rebuilt && setIndexed((n) => n + 1))
      },
    ),
  )
  const fileMatches = createMemo(() => {
    const m = mention()
    indexed()
    return m ? matchPaths(fileIndex.current(), m.query, 50) : []
  })
  // Không có gì khớp: có thể file vừa được tạo cách đây một lúc. Tìm lại, mỗi truy vấn một lần và
  // nhiều nhất mỗi giây một lần (một "@FPT" không phải file thì không được quét lại thư mục ở mỗi phím).
  let missed: string | undefined
  createEffect(() => {
    const m = mention()
    if (!m || fileMatches().length > 0 || m.query === missed) return
    missed = m.query
    void fileIndex.refreshAfter(INDEX_MISS_MS).then((rebuilt) => rebuilt && setIndexed((n) => n + 1))
  })
  const fileItems = createMemo(() => fileMatches().map((p) => ({ label: `@${p.rel}`, description: p.dir ? "thư mục" : "" })))
  const fileNote = () => (props.runtime.workspace.fallbackReason ? `tìm trong ${props.runtime.workspace.primary} (mở OpenTrading ở ${props.runtime.workspace.fallbackReason})` : undefined)

  /**
   * Đặt đường dẫn được tô sáng vào chỗ của `@word`: một pill (một lần Backspace xóa nó). Tab
   * trên một thư mục sẽ mở nó thay vào đó (`@dir/`, danh sách tiếp tục bên trong nó), như trong opencode.
   */
  function pickFile(open: boolean) {
    const m = mention()
    const p = fileMatches()[selected()]
    if (!m || !p || !input) return
    input.setSelection(m.start, m.end)
    if (open && p.dir) {
      input.deleteSelection()
      input.insertText(`@${p.rel}`)
      return
    }
    parts.insert({ kind: "file", mention: mentionText(p.rel) })
  }

  /** Sau "/name " (có dấu cách): các đối số lệnh nhận, hiển thị ở chỗ của danh sách. */
  const argHint = createMemo(() => {
    const m = /^\/(\S+) $/.exec(draft())
    if (!m) return undefined
    const c = commandFor(m[1]!, allCommands())
    return c?.args ? c : undefined
  })

  /** `/mcp enable|disable|reconnect <name>` mà không cần mở panel (như trong Claude Code). */
  /** `/watchlist [tên]` mở panel; `new|add|rm|rename|del …` chỉnh sửa các danh sách cá nhân. */
  async function watchlistCommand(args: string) {
    const [sub = "", ...rest] = args.split(/\s+/).filter(Boolean)
    const home = props.runtime.home
    const usage = "Dùng: /watchlist new <tên> · add <tên> <mã…> · rm <tên> <mã…> · rename <tên> <tên mới> · del <tên>"
    try {
      switch (sub.toLowerCase()) {
        case "new":
          if (!rest[0]) return pushLine({ kind: "error", text: usage })
          return say(await watchlistOps.create(home, rest[0]), "success")
        case "add":
        case "rm":
          if (!rest[0] || rest.length < 2) return pushLine({ kind: "error", text: usage })
          return say(await (sub.toLowerCase() === "add" ? watchlistOps.add : watchlistOps.remove)(home, rest[0], rest.slice(1)), "success")
        case "rename":
          if (rest.length < 2) return pushLine({ kind: "error", text: usage })
          return say(await watchlistOps.rename(home, rest[0]!, rest[1]!), "success")
        case "del":
          if (!rest[0]) return pushLine({ kind: "error", text: usage })
          return say(await watchlistOps.delete(home, rest[0]), "success")
        default:
          focusWatchlist(sub || undefined)
          return setState("dialog", "watchlist")
      }
    } catch (error) {
      say(error instanceof Error ? error.message : String(error), "error")
    }
  }

  /** Cuộc hội thoại dưới dạng Markdown, hoặc undefined (kèm lý do được hiển thị) khi chưa có. */
  async function transcriptOrSay() {
    if (state.streaming) return void say("Đang trả lời; chờ xong rồi lưu hội thoại.", "warning")
    const transcript = await transcriptOfCurrent(props.runtime)
    if (!transcript) say("Chưa có lượt nào để lưu.")
    // Các lượt chưa được lưu bị thiếu trong những gì đọc lại được: báo điều đó cạnh kết quả.
    else if (transcript.unsaved) say(`${transcript.unsaved} Bản lưu thiếu phần đó.`, "warning", 8000)
    return transcript
  }

  /** `/save`: toàn bộ cuộc hội thoại vào clipboard, giống như chọn tất cả rồi sao chép. */
  async function saveCommand() {
    try {
      const transcript = await transcriptOrSay()
      if (!transcript) return
      const { text } = transcript
      const sent = writeClipboard(text, (t) => renderer.copyToClipboardOSC52(t), { maxOsc52: MAX_OSC52_CHARS, timeoutMs: 15_000 })
      const size = `${transcript.turns} lượt, ${[...text].length} ký tự`
      if (await sent.native) return say(`Đã copy toàn bộ hội thoại vào clipboard (${size}).`, "success")
      if (sent.osc52) return say(`Đã gửi hội thoại cho terminal copy (OSC52, ${size}); nếu dán không ra, dùng /export.`, "info", 8000)
      say("Không copy được vào clipboard. Dùng /export để lưu ra file.", "error")
    } catch (error) {
      say(`Không lưu được hội thoại: ${error instanceof Error ? error.message : String(error)}`, "error")
    }
  }

  /** `/export [đường dẫn] [--force]`: cuộc hội thoại dưới dạng một file Markdown. */
  async function exportCommand(args: string) {
    try {
      const transcript = await transcriptOrSay()
      if (!transcript) return
      const { file, overwrite } = resolveExportPath(args, { cwd: process.cwd(), id: transcript.id })
      await writeExport(file, transcript.text, { overwrite })
      pushLine({ kind: "info", text: `✓ Đã lưu hội thoại (${transcript.turns} lượt): ${file}` })
    } catch (error) {
      pushLine({ kind: "error", text: `Không xuất được hội thoại: ${error instanceof Error ? error.message : String(error)}` })
    }
  }

  /** `/add-dir [thư mục] [--luu]`: thêm một thư mục workspace cho session này (và giữ lại nó với --luu). */
  async function addDirCommand(args: string) {
    const workspace = props.runtime.workspace
    const keep = /(^|\s)--luu$/.test(args)
    const raw = args.replace(/(^|\s)--luu$/, "").trim()
    if (!raw) {
      return pushLine({
        kind: "info",
        text: `Workspace: ${workspace.roots().join(" · ")}${workspace.fallbackReason ? ` (mở ở ${workspace.fallbackReason} nên dùng thư mục riêng)` : ""}. Thêm thư mục: /add-dir <đường dẫn> [--luu]`,
      })
    }
    const added = workspace.add(raw)
    if ("error" in added) return say(added.error, "error")
    if (keep) {
      try {
        await saveConfig((config) => ({ workspace: { ...config.workspace, dirs: [...new Set([...(config.workspace?.dirs ?? []), added.dir])] } }))
      } catch (error) {
        return say(`Đã thêm ${added.dir} cho phiên này nhưng không lưu được cấu hình: ${error instanceof Error ? error.message : String(error)}`, "error")
      }
    }
    say(`Đã thêm ${added.dir} vào workspace${keep ? " (đã lưu cho các phiên sau)" : " cho phiên này (thêm --luu để giữ cho các phiên sau)"}.`, "success", 6000)
  }

  /** `/undo` liệt kê các thay đổi file của lượt chạy này; `/undo <n> [--force]` khôi phục thay đổi n. */
  async function undoCommand(args: string) {
    const history = props.runtime.history
    const m = args.match(/^(\d+)(\s+--force)?$/)
    if (!args.trim()) {
      const changes = history.list()
      if (changes.length === 0) return pushLine({ kind: "info", text: "Chưa có thay đổi file nào trong lần chạy này (chỉ write_file/edit_file mới hoàn tác được)." })
      const rows = changes.slice(0, 15).map((c) => `${c.n}. ${c.at.slice(11, 19)} ${c.tool} ${c.created ? "tạo" : "sửa"} ${c.path}${c.undone ? " (đã hoàn tác)" : ""}`)
      return pushLine({ kind: "info", text: ["Thay đổi file (mới nhất trước) — /undo <số> để hoàn tác:", ...rows].join("\n") })
    }
    if (!m) return pushLine({ kind: "error", text: "Dùng: /undo (xem danh sách) hoặc /undo <số> [--force]." })
    try {
      const result = await history.undo(Number(m[1]), !!m[2])
      if ("error" in result) return say(result.error, "error")
      props.runtime.files.forget(history.list().find((c) => c.n === Number(m[1]))!.path)
      say(result.ok, "success", 6000)
    } catch (error) {
      say(`Không hoàn tác được: ${error instanceof Error ? error.message : String(error)}`, "error")
    }
  }

  async function mcpCommand(args: string) {
    const [action, name] = args.split(/\s+/)
    const known = state.mcp.some((s) => s.name === name)
    if (!name || !known || !["enable", "disable", "reconnect"].includes(action ?? "")) {
      return pushLine({ kind: "error", text: "Dùng: /mcp enable|disable|reconnect <tên server> (hoặc /mcp để mở bảng quản lý)." })
    }
    try {
      if (action === "reconnect") await props.runtime.mcp.restart(name)
      else await props.runtime.mcp.setEnabled(name, action === "enable")
      const s = state.mcp.find((x) => x.name === name)
      say(`MCP "${name}": ${s ? STATUS[s.state].text : "?"}${s?.error ? ` — ${s.error}` : ""}`, s?.state === "failed" ? "error" : "success")
    } catch (error) {
      say(`/mcp ${action} ${name}: ${error instanceof Error ? error.message : String(error)}`, "error")
    }
  }

  /** Lấy một MCP prompt với các đối số đã gõ và gửi nó như tin nhắn của người dùng. */
  async function runPrompt(command: { server: string; prompt: string; name: string }, rawArgs: string) {
    const info = state.mcp.find((s) => s.name === command.server)?.prompts.find((p) => p.name === command.prompt)
    if (!info) return say(`Không còn prompt /${command.name}.`, "error")
    const parsed = parsePromptArgs(info.arguments, rawArgs)
    if ("error" in parsed) return say(`/${command.name}: ${parsed.error}`, "error")
    try {
      const text = await props.runtime.mcp.getPrompt(command.server, command.prompt, parsed.values)
      if (!text.trim()) return say(`Prompt /${command.name} không có nội dung.`, "error")
      // Những gì được gửi dưới tên người dùng được hiển thị đầy đủ như tin nhắn của họ.
      pushLine({ kind: "info", text: `Prompt /${command.name} của server ${command.server}:` })
      // Bộ phân loại (classifier) đọc những gì người dùng đã gõ là của họ và template của server là văn bản của harness.
      props.runtime.auto.log.turn(`/${command.name} ${rawArgs}`.trim())
      props.runtime.auto.log.markHarness(text)
      currentSession().noteHarness(text)
      void send(props.runtime, text)
    } catch (error) {
      say(`/${command.name}: ${error instanceof Error ? error.message : String(error)}`, "error")
    }
  }

  /** Các phím được gõ nhanh hơn bất kỳ ai có thể gõ: một lần dán không có bracketed paste (#353). */
  const burst = new PasteBurst()
  let heldEnter: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(heldEnter))

  /** Các pill trong prompt: `[Pasted text #1 +49 lines]`, `[Image #2]`, `@src/x.ts`. */
  const parts = new PromptParts(
    () => input,
    () => promptStyle(renderer.nativeScene).getStyleId("extmark.paste") ?? undefined,
    () => promptStyle(renderer.nativeScene).getStyleId("extmark.file") ?? undefined,
  )

  /** `ultradesk` được tô màu trong prompt khi từ khóa đang bật (config desk.keyword). */
  const keywordMark = new KeywordMark(
    () => input,
    () => promptStyle(renderer.nativeScene).getStyleId("extmark.desk") ?? undefined,
  )

  /**
   * Thay thế bản nháp; con trỏ đi tới cuối (hoặc đầu, đối với một mục được gọi lại bằng
   * ↑). `saved` biến các nhãn đã biết trở lại thành pill.
   */
  function setInput(value: string, cursor: "start" | "end" = "end", saved?: Omit<DraftSnapshot, "text">) {
    if (input) {
      input.setText(value)
      keywordMark.reset()
      parts.restore(saved)
      if (cursor === "start") input.gotoBufferHome()
      else input.gotoBufferEnd()
      setCursor(input.cursorOffset)
    }
    setDraft(value)
    keywordMark.update(value, state.deskKeywordOn)
    setSelected(0)
    if (value !== dismissedFor()) setDismissedFor(undefined)
  }
  /** Ghi nhớ những gì đang có trong ô nhập (cùng nội dung dán đằng sau các pill của nó) trước khi xóa nó. */
  function rememberDraft() {
    const snap = parts.snapshot()
    // Đối số của một lệnh notebook (một key được dán, một luận điểm riêng tư) không bao giờ được ghi vào file lịch sử.
    const notebook = notebookCommandOf(snap.text)
    if (notebook) return addHistory(`/${notebook}`)
    addHistory(snap.text, snap.pastes)
  }

  /** Ctrl+V / Alt+V, hoặc một lần dán rỗng (Windows Terminal khi chỉ sao chép một ảnh). */
  async function pasteImage() {
    flash("Đang đọc ảnh từ clipboard…", 15_000)
    const image = await readClipboardImage()
    if (!image) return flash(`Không có ảnh trong clipboard · ${process.platform === "win32" ? "alt+v" : "ctrl+v"} để dán ảnh`, 3000, "warning")
    attachImage(image)
  }
  function attachImage(image: PromptImage) {
    if (image.data.length > MAX_IMAGE_BASE64) return flash("Ảnh quá lớn để gửi (tối đa 5 MB)", 4000, "error")
    parts.insert({ kind: "image", ...image })
    flash("Đã đính ảnh", 1500, "success")
  }
  /** Một lần dán: một đường dẫn ảnh trở thành `[Image #N]`, một văn bản dài thành `[Pasted text #N +X lines]`. */
  function onPaste(text: string) {
    if (!input) return
    if (!text.trim()) return void pasteImage()
    const file = imagePath(text)
    if (file) {
      void readImageFile(file).then((image) => (image ? attachImage(image) : input?.insertText(text)))
      return
    }
    if (isLargePaste(text)) return void parts.insert({ kind: "text", text })
    input.insertText(text)
  }

  /** ↑/↓ qua các prompt trước đó (kể cả slash command), theo kiểu Claude Code. */
  const recall = new HistoryCursor()
  void loadHistory()
  function showRecalled(text: string, cursor: "start" | "end", saved: Omit<DraftSnapshot, "text"> | undefined = { pastes: pastesFor(text) }) {
    setInput(text, cursor, saved)
    // Một "/model" được gọi lại không được mở danh sách "/": lần ↑ tiếp theo sẽ di chuyển trong danh sách
    // thay vì lùi xa hơn.
    setDismissedFor(text)
  }
  /**
   * ↑ trước hết di chuyển lên một dòng; chỉ khi con trỏ không thể lên cao hơn nó mới gọi lại
   * prompt trước đó (con trỏ khi đó nằm ở đầu của nó, nên một lần ↑ nữa sẽ lùi xa hơn).
   */
  function historyKey(evt: KeyEvent, direction: "up" | "down") {
    if (!input || input.hasSelection()) return
    evt.preventDefault()
    // ↑ trên một prompt trống trước hết lấy lại các tin nhắn đang xếp hàng, để chỉnh sửa chúng.
    if (direction === "up" && !draft() && state.queue.length > 0) {
      const items = [...state.queue]
      setState("queue", [])
      return pullBack(items)
    }
    const before = input.cursorOffset
    if (direction === "up") input.moveCursorUp()
    else input.moveCursorDown()
    if (input.cursorOffset !== before) return
    const text = direction === "up" ? recall.up(input.plainText) : recall.down(input.plainText)
    if (text !== undefined) showRecalled(text, direction === "up" ? "start" : "end")
    // Đã qua mục mới nhất, ở dòng cuối của bản nháp: ↓ đi tiếp vào panel subagent.
    else if (direction === "down" && panelList().length > 0) setState("panelFocus", 0)
  }

  /**
   * Ctrl+G: viết prompt trong $EDITOR (mặc định là Notepad trên Windows). Nội dung dán hiện ra
   * đầy đủ; những phần không bị chỉnh sửa sẽ quay lại thành pill của chúng.
   */
  async function openEditor() {
    const snap = parts.snapshot()
    const result = await editInEditor(parts.expand().text, renderer)
    input?.focus()
    if ("error" in result) return flash(result.error, 6000, "error")
    if (result.returnedAtOnce) {
      return flash('Trình soạn thảo đóng ngay (Notepad có thể đã mở thành tab) · đặt biến EDITOR, ví dụ "code --wait"', 6000, "warning")
    }
    let text = result.text
    for (const [id, content] of Object.entries(snap.pastes ?? {})) {
      const at = text.indexOf(content)
      if (at >= 0) text = text.slice(0, at) + pasteLabel(Number(id), content) + text.slice(at + content.length)
    }
    setInput(text, "end", snap)
  }

  /** Các tin nhắn đang xếp hàng quay lại ô nhập (nối với nhau bằng xuống dòng), phía trước mọi bản nháp. */
  function pullBack(items: Queued[]) {
    const current = parts.snapshot()
    const all = [...items, ...(current.text.trim() ? [{ display: current.text, saved: current }] : [])]
    const saved = {
      pastes: Object.assign({}, ...all.map((i) => i.saved.pastes ?? {})),
      images: Object.assign({}, ...all.map((i) => i.saved.images ?? {})),
    }
    setInput(all.map((i) => i.display).join("\n"), "end", saved)
  }
  returnQueue = (items) => {
    pullBack(items)
    flash("Tin đang chờ đã được trả về ô nhập", 4000, "warning")
  }
  restoreInput = pullBack
  onCleanup(() => {
    returnQueue = undefined
    restoreInput = undefined
  })

  /** Ctrl+S: cất bản nháp sang một bên (hoặc lấy nó lại); nó cũng quay lại sau lần gửi tiếp theo. */
  let stash: DraftSnapshot | undefined
  function toggleStash() {
    if (draft().trim()) {
      stash = parts.snapshot()
      setInput("")
      flash("Đã cất bản nháp · ctrl+s để lấy lại", 3000, "success")
    } else if (stash !== undefined) {
      setInput(stash.text, "end", stash)
      stash = undefined
    }
  }
  function restoreStash() {
    if (stash === undefined || draft()) return
    setInput(stash.text, "end", stash)
    stash = undefined
  }

  /** Esc hai lần trên một bản nháp sẽ xóa nó (được lưu vào lịch sử trước, nên ↑ lấy lại được). */
  let escArmedAt = 0
  function escapeClear(evt: KeyEvent) {
    // Hai lần nhấn nhanh có thể đến trong một lần đọc ("\x1b\x1b", được parse thành alt+escape).
    if (evt.sequence === "\x1b\x1b" || Date.now() - escArmedAt <= EXIT_WINDOW_MS) {
      escArmedAt = 0
      rememberDraft()
      recall.reset()
      setInput("")
      return
    }
    escArmedAt = Date.now()
    flash("Esc lần nữa để xoá ô nhập", EXIT_WINDOW_MS)
  }

  /**
   * Ctrl+R: tìm các prompt trước đó trong lúc gõ; ô nhập hiển thị kết quả khớp mới nhất. Nhấn Ctrl+R
   * lần nữa để tới kết quả khớp cũ hơn, Enter gửi nó, Tab/Esc giữ nó trong ô nhập để chỉnh sửa,
   * Ctrl+C trả lại bản nháp.
   */
  const [search, setSearch] = createSignal<{ query: string; skip: number; original: DraftSnapshot }>()
  const searchMatches = createMemo(() => {
    const s = search()
    return s ? searchHistory(s.query) : []
  })
  function showSearch(next: { query: string; skip: number; original: DraftSnapshot }) {
    setSearch(next)
    const match = searchMatches()[next.skip]
    if (match !== undefined) showRecalled(match, "end")
  }
  function searchKey(evt: KeyEvent) {
    const s = search()!
    evt.preventDefault()
    const end = () => {
      setSearch(undefined)
      recall.reset()
    }
    if (evt.ctrl && evt.name === "c") {
      end()
      return setInput(s.original.text, "end", s.original)
    }
    if (evt.ctrl && evt.name === "r") {
      if (s.skip + 1 < searchMatches().length) showSearch({ ...s, skip: s.skip + 1 })
      return
    }
    if (evt.name === "return" || evt.name === "kpenter") {
      end()
      return submit()
    }
    if (evt.name === "backspace") {
      if (!s.query) {
        end()
        return setInput(s.original.text, "end", s.original)
      }
      return showSearch({ ...s, query: s.query.slice(0, -1), skip: 0 })
    }
    if (!evt.ctrl && !evt.meta && evt.sequence && evt.sequence.length >= 1 && evt.sequence.charCodeAt(0) >= 32 && evt.sequence !== "\x7f") {
      return showSearch({ ...s, query: s.query + evt.sequence, skip: 0 })
    }
    // Tab, Esc, phím mũi tên, bất kỳ phím nào khác: giữ kết quả khớp trong ô nhập và chỉnh sửa ở đó.
    end()
  }

  /**
   * Ctrl+C / Ctrl+D giống Claude Code: lần nhấn đầu làm việc hữu ích gần nhất và
   * báo "nhấn lần nữa để thoát"; lần nhấn thứ hai trong vòng 800 ms sẽ thoát. Ctrl+C khi có văn bản
   * được bôi đen thì sao chép nó thay vào đó. Ctrl+D chỉ có tác dụng trên prompt trống.
   */
  function onQuitKey(name: "c" | "d") {
    if (name === "c" && renderer.hasSelection && copySelection()) return
    const key = name === "c" ? "Ctrl+C" : "Ctrl+D"
    if (name === "d" && (draft() || owner() || state.dialog)) return
    if (state.exitArmed === key) return void exit()
    if (name === "c") {
      // Một yêu cầu chấp thuận hoặc câu hỏi tự trả lời Ctrl+C (giống Esc: từ chối / bỏ qua).
      if (owner()) {
        // được xử lý bởi hook bàn phím riêng của prompt
      } else if (state.dialog === "notebook-form" && state.notebookFormDirty) {
        // Một form notebook đã thay đổi sẽ hỏi trước, giống Esc: Ctrl+C cũng là phím sao chép của Windows, một luận điểm dài đã gõ
        // đến giờ không được mất chỉ vì một lần nhấn. Lần nhấn thứ hai trong khoảng thời gian đó vẫn thoát.
        setState("notebookFormAskLeave", true)
      } else if (state.dialog) closeDialog()
      else if (draft()) {
        // Bị xóa, không bị mất: ↑ lấy lại được (Codex, Claude Code).
        rememberDraft()
        recall.reset()
        setInput("")
      }
      else if (state.streaming) abort?.abort()
    }
    armExit(key)
  }

  /** Tab: đặt lệnh được tô sáng vào ô nhập ("/name ") mà không chạy nó; danh sách đóng lại. */
  function complete() {
    const c = suggestions()[selected()]
    if (c) setInput(`/${c.name} `)
  }

  /**
   * Enter. Khi danh sách "/" đang mở, nó chạy lệnh được tô sáng — hoặc, khi lệnh
   * không thể chạy mà không có đối số, điền "/name " và chờ (Claude Code). Nếu không, một
   * dòng "/…" là một lệnh (lệnh không biết được báo lỗi, không bao giờ gửi tới model) và
   * mọi thứ khác là một tin nhắn.
   */
  /** Enter trong prompt: những gì ô nhập hiển thị, với các pill được mở rộng. Khi danh sách `@` đang mở, nó chọn mục. */
  function submit() {
    if (fileMatches().length > 0) return pickFile(false)
    run(input?.plainText ?? draft(), parts.expand())
  }

  function run(value: string, expanded?: ExpandedPrompt) {
    const shown = value.trim()
    // Những gì model nhận được: văn bản dán được đặt trở lại vào chỗ của pill.
    // "/resume" chạy như "/sessions": một alias được viết lại trước khi bất cứ thứ gì đọc tên lệnh.
    const text = canonicalCommandLine((expanded?.text ?? value).trim())
    const images = expanded?.images ?? []
    const list = suggestions()
    const highlighted = list[selected()]
    recall.reset()
    if (highlighted && list.length > 0) {
      if (highlighted.argsRequired) return setInput(`/${highlighted.name} `)
      addHistory(`/${highlighted.name}`)
      setInput("")
      runCommand(highlighted.name.toLowerCase(), "")
      return restoreStash()
    }
    if (!text && images.length === 0) return setInput("")
    // Một lệnh notebook được nhận diện trước khi lịch sử được ghi: chỉ tên của nó được giữ ở đó.
    const notebook = notebookCommandOf(text)
    if (notebook) {
      addHistory(`/${notebook}`)
      const problem = openNotebookForm(props.runtime.memory, notebook, parseCommand(text)!.args)
      // Không được lưu ở đâu cả: giữ những gì đã gõ trong ô nhập để nó không bị mất.
      if (problem) return sayOff(problem)
      setInput("")
      return restoreStash()
    }
    // Mọi dòng đã gửi hoặc đã chạy đều được ghi nhớ cho ↑ — kể cả lỗi gõ trong tên lệnh, để sửa chúng.
    addHistory(shown, expanded?.pastes)
    const cmd = parseCommand(text)
    if (!cmd) {
      if (text.startsWith("/")) return setInput("") // Chỉ "/" hoặc "/ text": không có gì để chạy, không có gì để gửi
      const target = state.provider && state.model ? { provider: state.catalog[state.provider]!, model: state.model } : undefined
      if (images.length > 0 && target?.provider && !acceptsImageInput(target)) {
        // Giữ bản nháp: đổi model hoặc xóa ảnh, rồi gửi lại.
        return say(`Model ${state.model} không đọc được ảnh. Đổi model bằng /model, hoặc xoá ${images.length > 1 ? "các ảnh" : "ảnh"} khỏi ô nhập rồi gửi lại.`, "error")
      }
      const saved = expanded ? parts.snapshot() : {}
      setInput("")
      restoreStash()
      // Gõ trong lúc một câu trả lời đang stream: được gửi khi nó kết thúc (Claude Code), ↑ để chỉnh sửa.
      const desk = state.deskKeywordOn && hasDeskKeyword(shown) ? ("keyword" as const) : undefined
      if (state.streaming) return void setState("queue", (q) => [...q, { text, display: shown, images, saved, desk }])
      void send(props.runtime, { text, display: shown, images, desk, saved })
      return
    }
    const known = allCommands().some((c) => c.name.toLowerCase() === cmd.name)
    if (!known) {
      // Giữ những gì đã gõ để có thể sửa lại.
      const near = closestCommand(cmd.name, allCommands())
      return say(`Không có lệnh /${cmd.name}.${near ? ` Có phải /${near.name}?` : ""} Gõ /help để xem các lệnh.`, "error")
    }
    setInput("")
    runCommand(cmd.name, cmd.args)
    restoreStash()
  }

  /** Lý do một lệnh notebook không mở được, báo ngay; sau đó, đọc từ store, các ràng buộc vẫn còn áp dụng. */
  function sayOff(problem: string) {
    say(problem, "warning")
    void offWithConstraints(props.runtime.memory, props.runtime.constraints, problem).then((text) => {
      // Chỉ khi không có gì mới hơn đã thay thế tin nhắn trong lúc đó.
      if (text && state.notification?.text === problem) say(text, "warning")
    })
  }

  function runCommand(name: string, args: string) {
    const cmd = { name, args }
    const promptCmd = promptCommands().find((c) => c.name.toLowerCase() === cmd.name)
    if (promptCmd) {
      if (state.streaming) return say("Đang trả lời; chờ xong rồi chạy prompt.", "warning")
      return void runPrompt(promptCmd, cmd.args)
    }
    const playbook = PLAYBOOKS.find((p) => p.meta.name === cmd.name)
    if (playbook) {
      if (!cmd.args) return say(`Dùng: /${playbook.meta.name} <yêu cầu>`, "error")
      const text = `Run the ultradesk playbook ${playbook.meta.name} for the request below (call desk_run with arguments matching its schema): ${cmd.args}`
      // Transcript hiển thị phần đầu của một đối số dài được dán; model nhận toàn bộ.
      const outgoing = { text, display: `/${playbook.meta.name} ${truncate(cmd.args.replace(/\s+/g, " "), 200)}`, desk: "command" as const }
      if (state.streaming) return void setState("queue", (q) => [...q, { ...outgoing, images: [], saved: {} }])
      return void send(props.runtime, outgoing)
    }
    switch (cmd.name) {
      case "desk":
        return void deskCommand(cmd.args)
      case "effort":
        return void effortCommand(cmd.args)
      case "connect":
      case "model":
      case "skills":
      case "help":
      case "tools":
      case "context":
      case "sessions":
      case "permissions":
        // Các quy tắc chỉnh tay trong config.json có hiệu lực từ đây trở đi.
        void props.runtime.permissions.refreshRules()
        return setState("dialog", cmd.name)
      case "memory":
        // Một thẻ đang chờ được lưu sẽ đứng trước; nếu không thì là chính notebook.
        setState("memoryTab", pendingCards().length > 0 ? "cards" : "notebook")
        return setState("dialog", "memory")
      case "config":
      case "agents":
      case "tasks":
        return setState("dialog", cmd.name)
      case "nho":
      case "luandiem":
      case "baihoc":
      case "quyetdinh": {
        // Được chọn trong danh sách "/": ô nhập chỉ chứa tên, nên xóa nó không mất gì.
        const problem = openNotebookForm(props.runtime.memory, cmd.name, cmd.args)
        if (problem) sayOff(problem)
        return
      }
      case "profile":
        return void ensureProfile().then(({ file, created }) =>
          pushLine({
            kind: "info",
            text: created
              ? `Đã tạo hồ sơ nhà đầu tư mẫu: ${file}. Mở file để sửa; OpenTrading đọc lại ở mỗi lượt hỏi.`
              : `Hồ sơ nhà đầu tư: ${file}. Sửa file này; thay đổi có hiệu lực từ lượt hỏi tiếp theo.`,
          }),
        )
      case "skill":
        return cmd.args ? toggleSkill(cmd.args) : setState("dialog", "skills")
      case "mcp":
        return cmd.args ? void mcpCommand(cmd.args) : setState("dialog", "mcp")
      case "watchlist":
        return void watchlistCommand(cmd.args)
      case "new":
        return void clearTranscript(props.runtime)
      case "compact":
        if (state.streaming) return say("Đang trả lời; chờ xong rồi nén.", "warning")
        // Các tin nhắn gõ trong lúc nó chạy được xếp hàng: gửi chúng (hoặc trả lại chúng) sau đó.
        return void compact(props.runtime, "manual", cmd.args || undefined).then((ok) => afterTurn(props.runtime, ok))
      case "save":
        return void saveCommand()
      case "export":
        return void exportCommand(cmd.args)
      case "add-dir":
        return void addDirCommand(cmd.args)
      case "undo":
        return void undoCommand(cmd.args)
      case "scratch":
        return void scratchCommand(props.runtime, cmd.args).then((r) => (r.level === "error" ? say(r.text, "error") : pushLine({ kind: "info", text: r.text })))
      case "exit":
        return void exit()
      default:
        say(`Không có lệnh /${cmd.name}. Gõ /help để xem các lệnh.`, "error")
    }
  }

  /** /desk: các lượt chạy; on|off cho session; resume <run> chạy lại một lượt chạy bị cắt từ journal của nó. */
  /** Lưu effort của model hiện tại (undefined = auto) và báo những mức nó nhận. */
  async function setEffort(next: Effort | undefined) {
    const target = currentTarget()
    if (!target) return say("Chưa chọn model: /model trước, rồi đặt effort.", "warning", 3000)
    try {
      await saveEffortFor(target, next)
    } catch (error) {
      if (error instanceof UnsupportedEffort) return say(`Không đặt ${next}: ${error.message}`, "error")
      return say(`Không lưu được effort: ${error instanceof Error ? error.message : String(error)}`, "error")
    }
    say(`Effort ${effortText(state.effort, "auto")} cho ${target.model} · ${supportNote().text} · /effort`, "success", 3000)
  }

  /** /effort mở panel; /effort <level|auto> đặt ngay mức của model hiện tại (chỉ mức nó nhận). */
  async function effortCommand(args: string) {
    const wanted = args.trim().toLowerCase()
    if (!wanted) return setState("dialog", "effort")
    if (wanted !== "auto" && !isEffort(wanted)) return say(`Mức effort không hợp lệ: ${args.trim()}. Dùng auto, ${EFFORT_LEVELS.join(", ")}.`, "error")
    await setEffort(wanted === "auto" ? undefined : wanted)
  }

  /** ctrl+t: auto → từng mức mà model hiện tại nhận → auto. */
  async function cycleEffort() {
    const target = currentTarget()
    if (!target || supportedEfforts(target).length === 0) return say("Model này không có mức effort để đổi. /effort chỉnh effort của subagent và ultradesk.", "warning", 3000)
    await setEffort(stepEffort(state.effort, effortChoices(target), 1))
  }

  async function deskCommand(args: string) {
    const [sub, id] = args.split(/\s+/)
    if (!sub) return setState("dialog", "desk")
    if (sub === "on" || sub === "off") {
      setState("deskMode", sub === "on")
      return say(sub === "on" ? "Ultradesk bật cho cả phiên: yêu cầu nghiên cứu lớn có thể chạy playbook (vẫn duyệt trước khi chạy)" : "Đã tắt ultradesk cho phiên này", "success")
    }
    if (sub === "resume") {
      if (!id) return setState("dialog", "desk")
      try {
        await props.runtime.desk.resume(id)
        return say(`Đang chạy tiếp run ${id}`, "success")
      } catch (error) {
        return say(error instanceof Error ? error.message : String(error), "error")
      }
    }
    say("Dùng: /desk, /desk on, /desk off, /desk resume <run>", "error")
  }

  /** Lần nhấn x đầu tiên trên một dòng panel chỉ hỏi; lần nhấn x thứ hai trên cùng dòng trong khoảng thời gian đó sẽ dừng nó. */
  let stopArmed: { id: string; at: number } | undefined

  /**
   * Các phím khi một dòng panel được chọn: ↑↓ di chuyển (↑ ở dòng đầu tiên quay lại prompt),
   * enter mở agent trong /tasks, x hai lần (hoặc ctrl+x, như trong /tasks) dừng nó, esc quay lại;
   * bất kỳ phím nào khác quay lại prompt, ký tự đã gõ rơi vào đó. Việc dừng hỏi hai lần
   * vì một lần ↓ vô tình rồi một từ bắt đầu bằng "x" không được vứt bỏ công việc của một agent đang chạy.
   */
  function panelKey(evt: KeyEvent) {
    const list = panelList()
    const at = Math.min(state.panelFocus ?? 0, list.length - 1)
    const agent = list[at]
    const plain = !evt.ctrl && !evt.meta
    const stopKey = evt.name === "x" && !evt.meta
    if (!stopKey) stopArmed = undefined
    if (evt.name === "up" || evt.name === "down" || evt.name === "return" || evt.name === "escape" || stopKey) evt.preventDefault()
    if (evt.name === "up") return setState("panelFocus", at <= 0 ? undefined : at - 1)
    if (evt.name === "down") return setState("panelFocus", Math.min(list.length - 1, at + 1))
    if (evt.name === "escape") return setState("panelFocus", undefined)
    if (evt.name === "return") {
      if (!agent) return setState("panelFocus", undefined)
      if (isDeskRow(agent)) return setState({ panelFocus: undefined, deskFocus: agent.id, dialog: "desk" })
      return setState({ panelFocus: undefined, tasksFocus: agent.id, dialog: "tasks" })
    }
    if (stopKey) {
      if (!agent || (agent.status !== "running" && agent.status !== "queued")) return
      const name = `${agent.type} (${truncate(agent.description, 40)})`
      const confirmed = evt.ctrl || (stopArmed?.id === agent.id && Date.now() - stopArmed.at <= STOP_WINDOW_MS)
      if (!confirmed) {
        stopArmed = { id: agent.id, at: Date.now() }
        return flash(`Nhấn x lần nữa để dừng ${name}`, STOP_WINDOW_MS, "warning")
      }
      stopArmed = undefined
      if (isDeskRow(agent)) {
        if (props.runtime.desk.stop(agent.id)) say(`Đã dừng run ultradesk ${agent.id}`, "success")
        return
      }
      if (props.runtime.subagents.stop(agent.id)) say(`Đã dừng subagent ${name}`, "success")
      return
    }
    setState("panelFocus", undefined)
    if (plain && evt.sequence && evt.sequence.length === 1 && evt.sequence >= " ") {
      evt.preventDefault()
      input?.insertText(evt.sequence)
    }
  }

  // Nén khi rảnh: được kích hoạt sau mỗi lượt (và trên một session được resume) khi không có gì chạy.
  createEffect(() => syncIdleTimer(props.runtime))
  onCleanup(() => idleTimer.disarm())

  useKeyboard((evt) => {
    if (evt.eventType === "release") return
    // Văn bản mà một lần undo hoặc redo mang lại không bị quét; một lần undo sau khi quét cũng lấy lại phần bị cắt (#353).
    parts.undoing = undoKeyKind(evt) ?? false
    // Một Enter bị giữ lại như một phần của lần dán (bên dưới): một phím ngay sau nó nghĩa là nó là một lần xuống dòng.
    if (heldEnter !== undefined) {
      clearTimeout(heldEnter)
      heldEnter = undefined
      input?.newLine()
    }
    // Các phím gõ ra ký tự sẽ được đưa vào bộ phát hiện dán dồn dập (paste-burst) (#353).
    if (!evt.ctrl && !evt.meta && evt.sequence?.length === 1 && evt.sequence >= " ") burst.key()
    // Đang gõ phím thì không phải là vắng mặt.
    idleTimer.poke()
    if (search() && !owner() && !state.dialog) return searchKey(evt)
    if (evt.ctrl && (evt.name === "c" || evt.name === "d")) return onQuitKey(evt.name)
    if (evt.ctrl && evt.name === "o") return void setState("expandTools", (v) => !v)
    // ctrl+t: mức effort tiếp theo mà model nhận (← → trong /model của Claude Code, ở đây là một phím).
    if (evt.ctrl && evt.name === "t" && !owner() && !state.dialog) {
      evt.preventDefault()
      return void cycleEffort()
    }
    if (evt.name === "escape" && renderer.hasSelection) {
      evt.preventDefault()
      input?.clearSelection()
      return renderer.clearSelection()
    }
    if (owner() || state.dialog) return
    if (state.panelFocus !== undefined) return panelKey(evt)
    // Một terminal không có bracketed paste gõ ra một lần dán từng phím một (#353). Một Enter bên trong
    // đợt dồn dập như vậy chờ BURST_HOLD_MS: có thêm phím phía sau thì nó là xuống dòng (ở trên); không có, thì nó gửi,
    // nên các phím mà một app đang bận nhận cùng một lúc vẫn kết thúc bằng một lần gửi.
    const plainEnter = (evt.name === "return" || evt.name === "kpenter") && !evt.ctrl && !evt.meta && !evt.shift
    if (plainEnter && state.pasteBurst && input && !search() && suggestions().length === 0 && fileMatches().length === 0 && burst.enterIsPaste()) {
      evt.preventDefault()
      heldEnter = setTimeout(() => {
        heldEnter = undefined
        submit()
      }, BURST_HOLD_MS)
      return
    }
    // Phần chat cũng cuộn được từ bàn phím (opencode): PageUp/PageDown nửa màn hình,
    // Ctrl+Home/Ctrl+End tới đầu/cuối (Home/End thường vẫn thuộc về prompt).
    const move =
      evt.name === "pageup" ? "page-up" : evt.name === "pagedown" ? "page-down" : evt.ctrl && evt.name === "home" ? "top" : evt.ctrl && evt.name === "end" ? "bottom" : undefined
    if (move && scrollTranscript(move)) return evt.preventDefault()
    const n = suggestions().length
    // "?" trên một prompt trống: xem nhanh các phím (Claude Code). Gõ ở bất kỳ chỗ nào khác thì nó là văn bản.
    // Văn bản riêng của textarea: draft() theo sau nó một chút, nên gõ nhanh sẽ làm mất một dấu "?".
    if (evt.sequence === "?" && !evt.ctrl && !evt.meta && n === 0 && !(input?.plainText ?? draft())) {
      evt.preventDefault()
      return setState("dialog", "shortcuts")
    }
    // Esc đóng danh sách "/" hoặc "@" trước (nó vẫn đóng cho đến khi bản nháp thay đổi) và không bao giờ
    // đồng thời dừng câu trả lời đang chạy.
    if (evt.name === "escape" && (n > 0 || fileMatches().length > 0)) {
      evt.preventDefault()
      setDismissedFor(draft())
      return
    }
    if (evt.name === "escape" && state.streaming) return void abort?.abort()
    if (evt.name === "escape" && draft()) {
      evt.preventDefault()
      return escapeClear(evt)
    }
    if (evt.ctrl && evt.name === "r") {
      evt.preventDefault()
      return showSearch({ query: "", skip: 0, original: parts.snapshot() })
    }
    if (evt.ctrl && evt.name === "s") {
      evt.preventDefault()
      return toggleStash()
    }
    if (evt.ctrl && evt.name === "g") {
      evt.preventDefault()
      return void openEditor()
    }
    // Chế độ quyền: Shift+Tab, hoặc Alt+M ở nơi terminal không gửi Shift+Tab
    // (như trong Claude Code). Không áp dụng khi một prompt hoặc hộp thoại đang nắm phím (đã kiểm tra ở trên).
    if ((evt.name === "tab" && evt.shift) || (evt.meta && evt.name === "m")) {
      evt.preventDefault()
      const next = cycleMode(props.runtime.permissions.mode, { bypass: props.runtime.permissions.bypassAvailable })
      // Lần đầu tiên, auto chờ một lời đồng ý trong hộp thoại opt-in; cổng kiểm duyệt giữ nguyên mode của nó.
      if (next === "auto" && !state.autoAcknowledged) return void setState("autoOptIn", { from: props.runtime.permissions.mode })
      return props.runtime.permissions.setMode(next)
    }
    // Dán ảnh từ clipboard: Alt+V (Windows Terminal giữ Ctrl+V cho thao tác dán
    // văn bản của riêng nó, như trong Claude Code), hoặc Ctrl+V ở nơi terminal chuyển phím đó qua.
    if ((evt.meta || evt.ctrl) && evt.name === "v" && !evt.shift) {
      evt.preventDefault()
      return void pasteImage()
    }
    // Danh sách "@": ↑↓ chọn, Tab điền (mở một thư mục), Enter chọn mục (submit()).
    const k = fileMatches().length
    if (n === 0 && k > 0) {
      if (evt.name === "tab" && !evt.shift) {
        evt.preventDefault()
        return pickFile(true)
      }
      if (evt.name === "up" || (evt.ctrl && evt.name === "p")) {
        evt.preventDefault()
        return setSelected((i) => (i + k - 1) % k)
      }
      if (evt.name === "down" || (evt.ctrl && evt.name === "n")) {
        evt.preventDefault()
        return setSelected((i) => (i + 1) % k)
      }
    }
    // Khi danh sách đóng, Tab không làm gì đặc biệt (không tự điền) và các phím mũi tên đi
    // qua lịch sử prompt.
    if (n === 0) {
      const plain = !evt.ctrl && !evt.meta && !evt.shift
      // "\" rồi Enter: một dòng mới, cho các terminal gửi Shift+Enter thành Enter (Claude Code).
      if (plain && evt.name === "return" && input) {
        const at = input.cursorOffset
        if (at > 0 && input.getTextRange(at - 1, at) === "\\") {
          evt.preventDefault()
          input.deleteCharBackward()
          input.newLine()
        }
        return
      }
      if ((plain && evt.name === "up") || (evt.ctrl && evt.name === "p")) return historyKey(evt, "up")
      if ((plain && evt.name === "down") || (evt.ctrl && evt.name === "n")) return historyKey(evt, "down")
      return
    }
    if (evt.name === "tab") {
      evt.preventDefault()
      complete()
    } else if (evt.name === "up" || (evt.ctrl && evt.name === "p")) {
      evt.preventDefault()
      setSelected((i) => (i + n - 1) % n)
    } else if (evt.name === "down" || (evt.ctrl && evt.name === "n")) {
      evt.preventDefault()
      setSelected((i) => (i + 1) % n)
    }
  })

  return (
    <box width={dims().width} height={dims().height} backgroundColor={color.bg}>
      <Background quiet={state.lines.length > 0} />
      <box position="absolute" left={0} top={0} width="100%" height="100%" zIndex={1} flexDirection="column">
        {/* Các panel cao bên dưới (/mcp, yêu cầu chấp thuận) làm co vùng này; cắt bớt nó thay vì để
            flexbox ép các dòng chồng lên nhau. */}
        <box flexGrow={1} flexShrink={1} minHeight={0} overflow="hidden" flexDirection="column">
          <Show when={state.lines.length > 0} fallback={<Show when={!state.dialog}>{<Home workspace={props.runtime.workspace.primary} fallback={props.runtime.workspace.fallbackReason} />}</Show>}>
            <Transcript />
          </Show>
        </box>

        <Show when={state.activity && !owner() && !state.dialog}>
          <ActivityRow tips={state.tips} />
        </Show>
        <Show when={!owner() && !state.dialog}>
          <TodoPanel />
        </Show>
        <Show when={suggestions().length > 0 && !owner() && !state.dialog}>
          <Suggestions items={commandItems()} all={allCommandItems()} selected={selected()} />
        </Show>
        <Show when={suggestions().length === 0 && fileItems().length > 0 && !owner() && !state.dialog}>
          <Suggestions items={fileItems()} all={fileItems()} selected={selected()} noun="mục" note={fileNote()} hint="↑↓ chọn · enter gắn file · tab điền (mở thư mục) · esc đóng" />
        </Show>
        <Show when={!owner() && !state.dialog && search()}>
          {(s) => (
            <box marginLeft={2} marginRight={2} paddingLeft={1} flexShrink={0} backgroundColor={color.bg}>
              <text fg={color.tx2} wrapMode="none">
                {`${searchMatches().length > 0 ? "tìm trong lịch sử" : "không thấy prompt nào khớp"}: ${s().query}`}
                <span style={{ fg: color.tx3 }}>{"   ctrl+r cũ hơn · enter gửi · tab/esc sửa · ctrl+c huỷ"}</span>
              </text>
            </box>
          )}
        </Show>
        {/* Các tin nhắn đang chờ câu trả lời kết thúc (Claude Code hiển thị chúng phía trên prompt). */}
        <Show when={!owner() && !state.dialog && state.queue.length > 0}>
          <box marginLeft={2} marginRight={2} paddingLeft={1} flexShrink={0} flexDirection="column" backgroundColor={color.bg}>
            <For each={state.queue}>
              {(item) => (
                <text fg={color.tx3} wrapMode="none">
                  {`(chờ) ${truncate(item.display.split("\n")[0] ?? "", Math.max(10, dims().width - 30))}`}
                </text>
              )}
            </For>
            <text fg={color.tx3} wrapMode="none">
              {"  gửi khi câu trả lời xong · ↑ để sửa"}
            </text>
          </box>
        </Show>
        <Show when={!owner() && !state.dialog && suggestions().length === 0 && argHint()}>
          {(c) => <ArgumentHint command={c()} />}
        </Show>

        {/* Prompt chấp thuận và /mcp chiếm chỗ của ô nhập; ô nhập bị ẩn, không bị
            unmount, nên một tin nhắn gõ dở vẫn còn. */}
        {/* Có gắn khóa: một request mới bắt đầu với lựa chọn mới và không còn ghi chú sót lại. */}
        <Show when={state.approval} keyed>
          {(request) => <ApprovalPrompt gate={props.runtime.permissions} request={request} subagents={props.runtime.subagents} />}
        </Show>
        {/* Hộp opt-in ▸▸ auto nhường chỗ cho một yêu cầu chấp thuận hoặc một câu hỏi (nó được hỏi lại sau). */}
        {/* Được hỏi một lần lúc khởi động, trước hộp opt-in ▸▸ auto; chờ phía sau các yêu cầu chấp thuận và câu hỏi. */}
        {/* --yolo hỏi trước mọi thứ khác lúc khởi động; cho đến lúc đó cổng kiểm duyệt giữ nguyên mode của nó. */}
        <Show when={state.yoloWarning}>
          <YoloWarningDialog gate={props.runtime.permissions} />
        </Show>
        <Show when={state.folderTrust && !state.yoloWarning && !state.approval && !state.question}>
          <FolderTrustDialog runtime={props.runtime} />
        </Show>
        <Show when={state.autoOptIn && !state.yoloWarning && !state.approval && !state.question && !state.folderTrust}>
          <AutoOptInDialog gate={props.runtime.permissions} />
        </Show>
        {/* Thẻ chấp thuận của một lượt chạy desk chờ phía sau các yêu cầu chấp thuận tool và câu hỏi. */}
        <Show when={!state.approval && !state.question ? state.deskApproval : undefined} keyed>
          {(request) => <DeskApprovalCard request={request} approvals={props.runtime.deskApprovals} />}
        </Show>
        {/* Thẻ của một lượt bị giữ chờ phía sau các yêu cầu chấp thuận tool và câu hỏi. */}
        <Show when={!state.approval && !state.question ? state.turnHold : undefined} keyed>
          {(card) => <HoldCard card={card} />}
        </Show>
        {/* Một câu hỏi vẫn được mount (giữ các câu trả lời) trong khi một yêu cầu chấp thuận che nó. */}
        <Show when={state.question} keyed>
          {(request) => (
            <box visible={!state.approval} flexShrink={0} flexDirection="column">
              <AskPrompt broker={props.runtime.questions} request={request} />
            </box>
          )}
        </Show>
        {/* Mọi hộp thoại là một pane gắn ở đây, thay cho prompt (theo kiểu Claude Code). Nó
            vẫn được mount — bị ẩn và không nhận phím — khi một prompt che nó, nên một phím đã gõ,
            một token đã dán hoặc một lần đăng nhập OAuth đang diễn ra vẫn còn nguyên. */}
        <box visible={!owner()} flexShrink={0} flexDirection="column">
          <Switch>
            <Match when={state.dialog === "mcp"}>
              <McpPanel mcp={props.runtime.mcp} cwd={props.runtime.mcp.cwd} />
            </Match>
            <Match when={state.dialog === "connect"}>
              <ConnectDialog />
            </Match>
            <Match when={state.dialog === "model"}>
              <ModelDialog />
            </Match>
            <Match when={state.dialog === "skills"}>
              <SkillsDialog />
            </Match>
            <Match when={state.dialog === "agents"}>
              <AgentsDialog runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "tasks"}>
              <TasksDialog runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "watchlist"}>
              <WatchlistDialog runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "help"}>
              <HelpDialog onRun={(command) => run(command)} />
            </Match>
            <Match when={state.dialog === "tools"}>
              <ToolsDialog registry={props.runtime.registry} runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "context"}>
              <ContextDialog runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "sessions"}>
              <SessionsDialog runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "config"}>
              <ConfigDialog runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "permissions"}>
              <PermissionsDialog mode={props.runtime.permissions.mode} workspace={props.runtime.workspace} auto={props.runtime.auto} onChanged={() => props.runtime.permissions.refreshRules()} />
            </Match>
            <Match when={state.dialog === "shortcuts"}>
              <ShortcutsPane onType={(text) => input?.insertText(text)} />
            </Match>
            <Match when={state.dialog === "desk"}>
              <DeskDialog runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "effort"}>
              <EffortDialog />
            </Match>
            <Match when={state.dialog === "memory"}>
              <MemoryDialog runtime={props.runtime} />
            </Match>
            <Match when={state.dialog === "notebook-form"}>
              <NotebookFormDialog memory={props.runtime.memory} />
            </Match>
          </Switch>
        </box>

        <PromptInput
          ref={(r) => (input = r)}
          visible={!owner() && !state.dialog}
          focused={!state.dialog && !owner() && state.panelFocus === undefined}
          busy={state.streaming}
          placeholder={
            state.streaming ? "đang trả lời… esc để dừng · enter để xếp hàng tin tiếp" : "Hỏi về thị trường, hoặc gõ / để xem lệnh · ↑ lịch sử · ctrl+j xuống dòng"
          }
          onChange={(v) => {
            // Một pill bị cắt một phần (Ctrl+W, một vùng chọn) sẽ bị xóa toàn bộ (#353); thay đổi do chính lần quét tạo ra quay lại đây.
            if (parts.sweep() > 0) v = input?.plainText ?? v
            if (input) setCursor(input.cursorOffset)
            if (v === draft()) return
            setDraft(v)
            keywordMark.update(v, state.deskKeywordOn)
            setSelected(0)
            // Một danh sách đã bị đóng chỉ giữ trạng thái đóng cho đến khi bản nháp thay đổi.
            if (v !== dismissedFor()) setDismissedFor(undefined)
          }}
          onCursor={(at) => {
            if (at === cursor()) return
            setCursor(at)
            setSelected(0)
          }}
          onSubmit={submit}
          onPaste={onPaste}
        />

        <ModeLine
          hint={
            owner() || state.dialog
              ? undefined
              : state.panelFocus !== undefined
                ? "↑↓ chọn · enter xem · x ×2 dừng · esc về ô nhập"
                : state.streaming
                  ? "esc dừng"
                  : draft()
                    ? state.deskKeywordOn && hasDeskKeyword(draft())
                      ? "ultradesk: yêu cầu này được chạy playbook"
                      : undefined
                    : "? phím tắt · / lệnh"
          }
        />
        <Show when={!owner() && !state.dialog}>
          <AgentPanel />
        </Show>
        <StatusBar />
      </box>
      <Toasts />

    </box>
  )
}

const BRAND = " ▲ OpenTrading "
/** Thanh trạng thái cảnh báo khi gần đến mức này (tỉ lệ so với ngưỡng) của việc nén tự động. */
const CONTEXT_WARN_LEFT = 0.15

const backgroundRunning = () =>
  Object.values(state.agents).filter((a) => a.background && (a.status === "running" || a.status === "queued")).length

/**
 * Dòng dưới cùng: ai trả lời (provider · model), MCP, skill ở bên trái; một cảnh báo
 * context ở bên phải khi sắp nén. Mode, gợi ý và thông báo nằm trên
 * dòng dưới prompt (mode-line.tsx).
 */
function StatusBar() {
  const target = () => ` ${state.provider ? `${providerName(state.provider)} · ${state.model ?? "chưa chọn model"}` : "chưa kết nối"} `
  /** "◐ medium": mức được lưu cho model hiện tại, đúng như khi được gửi đi. */
  const effort = () => {
    const t = currentTarget()
    const sent = t ? effectiveEffort(t, state.effort) : undefined
    return sent ? `${EFFORT_SYMBOL[sent]} ${sent} ` : undefined
  }
  const ready = () => state.mcp.filter((s) => s.state === "connected").length
  const attention = () => state.mcp.some((s) => s.state === "failed" || s.state === "untrusted")
  /**
   * Luôn luôn: context đã dùng so với cửa sổ của model (opencode, Codex). Gần ngưỡng,
   * phần còn trống trước khi nén tự động tính theo tỉ lệ so với ngưỡng (TokenWarning của
   * Claude Code); khi không có gì sẽ tự nén, một chỉ dẫn tới /compact.
   */
  const ctx = (): { text: string; fg: string } | undefined => {
    const limits = contextLimits()
    if (!limits) return undefined
    const tokens = state.contextTokens
    if (tokens === undefined) return { text: ` ctx –/${fmtTokens(limits.window)} `, fg: color.tx3 }
    const head = `ctx ${Math.round(Math.min(1, tokens / limits.window) * 100)}% · ${fmtTokens(tokens)}/${fmtTokens(limits.window)}`
    const left = (limits.threshold - tokens) / limits.threshold
    if (left > CONTEXT_WARN_LEFT) return { text: ` ${head} `, fg: color.tx3 }
    // Không có gì sẽ tự nén: đã tắt, đã bỏ cuộc sau các lần thất bại, đang giữ cho đến khi
    // context tăng lên, hoặc đã vượt qua ngưỡng. Khi đó chỉ /compact giúp được.
    const manual = state.autoCompactOff || state.compactFailures >= MAX_AUTO_FAILURES || state.compactFloor !== undefined || left <= 0
    if (manual) return { text: ` ${head} · /compact `, fg: color.giam }
    return { text: ` ${head} · còn ${Math.round(left * 100)}% tới tự nén `, fg: left <= 0.05 ? color.tham : color.tx2 }
  }
  return (
    <box flexDirection="row" height={1} flexShrink={0} backgroundColor={color.panel2} paddingLeft={2} paddingRight={2}>
      <text fg={color.bg} bg={color.tang} flexShrink={0} selectable={false}>
        {BRAND}
      </text>
      <text fg={color.tx2} flexShrink={1} wrapMode="none" selectable={false}>
        {target()}
      </text>
      <Show when={effort()}>
        <text fg={color.tran} flexShrink={0} wrapMode="none" selectable={false}>
          {effort()}
        </text>
      </Show>
      <Show when={state.mcp.length > 0}>
        <text fg={attention() ? color.tham : color.san} flexShrink={0} selectable={false}>
          {` MCP ${ready()}/${state.mcp.length} `}
        </text>
      </Show>
      <Show when={state.activeSkills.length > 0}>
        <text fg={color.tran} flexShrink={1} wrapMode="none" selectable={false}>
          {` ✦ ${truncate(state.activeSkills.join(", "), 30)}`}
        </text>
      </Show>
      <box flexGrow={1} />
      <Show when={ctx()}>
        {(c) => (
          <text fg={c().fg} flexShrink={0} selectable={false}>
            {c().text}
          </text>
        )}
      </Show>
    </box>
  )
}
