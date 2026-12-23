import type { Card, CardOutcome, CardState } from "../core/memory/cards/types"
import type { ModelMessage } from "ai"
import { contextLimits as limitsOf, DEFAULT_COMPACT_PERCENT, type ContextLimits } from "../core/compact"
import type { RequestCache, TurnCache } from "./cache-usage"
import { IDLE_COMPACT_MIN_TOKENS, IDLE_COMPACT_MINUTES } from "../core/idle-compact"
import type { Todo } from "../core/tools/todos"
import type { ChartData } from "../core/tools/chart/data"
import { createStore } from "solid-js/store"
import type { Catalog } from "../core/catalog"
import type { McpServerStatus } from "../core/mcp/manager"
import type { AskRequest } from "../core/ask"
import type { PermissionMode } from "../core/permission/mode"
import type { ApprovalRequest } from "../core/permission"
import type { ProviderId } from "../core/providers"
import type { ClockSnapshot } from "../core/prompt/market-clock"
import type { Skill, SkillProblem } from "../core/skills/schema"
import type { PromptImage } from "./prompt/image"
import type { DraftSnapshot } from "./prompt/parts"
import type { SubagentView } from "../core/subagents/types"
import type { AgentDefinition, AgentProblem } from "../core/agents/schema"
import type { ShownNotice } from "./notify"
import type { ModelPrefs } from "../core/model-prefs"
import type { ProjectExtras } from "../core/folder-trust"
import { DEFAULT_SCROLL_SPEED } from "./scroll"
import type { AttachedFile } from "../core/mentions"
import type { DeskApprovalRequest } from "../core/desk/approval"
import type { DeskRunView } from "../core/desk/types"
import type { Effort, SavedEfforts } from "../core/effort"
import type { DeskOptIn } from "../core/desk/keyword"
import type { ThinkingView, ToolCallsView } from "./transcript-view"

export type ToolStatus = "running" | "ok" | "error"

export type Line =
  /** `files`: what the user @-attached, one "⎿ Đã đọc …" line each. */
  | { kind: "user"; text: string; files?: AttachedFile[] }
  | { kind: "assistant"; text: string; done: boolean }
  /** The model's reasoning. `startedAt`/`ms` are missing on a resumed session: the file keeps no times. */
  | { kind: "reasoning"; text: string; done: boolean; startedAt?: number; ms?: number }
  | {
      kind: "tool"
      callId: string
      name: string
      label: string
      status: ToolStatus
      output?: string
      durationMs?: number
      /** The user's answer to the approval prompt, shown under the call ("✓ Đã cho phép …"). */
      decision?: string
      /** Model request that made the call; parallel subagents of one step render as one block. */
      step?: number
    }
  | { kind: "info"; text: string }
  /** A coloured chart the TUI paints itself (chart_render carried structured data). */
  | { kind: "chart"; data: ChartData }
  /** History was compacted here. `summary` is absent when only old tool results were pruned. */
  | { kind: "compact"; summary?: string; before?: number; after?: number; pruned?: number }
  | { kind: "error"; text: string }
  /** Something to act on, not a failure (the temp folder grew past its size). */
  | { kind: "warning"; text: string }
  /** A background subagent finished; its result went (or goes) to the model as a notification. */
  | { kind: "agent-notice"; agentId: string; text: string; status: string }
  /** "✻ Xong sau 1m 23s": a long turn finished (`background` subagents still running). */
  | { kind: "done"; ms: number; background?: number; unanswered?: boolean }
  /** A suggestion card under the answer it came with (spec 007); nothing is stored until a form saves it. */
  | { kind: "card"; card: Card; state: CardState; saved?: CardOutcome["saved"] }

/** The turn (or compaction) being worked on, for the row above the prompt (activity.tsx). */
export interface Activity {
  startedAt: number
  /** Time the turn spent waiting for the user (approval, question): not counted. */
  pausedMs: number
  /** Set while a prompt waits for the user. */
  pausedAt?: number
  /** Output tokens the provider billed for the finished steps. */
  billedOut: number
  /** Output tokens of the step streaming now, estimated (chars / 4). */
  streamedOut: number
  /** Last sign of life: a delta, a tool event, streamed reasoning. */
  lastProgressAt: number
  /** Tool calls started and not yet ended, by call id: their tool names (the row names the first). */
  tools: Record<string, string>
  /** What the model was last seen doing, cleared at each tool event or finished step: no stale claim. */
  phase?: "reasoning" | "writing"
  /** A compaction, not a turn. */
  compacting?: boolean
  tip?: string
  /** A model request waiting to be retried; `until` is when it goes out again. */
  retry?: { attempt: number; max: number; until: number; label: string }
}

