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

export type ToolStatus = "running" | "ok" | "error"

export type Line =
  /** `files`: những gì người dùng đã @-đính kèm, mỗi thứ một dòng "⎿ Đã đọc …". */
  | { kind: "user"; text: string; files?: AttachedFile[] }
  | { kind: "assistant"; text: string; done: boolean }
  | {
      kind: "tool"
      callId: string
      name: string
      label: string
      status: ToolStatus
      output?: string
      durationMs?: number
      /** Câu trả lời của người dùng cho prompt phê duyệt, hiển thị dưới lời gọi ("✓ Đã cho phép …"). */
      decision?: string
      /** Request model đã tạo lời gọi; các subagent song song của một bước render thành một khối. */
      step?: number
    }
  | { kind: "info"; text: string }
  /** Một biểu đồ màu do TUI tự vẽ (chart_render mang dữ liệu có cấu trúc). */
  | { kind: "chart"; data: ChartData }
  /** Lịch sử đã được compact tại đây. `summary` vắng mặt khi chỉ các tool result cũ bị cắt tỉa. */
  | { kind: "compact"; summary?: string; before?: number; after?: number; pruned?: number }
  | { kind: "error"; text: string }
  /** Một điều cần xử lý, không phải lỗi (thư mục tạm đã lớn vượt kích thước của nó). */
  | { kind: "warning"; text: string }
  /** Một subagent nền đã xong; kết quả của nó đã (hoặc sẽ) đến model dưới dạng thông báo. */
  | { kind: "agent-notice"; agentId: string; text: string; status: string }
  /** "✻ Xong sau 1m 23s": một lượt dài đã xong (các subagent `background` vẫn đang chạy). */
  | { kind: "done"; ms: number; background?: number; unanswered?: boolean }
  /** Một thẻ gợi ý dưới câu trả lời đi kèm nó (spec 007); không lưu gì cho đến khi một form lưu nó. */
  | { kind: "card"; card: Card; state: CardState; saved?: CardOutcome["saved"] }

/** Lượt (hoặc lần compaction) đang được xử lý, cho dòng phía trên prompt (activity.tsx). */
export interface Activity {
  startedAt: number
  /** Thời gian lượt dành để chờ người dùng (phê duyệt, câu hỏi): không được tính. */
  pausedMs: number
  /** Được đặt khi một prompt đang chờ người dùng. */
  pausedAt?: number
  /** Token đầu ra mà provider đã tính phí cho các bước đã xong. */
  billedOut: number
  /** Token đầu ra của bước đang stream hiện tại, ước lượng (số ký tự / 4). */
  streamedOut: number
  /** Dấu hiệu hoạt động cuối cùng: một delta, một sự kiện tool, reasoning được stream. */
  lastProgressAt: number
  /** Các tool call đã bắt đầu và chưa kết thúc, theo call id: tên tool của chúng (dòng hiển thị tên đầu tiên). */
  tools: Record<string, string>
  /** Việc model được thấy đang làm gần nhất, bị xoá ở mỗi sự kiện tool hoặc bước đã xong: không có khẳng định cũ. */
  phase?: "reasoning" | "writing"
  /** Một lần compaction, không phải một lượt. */
  compacting?: boolean
  tip?: string
  /** Một request model đang chờ retry; `until` là lúc nó được gửi lại. */
  retry?: { attempt: number; max: number; until: number; label: string }
}

/**
 * Một tin nhắn được gõ khi câu trả lời đang stream, được gửi khi nó kết thúc (Claude Code). `display`
 * là thứ ô nhập đã hiển thị; `saved` bật lại các pill của nó nếu nó quay về ô nhập.
 */
export type Queued = { text: string; display: string; images: PromptImage[]; saved: Omit<DraftSnapshot, "text">; desk?: DeskOptIn }

/** Những gì người dùng có thể làm với một lượt bị giữ trước khi gửi (memory/binding: một nguồn đọc thất bại). */
export type HoldChoice = "retry" | "waive" | "cancel"
/** Thẻ của một lượt bị giữ: lý do, nhãn nút chạy-bất-chấp, và nơi câu trả lời đi đến. */
export interface TurnHoldCard {
  text: string
  waive: string
  choose(choice: HoldChoice): void
}

export type DialogName = "connect" | "model" | "skills" | "help" | "mcp" | "tools" | "context" | "sessions" | "memory" | "config" | "agents" | "tasks" | "watchlist" | "permissions" | "shortcuts" | "desk" | "effort" | "notebook-form"

