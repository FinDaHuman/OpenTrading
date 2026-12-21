import type { z } from "zod"
import type { ToolDef } from "../tools/types"

/**
 * Structured output cho một subagent, theo cách các workflow agent của Claude Code làm: một tool mà
 * agent phải gọi đúng một lần với kết quả làm input. Input của tool được SDK kiểm tra trên
 * mọi provider, nên không cần JSON mode của provider nào (khác với Output.object).
 */
export const RESULT_TOOL = "tra_ket_qua"

/** Xếp trước các tool gốc (không có priority, đọc là -1) và tool MCP (theo thứ tự server, từ 0 trở lên). */
export const RESULT_PRIORITY = -1000

/** Số lượt một lần chạy được dùng để tạo ra kết quả hợp lệ. */
export const MAX_RESULT_ATTEMPTS = 5

/** Gửi khi một lượt kết thúc mà không có lời gọi hợp lệ; bước cuối của lượt tiếp theo sẽ ép dùng tool. */
export const RESULT_REMINDER =
  `You have not called ${RESULT_TOOL} with a valid result. Call ${RESULT_TOOL} now, matching the schema, with what you have; ` +
  "mark missing figures as missing, never invent them."

/** Bước cuối của một lần chạy có schema: trả lời qua tool, không bằng văn xuôi. */
export const RESULT_LAST_STEP = `This is the last step. Call ${RESULT_TOOL} now with the result you have; mark anything missing as missing.`

export function resultTool(schema: z.ZodObject, sink: (data: unknown) => void): ToolDef {
  return {
    name: RESULT_TOOL,
    description:
      `Returns the task's final result to whoever assigned it, matching the schema. Call exactly once when done; ` +
      "after the call, stop and write nothing more.",
    input: schema,
    readOnly: true,
    // Đứng trước mọi tool khác, để giới hạn số tool của provider không bao giờ loại bỏ nó.
    priority: RESULT_PRIORITY,
    summarize: () => `${RESULT_TOOL}(…)`,
    async execute(input) {
      // SDK đã kiểm tra lời gọi theo schema và trao lại output đã parse
      // (defaults và transforms đã áp dụng một lần). Parse lại sẽ làm hỏng các transform
      // như z.string().transform(Number).
      sink(input)
      return "Result received. Stop here."
    },
  }
}