/**
 * A message typed while an answer was streaming, sent once it ends (Claude Code). `display`
 * is what the box showed; `saved` turns its pills back on if it returns to the box.
 */
export type Queued = { text: string; display: string; images: PromptImage[]; saved: Omit<DraftSnapshot, "text">; desk?: DeskOptIn }

/** What the user may do with a turn held before sending (memory/binding: a source failed to read). */
export type HoldChoice = "retry" | "waive" | "cancel"
/** The card of a held turn: why, the run-anyway button's label, and where the answer goes. */
export interface TurnHoldCard {
  text: string
  waive: string
  choose(choice: HoldChoice): void
}

export type DialogName = "connect" | "model" | "skills" | "help" | "mcp" | "tools" | "context" | "sessions" | "memory" | "config" | "agents" | "tasks" | "watchlist" | "permissions" | "shortcuts" | "desk" | "effort" | "notebook-form"

/** A form opened from a suggestion card (spec 007): saving marks the card, and the user's words are shown. */
export interface FormCard {
  id: string
  quote?: string
}

/** Which notebook form is open, and for what: a notebook command's arguments, or an entry picked in /memory. */
export type NotebookFormRequest =
  | { group: "constraint"; text?: string; edit?: { id: number }; kind?: "constraint" | "style"; fromLesson?: boolean; card?: FormCard }
  | { group: "thesis"; alias?: string }
  | { group: "lesson"; title?: string; summary?: string; edit?: { id: number }; card?: FormCard }
  | { group: "decision"; alias?: string }
  | { group: "export" }

