import type { ModelMessage } from "ai"
import { OPEN_TAG, stripCardBlocks, type RawCardBlock } from "./block"

/**
 * Các message của một lượt với mọi khối thẻ đã bị lấy ra khỏi văn bản của assistant (spec 007 YC-017), ở mọi lượt,
 * dù bật hay tắt thẻ: model bắt chước một khối không bao giờ đưa được nó vào lịch sử. `last` là khối kết thúc
 * câu trả lời cuối cùng: message cuối là của assistant, không có tool call, và phần văn bản cuối của nó kết thúc bằng
 * khối duy nhất của lượt. Các message không bị thay đổi gì vẫn là cùng object.
 */
export function stripCardMessages(messages: readonly ModelMessage[]): { messages: ModelMessage[]; last?: RawCardBlock } {
  let blocks = 0
  let last: RawCardBlock | undefined
  const finalIndex = messages.length - 1
  const out = messages.map((message, index): ModelMessage => {
    if (message.role !== "assistant") return message
    const final = index === finalIndex
    if (typeof message.content === "string") {
      if (!message.content.includes(OPEN_TAG)) return message
      const r = stripCardBlocks(message.content)
      blocks += message.content.split(OPEN_TAG).length - 1
      if (final) last = r.last
      return { ...message, content: r.text || "(đã có câu trả lời)" }
    }
    const hasCall = message.content.some((p) => p.type === "tool-call")
    const lastText = message.content.findLastIndex((p) => p.type === "text")
    let changed = false
    const content = message.content.map((part, i) => {
      if (part.type !== "text" || !part.text.includes(OPEN_TAG)) return part
      const r = stripCardBlocks(part.text)
      blocks += part.text.split(OPEN_TAG).length - 1
      if (final && !hasCall && i === lastText) last = r.last
      changed = true
      return { ...part, text: r.text }
    })
    return changed ? ({ ...message, content } as ModelMessage) : message
  })
  // Hai khối trong lượt, dù ở đâu: không có thẻ (design-v5 §6, chỉ một cấu trúc).
  return { messages: out, last: blocks === 1 ? last : undefined }
}
