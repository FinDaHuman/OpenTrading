import type { ModelMessage } from "ai"
import { replaceBlocks } from "../redaction/redact"
import { memoryLines } from "./history-blocks"

/** Thứ đứng dưới nhãn của một khối trong những gì model tóm tắt đọc (spec 007, data-model §4). */
export const LABELS_ONLY_NOTE = "(nội dung đã lược khỏi bản tóm tắt; đọc bằng memory_read)"

/**
 * Các message mà một bản tóm tắt được viết từ đó, với mọi khối memory bị cắt chỉ còn nhãn của nó (spec 007 YC-001).
 * Một bản tóm tắt là văn bản thuần không có nhãn, nên một lần xóa không bao giờ che được những gì nó đã sao chép; thay vào đó model tóm tắt không bao giờ
 * thấy nội dung. Các khối được tìm đúng như cách việc che giấu tìm chúng (history-blocks.ts): chỉ trong
 * hai kênh của notebook, nên một nhãn người dùng gõ hoặc một tool khác trả về được giữ nguyên. Các message
 * không có khối nào vẫn là cùng các object như trước.
 */
export function labelsOnly(messages: readonly ModelMessage[]): ModelMessage[] {
  const { blocks } = memoryLines(messages)
  if (blocks.length === 0) return [...messages]
  return replaceBlocks(
    messages,
    blocks.map((block) => ({ block, text: `${block.label}\n${LABELS_ONLY_NOTE}` })),
  )
}
