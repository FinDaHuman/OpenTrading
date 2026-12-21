/**
 * Nhãn tool trên một dòng ngắn, cho đầu ra văn bản thuần (chế độ print, chat, tiêu đề khi xuất).
 * Nhãn giữ nguyên đối số của lời gọi không cắt (tối đa LABEL_MAX trong agent.ts) cho ctrl+o của TUI.
 */
export function shortLabel(text: string, max = 200) {
  const flat = text.replace(/\s+/g, " ")
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat
}
