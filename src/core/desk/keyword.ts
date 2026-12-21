import type { Playbook } from "./types"

/**
 * Từ khóa để chủ động bật, giống `ultracode` của Claude Code: khi gõ trong prompt, request đó có thể chạy một
 * playbook mà không cần được hỏi trước (khi playbook đã được phê duyệt từ trước). Nó chỉ tính
 * trong những gì người dùng gõ — không tính trong văn bản dán vào, nội dung @file, template prompt MCP hay
 * thông báo của harness.
 */
export const DESK_KEYWORD = "ultradesk"

// Không phân biệt hoa thường; một chữ cái, chữ số hoặc _ ở hai bên khiến nó thành một phần của từ khác.
const PATTERN = new RegExp(`(^|[^\\p{L}\\p{N}_])${DESK_KEYWORD}($|[^\\p{L}\\p{N}_])`, "iu")

export function hasDeskKeyword(text: string): boolean {
  return PATTERN.test(text)
}

/** Vị trí của từ khóa trong `text` (để tô sáng), hoặc undefined. */
export function deskKeywordRange(text: string): { start: number; end: number } | undefined {
  const m = PATTERN.exec(text)
  if (!m) return undefined
  const start = m.index + m[1]!.length
  return { start, end: start + DESK_KEYWORD.length }
}

/** Cách một request được phép chạy desk: từ khóa, chế độ của session, hoặc lệnh /<playbook>. */
export type DeskOptIn = "keyword" | "session" | "command"

const WHY: Record<DeskOptIn, string> = {
  keyword: "The user typed ultradesk in this request",
  session: "Ultradesk mode is on for the whole session (/desk on)",
  command: "The user ran a playbook command",
}

/**
 * Dòng transcript khi người dùng yêu cầu ultradesk trong tin nhắn (từ khóa hoặc /<playbook>)
 * và lượt kết thúc mà không có desk_run: model đánh giá không playbook nào phù hợp, hoặc bỏ qua
 * lời nhắc (model yếu thường như vậy). Không có dòng này thì không gì trên màn hình cho biết là không có lần chạy nào bắt đầu.
 */
export function deskSkippedNote(optIn: DeskOptIn, playbooks: Playbook[]): string {
  const commands = playbooks.map((p) => `/${p.meta.name}`).join(" · ")
  return optIn === "command"
    ? `ultradesk: model không gọi desk_run nên playbook chưa chạy. Thử lại, hoặc dùng model gọi tool tốt hơn (/model).`
    : `ultradesk: model không chạy playbook nào cho yêu cầu này (không khớp playbook, hoặc model bỏ qua). Chạy thẳng một playbook: ${commands} <yêu cầu>; /desk xem các run.`
}

/** Lời nhắc cho một request được phép chạy desk: các playbook dùng để làm gì, và cách bắt đầu một playbook. */
export function deskReminder(optIn: DeskOptIn, playbooks: Playbook[]): string {
  const list = playbooks.map((p) => `- ${p.meta.name.replace(/-/g, "_")}: ${p.meta.whenToUse.replace(/\s+/g, " ").trim()}`).join("\n")
  const scope =
    optIn === "session"
      ? "For a large research request that fits a playbook, run it with desk_run; answer small questions as usual."
      : "If the request fits a playbook, call desk_run and fill that playbook's key (e.g. sang_loc) with arguments matching its schema. If no playbook fits, work as usual and say briefly why."
  return [
    `${WHY[optIn]}. ${scope}`,
    "The run works in the background; its result arrives later in <thong_bao_desk>. After calling desk_run, only say briefly that the run is going (see /desk); do not redo the run's work yourself.",
    "When a skill hint does the same job as a playbook (e.g. comparing several tickers), run the playbook instead of orchestrating the skill yourself.",
    list ? `Playbooks:\n${list}` : "No playbooks yet.",
  ].join("\n")
}
