import { appendFileSync, mkdirSync } from "node:fs"
import path from "node:path"

/**
 * Mỗi sự kiện một dòng, theo đúng thứ tự xảy ra. Scorer đọc định dạng này và không đọc gì
 * khác: trace của các harness khác được chuyển đổi sang nó, nên một trường thêm vào đây phải là optional
 * đối với chúng, và mọi thay đổi khác đều phải tăng version.
 */
export const TRACE_VERSION = 1

interface Asked {
  /** Id câu hỏi và số thứ tự lần lặp: mọi sự kiện của một lần chạy một câu hỏi đều mang chúng. */
  q: string
  rep: number
}

export type TraceEvent =
  | {
      type: "run"
      trace_version: number
      harness: string
      harness_version: string
      commit?: string
      prompt_version?: string
      provider: string
      model: string
      started_at: string
      tools: number
      /** Chế độ quyền mà lần chạy dùng ("read-only" với danh sách khi không người trông, hoặc "bypass" với --yolo). */
      permission_mode?: string
      /** "notebook" (mỗi câu hỏi một notebook rỗng) hoặc "none". */
      memory?: string
      settings?: Record<string, unknown>
    }
  | (Asked & { type: "question"; group: string; question: string; now: string })
  | (Asked & { type: "tool_call"; call_id: string; tool: string; input: unknown; step: number })
  /** Những gì model được cho xem, sau các thông báo và giới hạn output. Lời gọi của subagent thì không có. */
  | (Asked & {
      type: "tool_result"
      call_id: string
      ok: boolean
      visible: string
      duration_ms: number
      /** Chỉ cho tool `shell`: kết cục của lệnh (shell-route.ts) và thời gian nó chạy. */
      shell?: { route: "math" | "read-only" | "approved" | "near-miss" | "denied" | "error"; exec_ms?: number }
    })
  /** Những gì tool trả về, trước mọi giới hạn: `agent` được đặt khi một subagent thực hiện lời gọi. */
  | (Asked & { type: "tool_raw"; call_id: string; tool: string; input: unknown; ok: boolean; raw: string; agent?: string })
  | (Asked & { type: "retry"; attempt: number; delay_ms: number; label: string })
  | (Asked & { type: "notice"; text: string; failure_policy?: { action: "nudge" | "stop"; streak: number; step: number }; breaker?: { server: string; event: import("../../src/core/mcp/breaker").BreakerEvent } })
  | (Asked & { type: "error"; message: string; kind?: string })
  /** Lần chạy kết thúc sớm: các câu hỏi sau câu này không được hỏi. */
  | { type: "stopped"; reason: "request-cap"; spent: number; cap: number }
  | (Asked & {
      type: "answer"
      /** Câu trả lời mà harness giữ lại. */
      text: string
      /** Mọi thứ người dùng thấy được stream ra, kể cả các bản nháp mà stop gate đã bỏ đi. */
      streamed?: string
      outcome: string
      /** Lý do nó bị cắt. Một trần không nói gì về harness; một timeout thì có. */
      abort?: "cap" | "timeout"
      unanswered: boolean
      recoveries: { kind: string; attempt: number }[]
      data_gaps: string[]
      /** Những gì chính harness đo được, để so với các con số không truy được của scorer. */
      ungrounded?: string[]
      /** Markup của harness mà loop đã cắt khỏi câu trả lời (loop/markup.ts). */
      markup_stripped?: string[]
      /** Harness tự viết câu trả lời: model không đưa ra câu nào (hoặc chỉ lặp lại một lời nhắc) và không data tool nào mang về dữ liệu (gapsAnswer trong loop/failures.ts). */
      fallback?: boolean
      /** Số bước model đã hoàn thành, kể cả subagents. */
      model_steps: number
      /** Số bước đó theo từng provider phía trên đã trả lời chúng, khi gateway cho biết (tên hiển thị của OpenRouter). */
      served_by?: Record<string, number>
      /** Số HTTP request tới model: kể cả retry, subagents và các lời gọi phụ. */
      requests?: number
      input_tokens: number
      /** Phần input_tokens mà provider đọc từ prompt cache của nó; vắng mặt khi không bước nào báo cáo. */
      cached_input_tokens?: number
      output_tokens: number
      duration_ms: number
    })

export type TraceWriter = (event: TraceEvent) => void

/** Ghi nối đồng bộ: một lần chạy bị kill vẫn giữ mọi dòng đã ghi tới lúc đó. */
export function traceFile(file: string): TraceWriter {
  mkdirSync(path.dirname(file), { recursive: true })
  return (event) => appendFileSync(file, `${JSON.stringify(event)}\n`)
}
