import type { PermissionMode } from "../permission/mode"
import type { JSONSchema7 } from "@ai-sdk/provider"
import type { z } from "zod"
import type { ChartData } from "./chart/data"
import type { LoopGuard } from "./loop-guard"
import type { DiffLine } from "../fs/diff"
import type { ModelMessage } from "ai"

export interface ToolContext {
  signal: AbortSignal
  callId: string
  /** Giá trị `prepare` đã trả về, nếu tool có hàm đó. */
  prepared?: unknown
  /** Được đặt khi một subagent thực hiện lời gọi: prompt xin phê duyệt sẽ nêu tên nó. */
  agent?: AgentOrigin
  /** Số lần lặp lại cùng một lời gọi trong lượt này (quá ngưỡng thì hỏi người dùng). */
  loop?: LoopGuard
  /** Các message đã gửi cho model ở bước này (sau khi các tool result cũ bị cắt bỏ), lấy từ AI SDK. */
  messages?: readonly ModelMessage[]
}

/** Subagent đứng sau một tool call (xem core/subagents). */
export interface AgentOrigin {
  id: string
  type: string
  description: string
}

export interface ToolImage {
  /** Base64, không có tiền tố data:. */
  data: string
  mediaType: string
}

export interface ToolResult {
  output: string
  title?: string
  /** Ảnh cho các model có thể nhìn thấy ảnh (ảnh chụp màn hình, biểu đồ); model khác nhận một placeholder. */
  images?: ToolImage[]
  /** Payload biểu đồ có cấu trúc mà TUI render thành biểu đồ có màu; không bao giờ gửi cho model. */
  chart?: ChartData
  /**
   * Nội dung đến từ đâu (web host, MCP server), được báo cho model trong một dòng sau
   * output. Chỉ là metadata, không phải đánh giá: nội dung không bị nghi ngờ chỉ vì nó đến từ đó.
   */
  provenance?: string
}

/**
 * Một tool, native hoặc từ MCP. Mọi thứ model có thể gọi đều đi qua hình dạng này,
 * nên vòng lặp agent không bao giờ cần biết tool đến từ đâu.
 */
