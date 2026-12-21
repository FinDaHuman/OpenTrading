/**
 * Mỗi loại memory được phép đi tới đâu: nguồn sự thật duy nhất mà mọi đường đọc hỏi tới, thay vì
 * mỗi khối tự quyết định (một lần kiểm tra bị quên ở một chỗ chính là cách các sub-agent đã đọc được các
 * session cũ). Các quy tắc chỉ cho phép; mọi thứ không được liệt kê đều bị từ chối.
 *
 * Hình dạng theo Cedar (principal · action · resource · context) để một policy engine có thể thay
 * bảng này sau này mà không phải đổi hình dạng:
 * - role: ai đọc store. Các tool lịch sử không bao giờ đọc nó; chúng đọc các file session, thứ mà code
 *   khác bảo vệ.
 * - action: nội dung đi tới đâu. "propose" và "activate" không mang dữ liệu, chỉ mang quyền. "match"
 *   không đi đâu cả: nó là thứ mà việc phát hiện đối tượng trong chữ của người dùng so sánh với.
 * - kind: loại memory nào.
 * - shared: một quy tắc có đặt `shared` chỉ áp dụng trong context đó; không có nó thì áp dụng trong mọi context. Chưa quy tắc nào
 *   cho phép một role model thấy các quyết định; chia sẻ chúng là một tính năng sau này.
 * - fields: những gì lần đọc trả về (một phép chiếu), ví dụ trang mục lục chỉ hiển thị một luận điểm theo mã cổ phiếu của nó.
 */

export type MemoryRole = "user" | "main_agent" | "subagent"
export type MemoryAction = "system" | "index" | "block" | "match" | "memory_read" | "propose" | "activate"
export type MemoryKind = "constraint" | "style" | "thesis" | "lesson" | "decision"

export interface PolicyContext {
  shared: boolean
}

export interface PolicyRule {
  readonly role: MemoryRole
  readonly action: MemoryAction
  readonly kind: MemoryKind
  readonly shared?: boolean
  readonly fields: readonly string[]
}

const CONSTRAINT = ["id", "version", "text", "scope"] as const
const STYLE = ["id", "version", "text"] as const
const THESIS_BLOCK = [
  "subjectId",
  "display",
  "sectorId",
  "sectorDisplay",
  "version",
  "text",
  "conditions",
  "reviewBy",
  "state",
  "validFrom",
] as const
const LESSON_FULL = [
  "id",
  "version",
  "title",
  "summary",
  "appliesTo",
  "appliesToDisplay",
  "exceptions",
  "detail",
  "tags",
  "createdAt",
] as const

// Cả quy tắc và danh sách trường của nó đều bị đóng băng: `as const` chỉ có tác dụng lúc biên dịch, và một trường
// bị push thêm sẽ nới rộng những gì model đọc được.
const rule = (role: MemoryRole, action: MemoryAction, kind: MemoryKind, fields: readonly string[] = []): PolicyRule =>
  Object.freeze({ role, action, kind, fields: Object.freeze([...fields]) })

export const MEMORY_POLICY: readonly PolicyRule[] = Object.freeze([
  // Ràng buộc tới main agent và mọi sub-agent, nguyên vẹn; phong cách chỉ định hình câu trả lời của main agent.
  rule("main_agent", "system", "constraint", CONSTRAINT),
  rule("main_agent", "system", "style", STYLE),
  rule("subagent", "system", "constraint", CONSTRAINT),
  // Trang mục lục nêu tên những gì tồn tại để model biết mà đọc: một mã cổ phiếu (kèm ngành của nó, và state của nó,
  // để một luận điểm đã bị bác bỏ không bị coi là còn hiệu lực), một tiêu đề bài học.
  rule("main_agent", "index", "thesis", ["subjectId", "display", "sectorDisplay", "state"]),
  rule("main_agent", "index", "lesson", ["id", "title"]),
  // Một luận điểm được chèn như một khối có nhãn khi đối tượng của nó đang được chú ý, nêu tên ngành để khối
  // có thể trỏ tới luận điểm riêng của ngành; chi tiết của nó chỉ khi được yêu cầu.
  rule("main_agent", "block", "thesis", THESIS_BLOCK),
  // Người dùng đã nêu tên những đối tượng nào: các bí danh đang dùng của các đối tượng có luận điểm (không gì khác sẽ được
  // chèn). Bí danh đã nghỉ được tách riêng: chúng chỉ cho biết một khối đã có trong lịch sử (gửi
  // dưới một mã cũ) thuộc về đối tượng nào, và không bao giờ khớp với những gì người dùng gõ. Chỉ để so sánh, không bao giờ được render.
  rule("main_agent", "match", "thesis", ["subjectId", "aliases", "uppercaseOnly", "pastAliases"]),
  rule("main_agent", "memory_read", "constraint", CONSTRAINT),
  rule("main_agent", "memory_read", "style", STYLE),
  rule("main_agent", "memory_read", "thesis", [...THESIS_BLOCK, "detail"]),
  rule("main_agent", "memory_read", "lesson", LESSON_FULL),
  // Các thẻ gợi ý (một spec sau này) có thể đề xuất những thứ này; không bao giờ là một luận điểm hay một quyết định.
  rule("main_agent", "propose", "constraint"),
  rule("main_agent", "propose", "style"),
  rule("main_agent", "propose", "lesson"),
  // Chỉ một hành động đáng tin cậy của người dùng mới làm memory có hiệu lực.
  rule("user", "activate", "constraint"),
  rule("user", "activate", "style"),
  rule("user", "activate", "thesis"),
  rule("user", "activate", "lesson"),
  rule("user", "activate", "decision"),
])

/** Quy tắc cho phép điều này, hoặc undefined (bị từ chối). */
export function policyRule(
  role: MemoryRole,
  action: MemoryAction,
  kind: MemoryKind,
  ctx: PolicyContext = { shared: false },
): PolicyRule | undefined {
  return MEMORY_POLICY.find(
    (r) =>
      r.role === role &&
      r.action === action &&
      r.kind === kind &&
      (r.shared === undefined || r.shared === ctx.shared),
  )
}
