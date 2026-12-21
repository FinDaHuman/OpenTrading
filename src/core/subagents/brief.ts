import { z } from "zod"

/**
 * Bản brief mà agent chính giao cho một subagent (spawn_subagent), dưới dạng các trường có kiểu
 * thay vì một prompt văn bản tự do: model điền từng phần và harness sắp xếp chúng theo cùng một cách
 * mọi lúc. Các phần theo hướng dẫn Agent-tool của Claude Code (mục đích đằng sau task, những gì đã
 * biết hoặc đã loại trừ, các câu hỏi cụ thể, độ dài mong muốn, mức độ kỹ lưỡng).
 */
export const DEPTHS = ["quick", "medium", "thorough"] as const
export type Depth = (typeof DEPTHS)[number]

/** Giá trị enum ASCII cho schema (function declaration của Gemini), tiếng Việt trong brief. */
const DEPTH_LABEL: Record<Depth, string> = { quick: "nhanh", medium: "vừa", thorough: "rất kỹ" }

export const briefFields = {
  task: z.string().min(1).max(200).describe("One line: kind of work + subject"),
  depth: z.enum(DEPTHS).optional().describe("quick: 1–3 tool calls; medium (default); thorough: cross-check several sources"),
  purpose: z.string().min(1).describe("Why it is needed, what the result is for"),
  context: z.string().optional().describe("Figures and conclusions already known (with source, time), things ruled out"),
  questions: z.array(z.string().min(1)).min(1).max(10).describe("Specific questions/tasks, one per item"),
  scope: z.string().optional().describe("Tickers, periods, preferred sources; what NOT to do"),
  output: z.string().min(1).describe("Form and length of the result, e.g. \"≤ 10 dòng, mỗi số kèm nguồn và kỳ\""),
  done_when: z.string().optional().describe("When the task is done"),
}

export type Brief = z.infer<z.ZodObject<typeof briefFields>>

const line = (label: string, text: string | undefined) => (text?.trim() ? `${label}: ${text.trim()}` : undefined)

/** Bố cục cố định mà subagent nhận được; các phần tùy chọn để trống sẽ bị bỏ qua. */
export function renderBrief(b: Brief): string {
  const task = b.task.trim().replace(/\.+$/, "")
  return [
    `${task} (mức kỹ: ${DEPTH_LABEL[b.depth ?? "medium"]}).`,
    line("Mục đích", b.purpose),
    line("Bối cảnh đã có", b.context),
    ["Việc cần làm:", ...b.questions.map((q) => `- ${q.trim()}`)].join("\n"),
    line("Phạm vi", b.scope),
    `Trả về: ${b.output.trim().replace(/\.+$/, "")}. Report in English; keep Nguồn lines, the labels tự tính, tính từ, [suy luận] and quoted text in Vietnamese. Mark [suy luận] anything not taken from tool results.`,
    line("Xong khi", b.done_when),
  ]
    .filter(Boolean)
    .join("\n")
}
