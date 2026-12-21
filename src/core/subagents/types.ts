import type { ModelMessage } from "ai"
import type { FailureKind } from "../retry"

/**
 * queued: đang chờ slot (subagents.maxConcurrent); running: đang chạy; completed: đã trả lời;
 * failed: model hoặc một bước thiết lập bị lỗi; stopped: đã bị abort (Esc, stop_agent, thoát).
 */
export type AgentStatus = "queued" | "running" | "completed" | "failed" | "stopped"

/** Một tool call do subagent thực hiện, như dòng của nó hiển thị. */
export interface ChildToolView {
  callId: string
  name: string
  label: string
  status: "running" | "ok" | "error"
  durationMs?: number
  /** Câu trả lời của người dùng khi lời gọi cần phê duyệt ("✓ Đã cho phép"). */
  decision?: string
}

/** Những gì UI thấy về một subagent; dữ liệu thuần, an toàn để sao chép vào store. */
export interface SubagentView {
  /** "ag-" + 6 ký tự base36; model dùng nó để chỉ tới agent. */
  id: string
  /** Loại agent (ví dụ nghien-cuu). */
  type: string
  description: string
  prompt: string
  /** Call id của lời gọi spawn_subagent ở agent cha, khi nó đến từ một lời gọi như vậy. */
  parentCallId?: string
  background: boolean
  /** "Provider · model", để hiển thị. */
  model: string
  status: AgentStatus
  createdAt: number
  startedAt?: number
  endedAt?: number
  /** Các lời gọi gần nhất (tối đa MAX_TOOL_VIEWS); `toolCount` vẫn chính xác. */
  tools: ChildToolView[]
  toolCount: number
  /** Số token bị tính phí trên mọi request mà subagent đã gửi. */
  usage: { input: number; output: number }
  /** Số request model đã gửi (các bước đã xong; gói miễn phí tính request theo ngày). */
  requests?: number
  /** Số bước đã xong theo từng provider upstream đã trả lời chúng (OpenRouter), khi có báo cáo. */
  servedBy?: Record<string, number>
  /** Câu trả lời cuối cùng (hoặc phần văn bản dở dang sau khi thất bại hoặc bị dừng). */
  text: string
  error?: string
  /** Điều người dùng nên biết về lần chạy (model của nó đã fallback về model của session). */
  notice?: string
  /** Đang chờ retry một request model thất bại; bị xóa bởi sự kiện tiếp theo của lần chạy. */
  retry?: { attempt: number; max: number; until: number; label: string }
  /** Session mà lần chạy thuộc về (UI bỏ qua các lần chạy của session mà chúng không còn hiển thị). */
  sessionId?: string
  /** Lần chạy ultradesk đã khởi động nó; các agent như vậy được hiển thị như lần chạy của chúng, không riêng từng cái. */
  deskRunId?: string
}

/** Lý do một lần chạy thất bại: cách retry.ts đọc lỗi của provider, bị treo, hoặc không có structured result hợp lệ. */
export type RunFailure = FailureKind | "stall" | "invalid-output"

export interface SubagentResult {
  status: AgentStatus
  text: string
  error?: string
  /** Được đặt khi status là failed: loại thất bại, cho các nơi gọi xử lý chúng riêng (quota so với câu trả lời tồi). */
  failure?: RunFailure
  /** Structured result đã được kiểm tra, cho một lần chạy khởi động với schema. */
  data?: unknown
  /**
   * Các data tool (MCP, web) mà lần chạy không lấy được dữ liệu, theo tên ngắn, như harness thấy
   * chúng thất bại (loop/failures.ts), trên mọi lượt của lần chạy này. Một lần chạy không có schema cũng
   * nói điều đó ở cuối `text`; một kết quả có kiểu không thể mang dòng đó, nên nơi gọi của nó (phía
   * desk) đọc trường này (#325).
   */
  dataGaps?: string[]
  toolCount: number
  usage: { input: number; output: number }
  /** Số request model của lần chạy này (xem SubagentView.requests). */
  requests?: number
  durationMs: number
}

/** Một subagent đang chạy hoặc đã xong bên trong manager. */
export interface SubagentRun extends SubagentView {
  controller: AbortController
  /** Cuộc hội thoại của agent con (để tiếp tục sau này). */
  messages: ModelMessage[]
  done: Promise<SubagentResult>
}

export const MAX_TOOL_VIEWS = 50
