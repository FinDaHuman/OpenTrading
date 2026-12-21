import type { CardDraft } from "./memory/cards/types"
import type { ModelMessage } from "ai"
import type { ClockSnapshot } from "./prompt/market-clock"
import type { FailureKind } from "./retry"
import type { ChartData } from "./tools/chart/data"
import type { Redaction, RedactItem } from "./memory/redaction/redact"

/**
 * Mọi thứ mà vòng lặp agent báo cho UI. Các tool event được liên kết với nhau bằng `callId`.
 * Core không bao giờ import code UI; TUI (hoặc một daemon/web client trong tương lai) chỉ việc tiêu thụ các event này.
 */
export type AgentEvent =
  | { type: "text-delta"; text: string }
  /** `step`: request model (1, 2, …) đã tạo ra lời gọi; các lời gọi của cùng một step chạy cùng nhau. */
  | { type: "tool-start"; callId: string; name: string; label: string; input: unknown; step: number }
  | { type: "tool-end"; callId: string; ok: boolean; output: string; chart?: ChartData; durationMs: number }
  /** Thông tin: đã chạm giới hạn step, model không hỗ trợ tool… */
  | { type: "notice"; text: string }
  /**
   * Stop gate đã gửi model quay lại và bỏ văn bản của request model cuối cùng khỏi
   * lịch sử (dropFinalText): UI gỡ khỏi màn hình những gì nó đã hiển thị của request đó, để
   * người dùng không đọc hai câu trả lời liên tiếp. Output dạng văn bản (`ot -p`) và eval trace vẫn giữ nó.
   * `steps`: đó là bao nhiêu request model cuối cùng: 2 khi request cuối không viết gì và
   * văn bản bị bỏ là phần mở đầu được viết cạnh các tool call của request trước đó; 0 khi
   * kết nối bị đứt giữa request và văn bản của request dang dở đó được viết lại.
   */
  | { type: "retract"; steps: 0 | 1 | 2 }
  /** Một thẻ gợi ý mà câu trả lời cuối cùng kết thúc bằng nó, đã được kiểm tra, trước "done" (spec 007); TUI gán cho nó một id. */
  | { type: "card"; card: CardDraft }
  /**
   * Bắt đầu một lượt của agent chính: các khối memory đã được che (mask). `kept` thay thế lịch sử (các mask mà store
   * đã xác nhận); `record` là những gì cần ghi thành một dòng redact; `temporary` cho biết các khối chỉ bị giữ lại trong
   * phần được gửi đi. Chỉ gửi khi `record` hoặc `temporary` có nội dung.
   */
  | { type: "memory-redaction"; kept: ModelMessage[]; record: RedactItem[]; temporary?: Redaction["temporary"] }
  /**
   * Một request model thất bại và được retry sau `delayMs` (lần retry `attempt` trên `max`); lần
   * thử tiếp theo bắt đầu lúc `until` (epoch ms). Bất kỳ event nào sau đó nghĩa là việc chờ đã xong.
   */
  | { type: "retry"; attempt: number; max: number; delayMs: number; until: number; label: string }
  /**
   * Lượt đã thất bại; `done` vẫn theo sau. `kind`: cách retry.ts đọc lỗi, một lần bị treo (stall),
   * hoặc "tool-choice" (model phớt lờ một tool cuối bắt buộc).
   */
  | { type: "error"; message: string; kind?: FailureKind | "stall" | "tool-choice" }
  /** Một request model đã xong (mọi step, dù provider có báo usage hay không). */
  /** Một request model đã xong; `servedBy` = provider upstream đã trả lời, khi gateway cho biết (OpenRouter). */
  | { type: "step"; servedBy?: string }
  /** Số token bị tính phí của một request model (gửi sau mỗi step có báo usage). */
  /**
   * Các phần của `inputTokens` (luôn là toàn bộ prompt), mỗi phần chỉ có khi provider báo nó:
   * `cachedInputTokens` đọc từ prompt cache của nó, `cacheWriteTokens` ghi vào cache, `noCacheTokens` không thuộc cả hai.
   */
  | {
      type: "step-usage"
      inputTokens: number
      outputTokens: number
      cachedInputTokens?: number
      cacheWriteTokens?: number
      noCacheTokens?: number
      /** Các tool mà request đã khai báo, theo thứ tự gửi: thay đổi so với request trước là một lần ghi cache toàn bộ (agent.ts sendOrder). */
      tools?: string[]
    }
  /** Model đang stream reasoning: không bao giờ hiển thị, nhưng đó là tiến triển (bộ đếm stall, watchdog của subagent). */
  | { type: "progress" }
  /** Các message cần nối vào lịch sử. Không bao giờ chứa một tool call mà thiếu kết quả của nó. */
  | {
      type: "done"
      messages: ModelMessage[]
      clock?: ClockSnapshot
      /**
       * `contextTokens`: kích thước context sau lượt này (số đếm của provider, hoặc số ký tự/4 khi nó
       * không cung cấp). `total`: số token bị tính phí của mọi request trong lượt, khi có báo.
       */
      usage?: { contextTokens: number; estimated: boolean; total?: { input: number; output: number } }
      /** Cách lượt kết thúc. Các lượt bị hook chặn được tính là completed. */
      outcome?: "completed" | "failed" | "aborted"
      /** Số lần stop gate đã gửi model quay lại, và lý do (loop/stop-gate.ts). */
      recoveries?: { kind: string; attempt: number }[]
      /** Completed mà không có câu trả lời: stop gate đã bỏ cuộc (một thông báo cho biết lý do). */
      unanswered?: boolean
      /** Câu trả lời của lượt đó do harness viết: dữ liệu bị thiếu, không có con số (loop/failures.ts gapsAnswer). */
      fallback?: boolean
      /** Các item mà model còn để mở trong danh sách của lượt này khi nó trả lời (danh sách đã được cho nghỉ). */
      retiredTodos?: number
      /** Các tool mà lượt không lấy được dữ liệu (loop/failures.ts). */
      dataGaps?: string[]
      /** Các con số trong câu trả lời mà không tool result nào chứa (stop-gate.ts ungroundedInTurn): chỉ để đo lường. */
      ungrounded?: string[]
      /** Markup của harness bị gỡ khỏi câu trả lời (loop/markup.ts): tên thẻ, chỉ để đo lường. */
      markup?: string[]
    }