/** Một form được mở từ thẻ gợi ý (spec 007): lưu sẽ đánh dấu thẻ, và lời của người dùng được hiển thị. */
export interface FormCard {
  id: string
  quote?: string
}

/** Form notebook nào đang mở, và cho cái gì: các đối số của một lệnh notebook, hoặc một mục được chọn trong /memory. */
export type NotebookFormRequest =
  | { group: "constraint"; text?: string; edit?: { id: number }; kind?: "constraint" | "style"; fromLesson?: boolean; card?: FormCard }
  | { group: "thesis"; alias?: string }
  | { group: "lesson"; title?: string; summary?: string; edit?: { id: number }; card?: FormCard }
  | { group: "decision"; alias?: string }
  | { group: "export" }

export const [state, setState] = createStore({
  lines: [] as Line[],
  /** Những gì model thấy ở lượt kế tiếp, bao gồm tool call và kết quả. */
  history: [] as ModelMessage[],
  streaming: false,
  provider: undefined as ProviderId | undefined,
  model: undefined as string | undefined,
  catalog: {} as Catalog,
  /** Các provider có key đã lưu hoặc biến môi trường. */
  connected: [] as ProviderId[],
  /** Các model yêu thích và gần đây (~/.opentrading/model.json). */
  modelPrefs: { favorite: [], recent: [] } as ModelPrefs,
  /** Bộ lọc điền sẵn cho dialog /model kế tiếp (vd. ngay sau /connect). */
  modelFilter: "",
  skills: [] as Skill[],
  skillProblems: [] as SkillProblem[],
  /** Các skill được ghim cho session bằng /skill <name>. */
  activeSkills: [] as string[],
  /** Snapshot đồng hồ thị trường gửi model lần gần nhất; undefined → gửi ở lượt kế tiếp. */
  clock: undefined as ClockSnapshot | undefined,
  mcp: [] as McpServerStatus[],
  /** Hiển thị toàn bộ output của tool thay vì vài dòng đầu (ctrl+o). */
  expandTools: false,
  dialog: undefined as DialogName | undefined,
  notebookForm: undefined as NotebookFormRequest | undefined,
  /** Form notebook được mở từ /memory: đóng hoặc lưu nó sẽ quay lại đó, đúng tab cũ. */
  notebookFormBack: false,
  /** Tab /memory đang hiển thị; đặt khi /memory mở (Gợi ý khi có thẻ đang chờ), giữ nguyên khi một form mở từ nó đang hiện. */
  memoryTab: "notebook" as MemoryTab,
  /** Form notebook đang mở khác với lúc nó được mở: Ctrl+C hỏi trước khi bỏ nó. */
  notebookFormDirty: false,
  /** Được đặt bởi Ctrl+C trên một form notebook đã thay đổi (thay vì đóng nó); form hỏi, rồi xoá nó. */
  notebookFormAskLeave: false,
  /** Tool call đang chờ người dùng đồng ý/từ chối (đầu queue quyền). */
  approval: undefined as ApprovalRequest | undefined,
  /** Thông báo footer đang hiển thị (xem notify.ts); phần còn lại chờ trong queue của nó. */
  notification: undefined as ShownNotice | undefined,
  /** Các thẻ cảnh báo/lỗi ở góc trên bên phải, mới nhất trước. */
  toasts: [] as ShownNotice[],
  /** Được đặt sau một lần Ctrl+C / Ctrl+D: lần nhấn thứ hai trong khoảng thời gian đó sẽ thoát. */
  exitArmed: undefined as "Ctrl+C" | "Ctrl+D" | undefined,
  exiting: false,
  /** Các câu hỏi từ model đang chờ người dùng (ask_user). */
  question: undefined as AskRequest | undefined,
  /** todo_write được chấp nhận trong lượt đang chạy; undefined → suy ra từ lịch sử. */
  liveTodos: undefined as Todo[] | undefined,
  /** Kích thước context sau lượt gần nhất (usage của provider, nếu không thì ước lượng); undefined = không rõ. */
  contextTokens: undefined as number | undefined,
  /** `contextTokens` là ước lượng (chars/4, được scale sau một lần compaction), không phải số đếm của provider. */
  contextEstimated: false,
  /** Kích thước ngay sau một lần compaction mà vẫn ở trên ngưỡng: chờ đến khi tăng vượt qua nó. */
  compactFloor: undefined as number | undefined,
  /** Số lần compaction tự động thất bại liên tiếp trong session này. */
  compactFailures: 0,
  /** Request gần nhất của agent chính: phần chia prompt-cache của nó (cache-usage.ts); undefined = chưa có kể từ khi prefix đổi lần cuối. */
  lastRequest: undefined as RequestCache | undefined,
  /** Mọi request của lượt gần nhất của agent chính, cộng dồn. */
  lastTurnCache: undefined as TurnCache | undefined,
  compacting: false,
  /** Các tin nhắn đang chờ câu trả lời đang chạy kết thúc. */
  queue: [] as Queued[],
  /** Config `compactWindow`: giới hạn trên cửa sổ của model; undefined = toàn bộ cửa sổ của model. */
  compactCap: undefined as number | undefined,
  /** Config `autoCompactPercent`: compact tại tỉ lệ này của (window − reserve). */
  compactPercent: DEFAULT_COMPACT_PERCENT,
  /** Config `idleCompact` (idle-compact.ts): tóm tắt một cuộc hội thoại lớn sau chừng này phút rảnh (0 = tắt). */
  idleCompactMinutes: IDLE_COMPACT_MINUTES as number,
  idleCompactMinTokens: IDLE_COMPACT_MIN_TOKENS as number,
  /** Các subagent của session này theo id (tiến độ trực tiếp từ SubagentManager). */
  agents: {} as Record<string, SubagentView>,
  /** Dòng của panel subagent đang giữ bàn phím (↓ từ prompt); undefined = prompt. */
  panelFocus: undefined as number | undefined,
  /** Subagent mà /tasks mở vào (enter trên một dòng panel). */
  tasksFocus: undefined as string | undefined,
  /** Các slot subagent: đang chạy, đang chờ slot, giới hạn (config subagents.maxConcurrent). */
  agentSlots: { running: 0, waiting: 0, max: 10 },
  /** Thứ đang được xử lý lúc này; undefined khi rảnh. */
  activity: undefined as Activity | undefined,
  /** Config `ui.tips`: một mẹo dưới dòng đang xử lý khi một lượt chạy lâu. */
  tips: true,
  /** Config `ui.askEffort`: /model hỏi effort sau khi chọn một model có các mức. */
  askEffort: true,
  /** Config `ui.terminalNotify`: thông báo và vòng tiến độ trên tab (attention.ts). */
  terminalNotify: true,
  /** Config `ui.pasteBurst`: một Enter nằm trong chuỗi phím gõ nhanh hơn bất kỳ ai gõ sẽ thêm một dòng (prompt/burst.ts). */
  pasteBurst: false,
  /** Config `ui.scrollSpeed` / `ui.scrollAcceleration`: số dòng transcript mỗi nấc cuộn chuột. */
  scroll: { speed: DEFAULT_SCROLL_SPEED, accelerate: false },
  /** Config `autoCompact: "off"`: thanh trạng thái cảnh báo khi context sắp hết. */
  autoCompactOff: false,
  /** Mọi yêu cầu phê duyệt đang chờ (phần đầu là `approval`). */
  approvals: [] as ApprovalRequest[],
  /** ‖ read-only / ▸ ask (Shift+Tab); phản chiếu PermissionGate.mode. */
  permissionMode: "read-only" as PermissionMode,
  /** Dialog opt-in ▸▸ auto đang mở; `from` là mode được giữ nếu người dùng từ chối. */
  autoOptIn: undefined as { from: PermissionMode } | undefined,
  /** Khởi động với --yolo và chưa được chấp nhận: cảnh báo đỏ chiếm các phím (dialogs/yolo-warning). */
  yoloWarning: false,
  /** Thư mục có skill/agent riêng và chưa được tin cậy: dialog tin cậy đang mở. */
  folderTrust: undefined as ProjectExtras | undefined,
  /** Skill/agent riêng của thư mục (.opentrading/) được nạp; false cho đến khi thư mục được tin cậy. */
  projectAllowed: true,
  /** Người dùng chọn không tin cậy thư mục ở lần chạy này: những gì bị bỏ ra (/skills, /agents sẽ nói vậy). */
  projectSkipped: undefined as ProjectExtras | undefined,
  /** Người dùng đã đồng ý ▸▸ auto một lần (config permissions.autoAcknowledged). */
  autoAcknowledged: false,
  /** Bộ phân loại của ▸▸ auto tạm dừng sau một lỗi quota, cho đến thời điểm này (ms). */
  autoPausedUntil: undefined as number | undefined,
  /** Các loại subagent (đi kèm, người dùng, dự án) và các file nạp thất bại. */
  agentDefs: [] as AgentDefinition[],
  agentProblems: [] as AgentProblem[],
  /** Kết quả subagent nền chưa được gửi đến model (<thong_bao_subagent>). */
  notices: [] as string[],
  /** Lượt gần nhất thất bại: giữ các thông báo cho đến khi người dùng gửi gì đó (không có vòng retry 429). */
  noticeHold: false,
  /** Các lần chạy Ultradesk của session này theo id (view trực tiếp từ DeskEngine). */
  deskRuns: {} as Record<string, DeskRunView>,
  /** /desk bật: mọi request của session đều có thể chạy playbook (config desk.alwaysOn lúc khởi động). */
  deskMode: false,
  /** Reasoning effort của agent chính: mức đã lưu cho model hiện tại; undefined = mặc định của provider. */
  effort: undefined as Effort | undefined,
  /** Config `efforts` và `effort` cũ hơn, được phản chiếu để các picker hiển thị mức đã lưu của từng model. */
  effortSettings: {} as { effort?: Effort; efforts?: SavedEfforts },
  /** Config desk.keyword: từ khoá ultradesk đưa một request vào chế độ này. */
  deskKeywordOn: true,
  /** Thẻ phê duyệt của một lần chạy desk đang chờ người dùng. */
  deskApproval: undefined as DeskApprovalRequest | undefined,
  /** Một lượt bị giữ trước khi gửi, đang chờ lựa chọn của người dùng. */
  turnHold: undefined as TurnHoldCard | undefined,
  /** Lần chạy mà /desk mở vào (enter trên một dòng panel). */
  deskFocus: undefined as string | undefined,
})