export const [state, setState] = createStore({
  lines: [] as Line[],
  /** What the model sees next turn, including tool calls and results. */
  history: [] as ModelMessage[],
  streaming: false,
  provider: undefined as ProviderId | undefined,
  model: undefined as string | undefined,
  catalog: {} as Catalog,
  /** Providers that have a stored key or env var. */
  connected: [] as ProviderId[],
  /** Favourite and recent models (~/.opentrading/model.json). */
  modelPrefs: { favorite: [], recent: [] } as ModelPrefs,
  /** Pre-filled filter for the next /model dialog (e.g. right after /connect). */
  modelFilter: "",
  skills: [] as Skill[],
  skillProblems: [] as SkillProblem[],
  /** Skills pinned for the session with /skill <name>. */
  activeSkills: [] as string[],
  /** Market-clock snapshot last sent to the model; undefined → send on the next turn. */
  clock: undefined as ClockSnapshot | undefined,
  mcp: [] as McpServerStatus[],
  /** Show full tool output instead of the first lines (ctrl+o). */
  expandTools: false,
  dialog: undefined as DialogName | undefined,
  notebookForm: undefined as NotebookFormRequest | undefined,
  /** The notebook form was opened from /memory: closing or saving it goes back there, on the same tab. */
  notebookFormBack: false,
  /** The /memory tab shown; set when /memory opens (Gợi ý when a card waits), kept while a form opened from it is up. */
  memoryTab: "notebook" as MemoryTab,
  /** The open notebook form differs from what it opened with: Ctrl+C asks before dropping it. */
  notebookFormDirty: false,
  /** Set by Ctrl+C on a changed notebook form (instead of closing it); the form asks, then clears it. */
  notebookFormAskLeave: false,
  /** Tool call waiting for the user's yes/no (head of the permission queue). */
  approval: undefined as ApprovalRequest | undefined,
  /** The footer notification showing now (see notify.ts); the rest wait in its queue. */
  notification: undefined as ShownNotice | undefined,
  /** Warning/error cards in the top-right corner, newest first. */
  toasts: [] as ShownNotice[],
  /** Set after one Ctrl+C / Ctrl+D: a second press within the window exits. */
  exitArmed: undefined as "Ctrl+C" | "Ctrl+D" | undefined,
  exiting: false,
  /** Questions from the model waiting for the user (ask_user). */
  question: undefined as AskRequest | undefined,
  /** todo_write accepted during the running turn; undefined → derive from history. */
  liveTodos: undefined as Todo[] | undefined,
  /** Context size after the last turn (provider usage, else estimated); undefined = unknown. */
  contextTokens: undefined as number | undefined,
  /** `contextTokens` is an estimate (chars/4, scaled after a compaction), not the provider's count. */
  contextEstimated: false,
  /** Size right after a compaction that stayed above the threshold: wait for growth past it. */
  compactFloor: undefined as number | undefined,
  /** Consecutive failed automatic compactions in this session. */
  compactFailures: 0,
  /** The main agent's last request: its prompt-cache split (cache-usage.ts); undefined = none since the prefix last changed. */
  lastRequest: undefined as RequestCache | undefined,
  /** Every request of the main agent's last turn, summed. */
  lastTurnCache: undefined as TurnCache | undefined,
  compacting: false,
  /** Messages waiting for the running answer to finish. */
  queue: [] as Queued[],
  /** Config `compactWindow`: cap on the model's window; undefined = the model's whole window. */
  compactCap: undefined as number | undefined,
  /** Config `autoCompactPercent`: compact at this share of (window − reserve). */
  compactPercent: DEFAULT_COMPACT_PERCENT,
  /** Config `idleCompact` (idle-compact.ts): summarize a big conversation after this many idle minutes (0 = off). */
  idleCompactMinutes: IDLE_COMPACT_MINUTES as number,
  idleCompactMinTokens: IDLE_COMPACT_MIN_TOKENS as number,
  /** Subagents of this session by id (live progress from the SubagentManager). */
  agents: {} as Record<string, SubagentView>,
  /** The row of the subagent panel that has the keyboard (↓ from the prompt); undefined = the prompt. */
  panelFocus: undefined as number | undefined,
  /** Subagent /tasks opens on (enter on a panel row). */
  tasksFocus: undefined as string | undefined,
  /** Subagent slots: running, waiting for a slot, limit (config subagents.maxConcurrent). */
  agentSlots: { running: 0, waiting: 0, max: 10 },
  /** What is being worked on now; undefined when idle. */
  activity: undefined as Activity | undefined,
  /** Config `ui.tips`: a tip under the working row once a turn runs long. */
  tips: true,
  /** Config `ui.thinking`: how the model's reasoning shows in the chat. */
  thinking: "collapsed" as ThinkingView,
  /** Config `ui.toolCalls`: a row per tool call, or one line per run of them. */
  toolCalls: "full" as ToolCallsView,
  /** Config `ui.askEffort`: /model asks for the effort after a model that has levels. */
  askEffort: true,
  /** Config `ui.terminalNotify`: notifications and the tab progress ring (attention.ts). */
  terminalNotify: true,
  /** Config `ui.pasteBurst`: an Enter inside keys typed faster than anyone types adds a line (prompt/burst.ts). */
  pasteBurst: false,
  /** Config `ui.scrollSpeed` / `ui.scrollAcceleration`: transcript rows per wheel notch. */
  scroll: { speed: DEFAULT_SCROLL_SPEED, accelerate: false },
  /** Config `autoCompact: "off"`: the status bar warns when the context runs low. */
  autoCompactOff: false,
  /** Every approval request waiting (the head is `approval`). */
  approvals: [] as ApprovalRequest[],
  /** ‖ read-only / ▸ ask (Shift+Tab); mirrors PermissionGate.mode. */
  permissionMode: "read-only" as PermissionMode,
  /** The ▸▸ auto opt-in dialog is open; `from` is the mode kept if the user says no. */
  autoOptIn: undefined as { from: PermissionMode } | undefined,
  /** Started with --yolo and not yet accepted: the red warning owns the keys (dialogs/yolo-warning). */
  yoloWarning: false,
  /** The folder has its own skills/agents and is not trusted yet: the trust dialog is open. */
  folderTrust: undefined as ProjectExtras | undefined,
  /** The folder's own skills/agents (.opentrading/) load; false until its folder is trusted. */
  projectAllowed: true,
  /** The user chose not to trust the folder this run: what was left out (/skills, /agents say so). */
  projectSkipped: undefined as ProjectExtras | undefined,
  /** The user said yes to ▸▸ auto once (config permissions.autoAcknowledged). */
  autoAcknowledged: false,
  /** ▸▸ auto's classifier paused after a quota error, until this time (ms). */
  autoPausedUntil: undefined as number | undefined,
  /** Subagent types (bundled, user, project) and files that failed to load. */
  agentDefs: [] as AgentDefinition[],
  agentProblems: [] as AgentProblem[],
  /** Background subagent results not yet delivered to the model (<thong_bao_subagent>). */
  notices: [] as string[],
  /** The last turn failed: hold notices until the user sends something (no 429 retry loop). */
  noticeHold: false,
  /** Ultradesk runs of this session by id (live views from the DeskEngine). */
  deskRuns: {} as Record<string, DeskRunView>,
  /** /desk on: every request of the session may run playbooks (config desk.alwaysOn at start). */
  deskMode: false,
  /** Reasoning effort of the main agent: the level saved for the current model; undefined = the provider's default. */
  effort: undefined as Effort | undefined,
  /** Config `efforts` and the older `effort`, mirrored so pickers show each model's saved level. */
  effortSettings: {} as { effort?: Effort; efforts?: SavedEfforts },
  /** Config desk.keyword: the ultradesk keyword opts a request in. */
  deskKeywordOn: true,
  /** The approval card of a desk run waiting for the user. */
  deskApproval: undefined as DeskApprovalRequest | undefined,
  /** A turn held before sending, waiting for the user's choice. */
  turnHold: undefined as TurnHoldCard | undefined,
  /** Run /desk opens on (enter on a panel row). */
  deskFocus: undefined as string | undefined,
})