export interface ToolDef<I = any> {
  /** Tên model nhìn thấy: [A-Za-z0-9_-], tối đa 64 ký tự. */
  name: string
  /** Tên public gốc chính xác của MCP, trước khi SDK làm sạch (sanitize). */
  canonicalName?: string
  description: string
  /**
   * Mô tả dành cho một registry chứa đúng các tool này (kể cả tool deferred), khi mô tả đó
   * nhắc tới tool khác: gợi ý dùng một tool mà lượt này không có sẽ khiến model đi tìm nó.
   * `description` vẫn là văn bản rộng nhất (mọi tool đều có mặt). `mode`: permission mode của cổng kiểm soát,
   * cho tool có văn bản nói rõ thứ gì chạy mà không cần hỏi.
   */
  descriptionFor?: (present: ReadonlySet<string>, mode?: PermissionMode) => string
  /** zod cho tool native, JSON Schema thuần cho tool MCP. */
  input: z.ZodType<I> | JSONSchema7
  /** Tool chỉ đọc có thể chạy song song; mọi tool khác chạy một mình. */
  readOnly: boolean
  /**
   * Phiên bản chỉ đọc của tool này, cùng tên, cho các agent bị giới hạn ở tool chỉ đọc
   * (subagent `@chi-doc`, ultradesk): shell chỉ chạy phép tính số học. Không bao giờ được đăng ký cho
   * agent chính.
   */
  readOnlyVariant?: ToolDef
  /** Mặc định 60s. 0 = không giới hạn thời gian (tool tự theo dõi tiến độ của nó, ví dụ spawn_subagent). */
  timeoutMs?: number
  /**
   * Chạy mà không cần khóa đọc/ghi. Chỉ dành cho tool chờ các tool call khác
   * (spawn_subagent): giữ khóa đọc trong khi một tiến trình con chờ khóa ghi sẽ gây deadlock.
   */
  unlocked?: boolean
  /** Output dài hơn mức này bị cắt (giữ đầu + đuôi) trước khi model nhìn thấy. Mặc định 30 000. */
  maxOutputChars?: number
  /** Tool đến từ đâu, hiển thị trong /tools. */
  source?: string
  /** Kết quả theo envelope của data server, và đánh giá của server về chúng được tin cậy (outcome.ts). */
  sourceEnvelope?: boolean
  /**
   * Thứ tự khi giới hạn tool của provider buộc phải loại bớt một số: giá trị thấp hơn đứng trước. Tool native
   * không có giá trị này (luôn đứng đầu); tool MCP nhận vị trí của server của nó trong config.
   */
  priority?: number
  /**
   * Có thể bị bỏ ra khỏi request cho đến khi model tải nó bằng tool_search (tool MCP,
   * trừ khi server là `alwaysLoad`, và các tool local tùy chọn như biểu đồ). Các tool
   * built-in cốt lõi (load_skill, ask_user, todo_write, tool_search…) không bao giờ bị deferred.
   */
  deferrable?: boolean
  /**
   * Với tool search "auto", chỉ gửi theo tên ngay cả khi số tool deferrable còn ít: một
   * tool local tùy chọn mà các lượt hiếm khi dùng (grep/glob, sessions, doctor, send/stop). Không áp dụng cho biểu đồ:
   * một câu hỏi về biểu đồ mỗi lần sẽ tốn thêm một request (đo đạc ở #296).
   * Các tool deferrable khác chờ đến ngưỡng 40 tool / 10% context.
   */
  deferByDefault?: boolean
  /**
   * Không bao giờ được khai báo, liệt kê là deferred hay được tool_search tìm thấy; nó chỉ tồn tại cho một request
   * khi lượt đó tải trước nó (hoặc lịch sử đã gọi nó). desk_run: chỉ request nào
   * chọn dùng ultradesk mới thấy nó, và nó không bao giờ chiếm chỗ tool khác trong kết quả tìm kiếm.
   */
  onDemand?: boolean
  /** Các từ bổ sung mà tool_search dùng để khớp (MCP `_meta["anthropic/searchHint"]`). */
  searchHint?: string
  /** Nhãn cho người đọc, ví dụ `github · create_issue` (MCP); mặc định là `name`. */
  displayName?: string
  /** Annotation của tool MCP, hiển thị trong /mcp và trong prompt xin phê duyệt. */
  annotations?: { title?: string; destructive?: boolean; openWorld?: boolean }
  /** Annotation theo từng lời gọi cho tool có các lời gọi khác nhau (watchlist_local: chỉ `delete` là phá hủy). */
  annotationsFor?(input: I): ToolDef["annotations"]
  /**
   * Ai có thể chạy tool này mà không cần hỏi. Tool chỉ đọc không bao giờ hỏi. `"never"` miễn hỏi cho một
   * tool không chỉ đọc mà tác động của nó đã được kiểm soát ở chỗ khác (todo_write chỉ sửa
   * danh sách riêng của lượt đó).
   */
  approval?: "never"
  /**
   * Phê duyệt theo từng lời gọi cho một tool mà bình thường được tự do chạy (web_fetch: theo từng domain).
   * Trả về phạm vi cần hỏi (`domain:example.com`), hoặc undefined khi không cần
   * prompt. Các quy tắc "Luôn cho phép" được lưu theo tool và phạm vi.
   */
  askFor?: (input: unknown) => string | undefined
  /**
   * Định danh dùng cho quy tắc "luôn cho phép": dấu vân tay của MCP server (URL hoặc lệnh),
   * để một server của project dùng lại tên đáng tin cậy không thừa hưởng quyền của tên đó.
   */
  permissionScope?: string
  /**
   * Một tác động phụ local do permission mode quản lý: `file` (write_file, edit_file) hoặc
   * `shell`. Ở chế độ chỉ đọc ‖, lời gọi như vậy sẽ hỏi với tùy chọn "chuyển sang ▸".
   */
  effect?: "file" | "shell"
  /**
   * Lời gọi lẽ ra phải hỏi, nhưng nếu viết theo cách khác thì tool chạy nó mà không cần hỏi (shell: phép tính số học
   * ở dạng mà ngữ pháp toán không nhận). Trả về điều cần báo cho model: một lỗi tool, được đọc
   * trước khi hỏi người dùng hoặc bộ phân loại ▸▸. Không được tham khảo khi một quy tắc, một phê duyệt hoặc ▸▸▸
   * đã cho phép lời gọi chạy.
   */
  rewrite?(input: I): string | undefined
  /** Không bao giờ chạy lời gọi này, bất kể mode hay quy tắc (đường dẫn Windows bất thường, xóa thư mục gốc của ổ đĩa). Trả về lý do. */
  blockFor?(input: I): string | undefined
  /** Các kiểm tra không cần phê duyệt (không tìm thấy old_string, file chưa được đọc): lỗi được gửi cho model trước khi hỏi bất kỳ ai. */
  validate?(input: I): Promise<string | undefined>
  /** Thứ người dùng phê duyệt: một dòng tiêu đề và, với thao tác ghi, bản diff. */
  preview?(input: I): Promise<ApprovalPreview | undefined>
  /** Thứ mà các quy tắc deny/ask có `pattern` khớp vào: đường dẫn đích (tool file) hoặc lệnh (shell). */
  subject?(input: I): string | undefined
  /**
   * ▸▸ gửi lời gọi này tới bộ phân loại dù nó chỉ đọc: việc tự nhận là chỉ đọc là của chính
   * tool (readOnlyHint của một MCP server), không phải điều OpenTrading đã kiểm tra. Theo từng lời gọi cho một
   * tool có các lời gọi khác nhau (read_mcp_resource: mọi server trừ data server).
   */
  autoReview?: boolean | ((input: I) => boolean)
  /**
   * MCP server mà lời gọi này gửi tới, cho tool nhận nó làm tham số (read_mcp_resource);
   * tên và mức tin cậy là của MCP manager, không phải của tham số. Các tool MCP khác: mcpServerOf.
   */
  mcpServer?(input: I): { server: string; trusted: boolean } | undefined
  /** auto mode ▸▸ có thể chạy lời gọi này mà không cần bộ phân loại (file mới hoặc file do lần chạy này tạo ra; lệnh shell chỉ đọc). */
  autoSafe?(input: I): Promise<boolean>
  /** Phê duyệt theo session được chia sẻ giữa các tool cùng nhóm ("thư mục này, session này" bao gồm write_file và edit_file). */
  approvalGroup?: string
  /** Không bao giờ được giao cho subagent, bất kể danh sách tool của loại subagent đó nói gì (lịch sử session: nó đọc mọi session đã lưu). */
  mainAgentOnly?: boolean
  /**
   * Chạy trước bước phê duyệt, timeout và khóa — để chờ người dùng (ask_user),
   * việc này không được tính vào thời gian chạy và cũng không được giữ khóa. Kết quả của nó đến `execute` dưới dạng
   * `ctx.prepared`.
   */
  prepare?(input: I, ctx: ToolContext): Promise<unknown>
  /** Nhãn ngắn cho TUI, ví dụ `current_time()` hoặc `add 2 + 3`. */
  summarize?(input: I): string
  execute(input: I, ctx: ToolContext): Promise<string | ToolResult>
}

export interface ApprovalPreview {
  /** ví dụ `D:\Dau-tu\ke-hoach-FPT.md (mới, 42 dòng)`. */
  title: string
  diff?: DiffLine[]
  added?: number
  removed?: number
}

/** `source` của các tool local tùy chọn của OpenTrading (biểu đồ, watchlist, sessions): deferrable, không phải MCP. */
export const LOCAL_SOURCE = "local"

export const DEFAULT_TIMEOUT_MS = 60_000
export const DEFAULT_MAX_OUTPUT_CHARS = 30_000