/** Cửa sổ, reserve và ngưỡng auto-compaction của model đang chọn (xem core/compact). */
export const contextLimits = (): ContextLimits | undefined =>
  limitsOf(state.provider && state.model ? state.catalog[state.provider]?.models[state.model]?.limit : undefined, {
    cap: state.compactCap,
    percent: state.compactPercent,
  })

/** Các giá trị của session mới cho phần sổ sách compaction. */
export const NO_COMPACTION = {
  contextTokens: undefined,
  contextEstimated: false,
  compactFloor: undefined,
  compactFailures: 0,
  lastRequest: undefined,
  lastTurnCache: undefined,
} as const

/** Thứ provider đã cache thuộc về một prompt đã thay đổi (compaction, model khác): bỏ quên nó. */
export const NO_CACHE_USAGE = { lastRequest: undefined, lastTurnCache: undefined } as const

export function pushLine(line: Line) {
  setState("lines", (lines) => [...lines, line])
}

export const closeDialog = () => setState("dialog", undefined)

export type MemoryTab = "cards" | "notebook" | "settings"

/** Đóng một form notebook: quay lại /memory nếu nó được mở từ đó, nếu không thì về prompt. */
export const leaveNotebookForm = () => setState("dialog", state.notebookFormBack ? "memory" : undefined)