/** Window, reserve and auto-compaction threshold of the selected model (see core/compact). */
export const contextLimits = (): ContextLimits | undefined =>
  limitsOf(state.provider && state.model ? state.catalog[state.provider]?.models[state.model]?.limit : undefined, {
    cap: state.compactCap,
    percent: state.compactPercent,
  })

/** Fresh-session values for the compaction bookkeeping. */
export const NO_COMPACTION = {
  contextTokens: undefined,
  contextEstimated: false,
  compactFloor: undefined,
  compactFailures: 0,
  lastRequest: undefined,
  lastTurnCache: undefined,
} as const

/** What the provider cached belongs to a prompt that changed (compaction, another model): forget it. */
export const NO_CACHE_USAGE = { lastRequest: undefined, lastTurnCache: undefined } as const

export function pushLine(line: Line) {
  setState("lines", (lines) => [...lines, line])
}

export const closeDialog = () => setState("dialog", undefined)

export type MemoryTab = "cards" | "notebook" | "settings"

/** Closing a notebook form: back to /memory when it was opened from there, else to the prompt. */
export const leaveNotebookForm = () => setState("dialog", state.notebookFormBack ? "memory" : undefined)

export const providerName = (id?: ProviderId) => (id ? (state.catalog[id]?.name ?? id) : "")

/** Claude Code's double-press window for Ctrl+C / Ctrl+D. */
export const EXIT_WINDOW_MS = 800

let exitTimer: ReturnType<typeof setTimeout> | undefined
export function armExit(key: "Ctrl+C" | "Ctrl+D") {
  clearTimeout(exitTimer)
  setState("exitArmed", key)
  exitTimer = setTimeout(() => setState("exitArmed", undefined), EXIT_WINDOW_MS)
}

let exitHandler: (() => void) | undefined
/** The app registers its exit routine; SIGINT (main.tsx) goes through the same path. */
export function onExitRequest(fn: (() => void) | undefined) {
  exitHandler = fn
}
export function requestExit() {
  if (exitHandler) exitHandler()
  else process.exit(0)
}

/**
 * A prompt (approval or question) sits on top. Panels and dialogs stay mounted underneath —
 * nothing typed or chosen is lost — but must not react to keys meanwhile.
 */
export const blocked = () =>
  Boolean(state.yoloWarning || state.approval || state.question || state.folderTrust || state.autoOptIn || state.deskApproval || state.turnHold)
