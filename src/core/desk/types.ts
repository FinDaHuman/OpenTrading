import type { z } from "zod"
import type { Effort } from "../effort"
import type { RunFailure } from "../subagents/types"

/**
 * Ultradesk: điều phối tất định nhiều subagent nghiên cứu (docs/desk.md), mô phỏng
 * theo dynamic workflow của Claude Code. Code của playbook nắm vòng lặp, phân nhánh và các
 * kết quả trung gian; agent chính chỉ nhận kết quả cuối cùng.
 */

/** Một lần chạy được phép lớn đến mức nào. Các playbook có kiểu ánh xạ nó sang các tier riêng của chúng (estimate). */
export type DeskSize = "small" | "medium" | "large" | "unrestricted"
export const DESK_SIZES: DeskSize[] = ["small", "medium", "large", "unrestricted"]

/** Tùy chọn của một lời gọi agent(). Chỉ prompt + type/schema/effort/model/maxSteps định danh nó khi resume. */
export interface AgentOpts {
  /** Tên hiển thị trong /desk (mặc định là phần đầu của prompt). */
  label?: string
  /** Nhóm tiến độ; mặc định là tiêu đề phase() gần nhất. */
  phase?: string
  /** Loại agent (agents/*.md); mặc định tra-cuu. Tool luôn bị thu hẹp về chỉ đọc. */
  type?: string
  /** Kết quả có cấu trúc: agent trả về object này (tra_ket_qua) thay vì văn xuôi. */
  schema?: z.ZodObject
  effort?: Effort
  model?: { provider?: string; model?: string }
  maxSteps?: number
  /**
   * Kiểm tra câu trả lời trước khi nó được tính (và trước khi journal lưu nó): một chuỗi lý do
   * sẽ từ chối nó, nên agent thất bại với lý do đó và chạy lại khi resume. Các câu trả lời lấy
   * từ journal cũng được kiểm tra. Không thuộc danh tính của lời gọi.
   */
  accept?: (value: any) => string | undefined
}

/**
 * Một playbook nhận được quá ít để tạo ra kết quả (mọi agent đều thất bại, quá ít câu trả lời): lần
 * chạy kết thúc "failed" với thông điệp này, nên /desk hiển thị nó là chưa xong và ctrl+r resume nó.
 */
export class DeskNoData extends Error {
  constructor(message: string) {
    super(message)
    this.name = "DeskNoData"
  }
}

/** Chi phí ước lượng trước khi chạy: số agent khởi động và số request model (tổng maxSteps). */
export interface Estimate {
  agents: number
  requests: number
}

export interface PlaybookMeta<A = unknown> {
  name: string
  /** Tăng khi prompt hoặc luồng thay đổi: resume không bao giờ dùng lại kết quả giữa các version. */
  version: string
  description: string
  /** Khi nào agent chính nên chọn nó (mô tả của desk_run). */
  whenToUse: string
  args: z.ZodType<A>
  /** Các loại agent nó được phép khởi động; agent() từ chối mọi loại khác. */
  agentTypes: string[]
  /** Tiêu đề các phase theo thứ tự, cho view tiến độ. */
  phases: string[]
  estimate(args: A, size: DeskSize): Estimate
  /** Một dòng về các tham số cho thẻ phê duyệt, ví dụ "8 mã: FPT, MWG, … (+4)". */
  summarize?(args: A): string
}

export interface Playbook<A = any, R = unknown> {
  meta: PlaybookMeta<A>
  run(ctx: DeskContext<A>): Promise<R>
}

/** Những gì code của playbook được dùng: các hook workflow của Claude Code, có kiểu. */
export interface DeskContext<A = unknown> {
  args: A
  size: DeskSize
  /**
   * Một subagent. Resolve ra dữ liệu có cấu trúc của nó (khi có schema) hoặc văn bản báo cáo.
   * Ném lỗi khi nó thất bại, bị dừng, hoặc chạm giới hạn; bên trong parallel()/pipeline()
   * thì lỗi đó trở thành null.
   */
  agent<T = unknown>(prompt: string, opts?: AgentOpts): Promise<T>
  /** Chạy mọi thunk đồng thời; chờ tất cả (một barrier). Thunk nào ném lỗi thì cho null. */
  parallel<T>(thunks: Array<() => Promise<T>>): Promise<Array<T | null>>
  /**
   * Mọi item đi qua mọi stage, không có barrier giữa các stage: item A có thể ở stage 3
   * trong khi item B ở stage 1. Stage nào ném lỗi thì item đó bị bỏ thành null.
   */
  pipeline<T>(items: readonly T[], ...stages: Array<(prev: any, item: T, index: number) => unknown>): Promise<unknown[]>
  phase(title: string): void
  log(message: string): void
  budget: { maxAgents: number; maxRequests: number | undefined; agents(): number; requests(): number }
  /**
   * Chạy một playbook khác ngay bên trong (chỉ một cấp); nó dùng chung giới hạn và journal của lần chạy này.
   * `size` chọn tier của nó (mặc định: tier của lần chạy này), ví dụ một kiểm chứng nhỏ bên trong một lần chạy lớn.
   */
  playbook<R = unknown>(name: string, args: unknown, opts?: { size?: DeskSize }): Promise<R>
  /** Lần chạy có đang kết thúc dần hay không (quota, giới hạn, dừng): các vòng lặp dài nên kết thúc sớm. */
  stopping(): boolean
}

export type DeskAgentStatus = "queued" | "running" | "done" | "cached" | "failed" | "skipped"

export interface DeskAgentView {
  key: string
  label: string
  phase: string
  type: string
  status: DeskAgentStatus
  /** Subagent (ag-…), khi đã khởi động. */
  agentId?: string
  requests: number
  tokens: { input: number; output: number }
  error?: string
  failure?: RunFailure | "cap" | "stopped"
  /** Các nguồn mà tool của agent không lấy được (SubagentResult.dataGaps): câu trả lời của nó thiếu chúng. */
  dataGaps?: string[]
}

/**
 * running → done (mọi agent đã trả lời) | partial (quota, giới hạn hoặc lệnh dừng cắt ngang:
 * có thể resume) | failed (playbook ném lỗi) | stopped.
 */
export type DeskRunStatus = "running" | "paused" | "done" | "partial" | "failed" | "stopped"

export interface DeskRunView {
  id: string
  playbook: string
  version: string
  args: unknown
  size: DeskSize
  effort?: Effort
  status: DeskRunStatus
  /** Lý do kết thúc sớm: "quota" (quota theo ngày), "rate" (429 lặp lại), "agents" / "requests" (chạm giới hạn), "stop". */
  cut?: "quota" | "rate" | "agents" | "requests" | "stop"
  phases: { title: string; total: number; done: number; failed: number }[]
  agents: DeskAgentView[]
  logs: string[]
  createdAt: number
  endedAt?: number
  counters: { agents: number; cached: number; requests: number; input: number; output: number }
  /** Giá trị mà run() đã trả về. */
  result?: unknown
  error?: string
  sessionId?: string
}
