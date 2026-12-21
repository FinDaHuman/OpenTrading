/**
 * Cuộc hội thoại mà tiến trình này đang xử lý, dành cho các gateway định tuyến và cache theo nó
 * (OpenCode Go/Zen: `x-opencode-session`, "a stable session ID … for each conversation").
 * Mỗi tiến trình chạy một cuộc hội thoại tại một thời điểm: session của TUI, của `ot -p`, một câu hỏi
 * eval. Lớp session gán nó khi một cuộc hội thoại bắt đầu, được tiếp tục hoặc bị xóa;
 * các lời gọi phụ (tiêu đề, model web phụ, bộ duyệt auto mode) đọc nó lúc gửi request. Một
 * subagent là một cuộc hội thoại riêng và thay vào đó truyền id của nó một cách tường minh (agent.ts).
 */
let current: string | undefined

export function setConversation(id: string | undefined) {
  current = id || undefined
}

export const conversationId = () => current

/** Id hội thoại riêng của một subagent: ổn định với agent đó, được nhóm dưới session của nó. */
export const childConversation = (session: string | undefined, agentId: string) => `${session || "session"}/${agentId}`

/** Cuộc hội thoại của một request có phải của subagent không (childConversation); hội thoại chính không bao giờ có `/`. */
export const isChildConversation = (id: string | undefined) => !!id && id.includes("/")