export const providerName = (id?: ProviderId) => (id ? (state.catalog[id]?.name ?? id) : "")

/** Khoảng thời gian nhấn đúp của Claude Code cho Ctrl+C / Ctrl+D. */
export const EXIT_WINDOW_MS = 800

let exitTimer: ReturnType<typeof setTimeout> | undefined
export function armExit(key: "Ctrl+C" | "Ctrl+D") {
  clearTimeout(exitTimer)
  setState("exitArmed", key)
  exitTimer = setTimeout(() => setState("exitArmed", undefined), EXIT_WINDOW_MS)
}

let exitHandler: (() => void) | undefined
/** App đăng ký thủ tục thoát của nó; SIGINT (main.tsx) đi qua cùng đường đó. */
export function onExitRequest(fn: (() => void) | undefined) {
  exitHandler = fn
}
export function requestExit() {
  if (exitHandler) exitHandler()
  else process.exit(0)
}

/**
 * Một prompt (phê duyệt hoặc câu hỏi) nằm trên cùng. Panel và dialog vẫn được mount bên dưới —
 * không mất gì đã gõ hay đã chọn — nhưng không được phản ứng với phím trong lúc đó.
 */
export const blocked = () =>
  Boolean(state.yoloWarning || state.approval || state.question || state.folderTrust || state.autoOptIn || state.deskApproval || state.turnHold)
