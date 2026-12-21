import type { AssistantModelMessage, ModelMessage } from "ai"

type AssistantPart = Exclude<AssistantModelMessage["content"], string>[number]

/**
 * Các lượt trước không bao giờ kết thúc bằng một tool result trong những gì được gửi đi. Một lượt có thể dừng ngay sau một bước
 * vừa trả lời vừa gọi tool (stop-gate.ts answeredAndClosedTodos: câu trả lời + todo_write
 * đóng việc), nên history chứa assistant [answer, call] → tool → user message tiếp theo. Gemini
 * nhận tool result và câu hỏi mới trong cùng một user content (providers.ts
 * mergeGeminiTurns) và đọc nó như "sau tool": ngày 30/10 gemini-3.1-flash-lite trả lời
 * "Đi sâu vào mã VCB" bằng một đoạn viết tiếp dòng kết thúc trước đó của nó (3/3), trong khi
 * assistant [call] → tool → assistant [answer] → user thì hoạt động đúng (3/3).
 *
 * Vì vậy phần văn bản trả lời của bước như thế được dời ra sau các tool result của nó, giữ nguyên: không phần nào
 * bị bịa ra, và các lời gọi giữ nguyên các part của chúng (Gemini ký lời gọi đầu tiên, không bao giờ ký phần
 * văn bản bị dời; chỉ chữ ký của lượt hiện tại được kiểm tra). Chỉ áp dụng cho request: file session
 * giữ thứ tự như khi stream. Nơi gọi chỉ truyền các lượt trước, không bao giờ truyền lượt đang chạy.
 */
export function answerAfterTools(messages: readonly ModelMessage[]): ModelMessage[] {
  const out: ModelMessage[] = []
  for (let i = 0; i < messages.length; i++) {
    const message = messages[i]!
    const next = messages[i + 1]
    const prev = out.at(-1)
    const endsTurn = message.role === "tool" && (next === undefined || next.role === "user")
    if (!endsTurn || prev?.role !== "assistant" || typeof prev.content === "string") {
      out.push(message)
      continue
    }
    const parts: AssistantPart[] = prev.content
    const text = parts.filter((p) => p.type === "text")
    const rest = parts.filter((p) => p.type !== "text")
    if (!text.some((p) => p.text.trim()) || !rest.some((p) => p.type === "tool-call")) {
      out.push(message)
      continue
    }
    out[out.length - 1] = { ...prev, content: rest }
    out.push(message, { role: "assistant", content: text.map(plainText) })
  }
  return out
}

/**
 * Responses API của OpenAI gửi một text part có stored item id như một tham chiếu tới item đó;
 * khi bị dời khỏi các item reasoning và call đi cùng, tham chiếu đó có thể bị từ chối.
 * Không có id thì nó được gửi như một assistant message thông thường, luôn được chấp nhận.
 */
function plainText(part: Extract<AssistantPart, { type: "text" }>): Extract<AssistantPart, { type: "text" }> {
  const openai = part.providerOptions?.openai
  if (!openai || !("itemId" in openai)) return part
  const { itemId: _, ...kept } = openai
  const { openai: __, ...others } = part.providerOptions!
  const providerOptions = Object.keys(kept).length > 0 ? { ...others, openai: kept } : others
  return Object.keys(providerOptions).length > 0 ? { ...part, providerOptions } : { type: "text", text: part.text }
}
