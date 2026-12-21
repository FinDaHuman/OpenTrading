import type { HookBus } from "../hooks"
import type { ToolDef } from "../tools/types"
import type { ModelMessage } from "ai"
import type { Tier } from "../prompt/budget"
import type { CardOutcome } from "./cards/types"

/**
 * Hợp đồng memory cho đồng đội. Harness quyết định memory đặt Ở ĐÂU trong prompt và
 * áp đặt các giới hạn kích thước; provider quyết định nhớ CÁI GÌ và lưu nó như thế nào.
 *
 * Các quy tắc mọi provider phải tuân theo (docs/contracts.md §6):
 * - Chỉ người dùng làm cho memory có hiệu lực: provider không đưa cho model tool nào ghi memory.
 * - Không bao giờ lưu dữ liệu thị trường (giá, tín hiệu, tỷ số): chúng nhanh cũ; tool sẽ lấy chúng.
 * - Memory không bao giờ ghi đè INVESTOR.md hay các quy tắc an toàn có sẵn (độ ưu tiên thấp nhất).
 */

export type MemoryScope = "user" | "workspace"

export interface MemoryItem {
  id: string
  text: string
  /** Vài từ gọi tên item trong thông báo cho người dùng (những gì đã dùng ở lượt này); nếu không có: phần đầu văn bản của nó. */
  title?: string
  scope: MemoryScope
  createdAt: string
  updatedAt: string
}

export interface MemoryContext {
  sessionId: string
  /**
   * Lịch sử mà lượt này gửi đi, trước message của người dùng, đã áp dụng mask. Provider dựa vào nó để quyết định
   * model đã có những gì trong tầm nhìn, thay vì tự giữ bản ghi riêng. Nếu không có: không có gì.
   */
  history?: readonly ModelMessage[]
  /**
   * Hạng (tier) của model mà lượt này được gửi tới, để provider có thể định cỡ những gì nó trả về theo
   * ngân sách memory của core cho tier đó. Nếu không có: provider giả định tier nhỏ nhất.
   */
  tier?: Tier
  /**
   * Các thẻ gợi ý của session này và tình trạng của từng thẻ (spec 007), để provider có thể báo cho model
   * một lần người dùng đã làm gì với một thẻ, và rằng thẻ đang chờ không nên được gợi ý lại. Nếu không có: không có gì.
   */
  cards?: readonly CardOutcome[]
}

export interface MemoryProvider {
  readonly id: string
  /** Phần system prompt tĩnh: model nên dùng memory như thế nào. Giữ nó ngắn. */
  instructions?(): string | undefined
  /** Bản tóm tắt luôn bật cho kênh ngữ cảnh. Harness giới hạn nó (~4 KB). */
  index?(ctx: MemoryContext): Promise<string | undefined>
  /** Các item liên quan tới message này của người dùng, gửi dưới dạng lời nhắc. Harness giữ ≤ 5 / ~4 KB. */
  recall?(query: string, ctx: MemoryContext): Promise<MemoryItem[]>
  /** Các tool mà model có thể gọi, chỉ đọc (ví dụ memory_read). Đăng ký một lần khi khởi động. */
  tools?(): ToolDef[]
  /**
   * Đăng ký nhận các sự kiện vòng đời (session-start, user-prompt, turn-end, session-end).
   * Trả về một hàm dọn dẹp để provider có thể bị tắt lúc đang chạy (/config).
   */
  register?(hooks: HookBus): void | (() => void)
  /** Điều khiến provider không hoạt động được (store không mở được), để TUI thông báo; rỗng khi ổn. */
  problems?(): string[]
}

/** Các giới hạn phía harness đối với những gì provider được chèn vào. */
export const MEMORY_INDEX_MAX_CHARS = 4_000
export const MEMORY_RECALL_MAX_ITEMS = 5
export const MEMORY_RECALL_MAX_CHARS = 4_000

/** Mặc định: memory tắt. Mọi thứ tuỳ chọn đơn giản là không có. */
export class NoopMemory implements MemoryProvider {
  readonly id = "none"
}
