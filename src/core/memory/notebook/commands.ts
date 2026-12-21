/**
 * Các lệnh ghi của notebook. Mỗi lệnh mở một form chỉ chạy trên máy này; không lệnh nào là một lượt chat.
 * Được nhận diện trước khi lịch sử prompt được ghi, nên ở đó chỉ bao giờ giữ lại "/<name>": phần theo sau
 * tên lệnh (một key được dán vào, một luận điểm riêng tư) không được rơi vào một file trên đĩa.
 */

export const NOTEBOOK_COMMANDS = ["nho", "luandiem", "baihoc", "quyetdinh"] as const
export type NotebookCommand = (typeof NOTEBOOK_COMMANDS)[number]

/**
 * "/NHO  Không dùng margin" → "nho"; "/memory", "Phân tích HPG" → undefined. Tách tên lệnh theo cách
 * parser lệnh của TUI làm (đoạn ký tự không phải khoảng trắng đầu tiên sau "/"), để cả hai thống nhất thế nào là một lệnh; chạy được trên
 * văn bản vẫn còn chứa paste chip, vì tên lệnh luôn đứng đầu.
 */
export function notebookCommandOf(text: string): NotebookCommand | undefined {
  const name = text.trim().match(/^\/(\S+)/)?.[1]?.toLowerCase()
  return (NOTEBOOK_COMMANDS as readonly string[]).includes(name ?? "") ? (name as NotebookCommand) : undefined
}
