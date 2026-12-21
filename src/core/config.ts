import type { DeskSize } from "./desk/types"
import type { Effort, SavedEfforts } from "./effort"
import { configFile } from "./paths"
import type { ProviderId } from "./providers"
import { readJson, updateJson } from "./store"
import type { AutoModeConfig } from "./permission/auto/rules"
import type { OpenRouterRoutingConfig } from "./openrouter-routing"

export interface Config {
  provider?: ProviderId
  model?: string
  /**
   * Bộ nhớ: "none" (mặc định) hoặc "notebook" (memory v5.1, memory.db). "file" là bộ nhớ cũ đã bị gỡ bỏ, được đọc
   * thành "notebook" (memoryChoiceOf) và được TUI ghi lại lúc khởi động. `cards`: thẻ gợi ý (spec 007),
   * bật trừ khi là false; chỉ dùng với notebook.
   */
  memory?: { provider?: "none" | "file" | "notebook"; cards?: boolean; cardsAutoSave?: boolean }
  /** `exportDir`: thư mục trong workspace chứa kết quả dữ liệu dạng `<ref>.json` (mặc định: thư mục tạm của session). */
  results?: { exportDir?: string }
  /**
   * Quyền (core/permission): `allow` = các câu trả lời "luôn cho phép"; `deny` / `ask` = các luật
   * người dùng tự viết tay (tên tool có `*`, `pattern` tùy chọn trên đường dẫn hoặc lệnh);
   * `defaultMode` = chế độ mà một session bắt đầu (mặc định "read-only").
   */
  permissions?: {
    allow?: { tool: string; scope: string; pattern?: string }[]
    deny?: { tool: string; pattern?: string }[]
    ask?: { tool: string; pattern?: string }[]
    defaultMode?: "read-only" | "ask" | "auto"
    /** Lời giải thích một lần về ▸▸ auto mode đã được hiện. */
    autoAcknowledged?: boolean
  }
  /**
   * Bộ phân loại của ▸▸ auto mode (core/permission/auto): model của nó (không đặt = model của session) và
   * các danh sách luật (environment / allow / soft_deny / hard_deny; "$defaults" giữ các luật
   * có sẵn). Chỉ đọc từ đây, không bao giờ từ thư mục dự án.
   */
  autoMode?: AutoModeConfig
  /**
   * Nạp tool trì hoãn. "auto" (mặc định): các tool có thể trì hoãn (MCP và các tool có sẵn
   * tùy chọn: biểu đồ, web, watchlist…) chỉ được gửi tên, và được nạp bằng
   * tool_search, khi chúng chiếm hơn 10% context hoặc số lượng nhiều hơn
   * `toolSearchMinTools`. "on": luôn trì hoãn. "off": gửi tất cả (tối đa 128).
   */
  toolSearch?: "auto" | "on" | "off"
  /** Số tool có thể trì hoãn mà vượt quá thì "auto" sẽ trì hoãn. Mặc định 40. */
  toolSearchMinTools?: number
  /**
   * "auto" (mặc định): trước một lượt sẽ vượt ngưỡng (`autoCompactPercent`), cắt bớt
   * các tool result cũ và, nếu vẫn cần, tóm tắt phần đầu cuộc hội thoại (1 request).
   * "off": chỉ /compact làm việc đó.
   */
  autoCompact?: "auto" | "off"
  /**
   * Ngưỡng tự động nén, tính bằng % của cửa sổ context trừ phần dự trữ cho câu trả lời
   * (min(giới hạn đầu ra, 20k)). 50–95, mặc định 95: khoảng 93% của cửa sổ 1M.
   */
  autoCompactPercent?: number
  /**
   * Nén khi bạn vắng mặt (idle compaction của Claude Code): một cuộc hội thoại có ít nhất
   * `minTokens` (mặc định 200 000) bị bỏ không trong `minutes` (mặc định 15, 0 = tắt) sẽ được tóm tắt ở
   * nền (1 request), để tin nhắn tiếp theo không phải gửi lại toàn bộ khi
   * prompt cache của provider đã hết hạn. Tắt khi `autoCompact` là "off".
   */
  idleCompact?: { minutes?: number; minTokens?: number }
  /**
   * Chi tiết TUI (mặc định bật): `tips`, một mẹo dưới dòng đang làm việc trong các lượt dài;
   * `terminalNotify`, thông báo trên desktop khi một lượt kết thúc hoặc chờ bạn trong lúc
   * terminal ở nền, và vòng tiến trình trên tab. `scrollSpeed`: số dòng chat mỗi
   * nấc con lăn chuột (mặc định 5); `scrollAcceleration`: thay vào đó tăng tốc khi con lăn quay nhanh
   * (1 dòng mỗi nấc chậm, tới 6×). `askEffort`: sau khi chọn trong /model một model có nhiều hơn một
   * mức effort, hỏi mức trước khi chuyển (mặc định bật).
   * `pasteBurst` (mặc định tắt, #353): với terminal không có bracketed paste, một phím Enter xuất hiện
   * giữa các phím được gõ nhanh hơn mức người nào gõ được (một lần dán do terminal gõ ra) sẽ thêm một dòng
   * thay vì gửi, khi có thêm phím theo sau trong vòng 30 ms. Mặc định tắt cho tới khi được kiểm tra trên
   * terminal thật và với bộ gõ Telex/VNI.
   */
  ui?: { tips?: boolean; terminalNotify?: boolean; scrollSpeed?: number; scrollAcceleration?: boolean; askEffort?: boolean; pasteBurst?: boolean }
  /**
   * Phiên bản mới (chỉ với bản cài binary): `check` (mặc định bật) tra bản phát hành mới nhất tối đa
   * mỗi ngày một lần khi TUI mở và hiện một toast nhắc chạy `opentrading update`.
   * OPENTRADING_DISABLE_UPDATE_CHECK=1 cũng tắt nó.
   */
  update?: { check?: boolean }
  /**
   * Session đã lưu. `images` (mặc định bật): ảnh bạn đính kèm được giữ cạnh file session
   * (`<session>.images/`, chỉ bạn đọc được ở nơi hệ điều hành có quyền file), để `--resume` trả
   * chúng lại cho model; khi tắt, session giữ một chỗ giữ chỗ thay cho chúng, như trước đây (#344).
   */
  sessions?: { images?: boolean }
  /**
   * Giới hạn, tính bằng token, của cửa sổ context dùng cho ngưỡng và ctx %. Không đặt (mặc định):
   * toàn bộ cửa sổ của model (models.dev `limit.input`, nếu không thì `limit.context`). Gói miễn phí
   * của Gemini nhận tối đa 250k token đầu vào mỗi phút, nên request lớn hơn luôn thất bại ở đó:
   * đặt khoảng 200000.
   */
  compactWindow?: number
  /**
   * Subagent (spawn_subagent). `maxConcurrent`: số subagent chạy cùng lúc, tính cả tiền cảnh và
   * nền (mặc định 10, không có trần); số dư ra chờ tới lượt. `provider` +
   * `model`: model của chúng; không đặt = model của session. `"auto"` = harness chọn một model nhỏ,
   * rẻ, dùng được tool trong các provider đã kết nối (xem model-pick.ts). `idleMs`:
   * một lần chạy không có tiến triển (không có sự kiện, không chờ người dùng) trong khoảng này thì bị dừng;
   * mặc định 300000 (5 phút), giá trị dưới 1000 bị bỏ qua. `effort`: mức effort suy luận
   * của chúng khi loại agent không đặt; không đặt = `effort` bên dưới.
   */
  subagents?: { maxConcurrent?: number; idleMs?: number; provider?: string; model?: string; effort?: Effort }
  /**
   * Effort suy luận theo từng model (effort.ts savedEffort): provider id → model id → off | low |
   * medium | high | xhigh | max | "auto". Chỉ lưu các mức mà model nhận; model không có
   * mục nào chạy auto (hoặc `effort` bên dưới khi nó có đúng mức đó).
   */
  efforts?: SavedEfforts
  /**
   * Mức effort chung kiểu cũ cho mọi model. Vẫn được đọc, cho model không có mục riêng trong
   * `efforts`, nhưng chỉ khi model có đúng mức này: nó không bao giờ bị hạ xuống.
   */
  effort?: Effort
  /**
   * Model cho các lời gọi phụ: tìm kiếm gốc của provider (web_search), đọc một trang theo một
   * prompt (web_fetch) và tiêu đề session. Không đặt: model của session. Model rẻ giúp tiết kiệm quota.
   */
  webModel?: { provider?: string; model?: string }
  /** Tắt trừ khi là true: gửi truy vấn tìm kiếm tới các MCP server Exa và Parallel được host sẵn (bên thứ ba). */
  webSearchHostedMcp?: boolean
  /**
   * Số bước model mỗi lượt (mỗi bước = một lời gọi model có thể chạy nhiều tool
   * song song). Mặc định: không giới hạn — lượt kết thúc khi model ngừng gọi tool.
   * Đặt một số để giới hạn; khi đó bước cuối bị buộc phải trả lời. Subagent giữ
   * giới hạn riêng theo loại (`agents/*.md` maxSteps, mặc định 8).
   */
  maxSteps?: number
  /**
   * Ultradesk (docs/desk.md): `size` small | medium | large | unrestricted (mặc định small);
   * `maxAgents` trần cứng mỗi lần chạy (100); `maxConcurrent` số agent của một lần chạy cùng lúc (3);
   * `maxRequests` trần cứng số request model mỗi lần chạy (không có); `warnRequests` cảnh báo khi vượt (150);
   * `effort` / `provider` + `model` cho các desk agent (mặc định: như subagent); `keyword`
   * false tắt từ khóa ultradesk; `alwaysOn` khởi động session ở chế độ desk;
   * `staggerMs` giãn cách cache (3000, 0 = tắt); `approved` các playbook chạy không cần
   * thẻ phê duyệt khi request đã chọn tham gia.
   */
  desk?: {
    size?: DeskSize
    maxAgents?: number
    maxConcurrent?: number
    maxRequests?: number
    warnRequests?: number
    effort?: Effort
    provider?: string
    model?: string
    keyword?: boolean
    alwaysOn?: boolean
    staggerMs?: number
    /** Các playbook được duyệt bằng "không hỏi lại": request đã chọn tham gia chạy chúng mà không cần thẻ. */
    approved?: string[]
  }
  /**
   * Định tuyến provider của OpenRouter (openrouter-routing.ts): `routing` ánh xạ một model id sang khối
   * `provider` của OpenRouter (`order`, `allow_fallbacks`, `quantizations`, …); `"*"` áp dụng cho mọi
   * model OpenRouter và khối riêng của một model thắng theo từng key. Được gửi kèm mọi request tới
   * model đó: agent chính, subagent, nén, tiêu đề, lời gọi web phụ và bộ duyệt auto mode.
   */
  openrouter?: {
    routing?: OpenRouterRoutingConfig
    /**
     * Các model Claude (`anthropic/…`) qua Anthropic Messages API của OpenRouter, vốn hỗ trợ trì hoãn tool
     * gốc (tools/native-deferral.ts); bật trừ khi là `false`, khi đó quay về Chat Completions.
     */
    messagesApi?: boolean
  }
  /** Các thư mục workspace bổ sung được giữ qua các session (`/add-dir <thư mục> --luu`). */
  workspace?: { dirs?: string[] }
  /**
   * Thư mục tạm của session trong %TEMP% (core/fs/scratch.ts); bật trừ khi `enabled: false`.
   * `warnMB`: cảnh báo dung lượng dưới câu trả lời (mặc định 1024, 0 = không bao giờ); `keepDays`: thư mục
   * session không được động tới trong khoảng này bị xóa lúc khởi động (mặc định 30, 0 = không bao giờ).
   */
  scratchpad?: { enabled?: boolean; warnMB?: number; keepDays?: number }
  /**
   * Shell tool. `sandbox` (mặc định tắt, #352): mọi lệnh shell chạy trong sandbox của hệ điều hành, không có
   * mạng, chỉ ghi trong workspace và thư mục tạm (bubblewrap trên Linux, sandbox-exec trên
   * macOS; Windows: không cô lập, chỉ cảnh báo). Khuyên dùng với `--yolo`. Mặc định tắt vì
   * nó làm hỏng các lệnh tải về hoặc cài đặt, và trên Linux cần bubblewrap. Giống `--sandbox`.
   */
  shell?: { sandbox?: boolean }
}

export const loadConfig = () => readJson<Config>(configFile(), {})

/**
 * Gộp `patch` vào config.json. Đọc-sửa-ghi chạy tuần tự trong tiến trình này và
 * dưới một file khóa giữa các tiến trình (file-lock.ts): các lần lưu đồng thời của các key khác nhau đều
 * được ghi; riêng lệnh đổi tên nguyên tử trong writeJson chỉ ngăn được file ghi dở.
 * Một patch dạng hàm được tính từ config như nó đang có bên trong khóa: dùng nó để đổi
 * một phần của object lồng nhau (`(c) => ({ desk: { ...c.desk, approved } })`) mà không làm mất
 * thay đổi đã lưu kể từ lần cuối nơi gọi đọc file.
 */
export function saveConfig(patch: Partial<Config> | ((current: Config) => Partial<Config>)): Promise<Config> {
  // Một config.json tồn tại nhưng không đọc được thì bị từ chối, không bị thay bằng riêng patch.
  return updateJson<Config>(configFile(), {}, (current) => ({ ...current, ...(typeof patch === "function" ? patch(current) : patch) }))
}

/** Bộ nhớ mà config chỉ định. Bộ nhớ cũ đã gỡ ("file") được đọc thành notebook; mọi giá trị khác là tắt. */
export function memoryChoiceOf(config: Config): "none" | "notebook" {
  const provider = config.memory?.provider
  return provider === "notebook" || provider === "file" ? "notebook" : "none"
}

/** Công tắc thẻ gợi ý của notebook (spec 007): bật trừ khi được đặt tắt. */
export const cardsSwitchOn = (config: Config) => config.memory?.cards !== false

/**
 * `memory.cardsAutoSave` (tắt trừ khi là true; issue #307, #309 C2): một thẻ ràng buộc hoặc phong cách mà luật của nó
 * chính là lời của người dùng trong lượt này, nguyên văn (cards/check.ts `verbatim`), được lưu ngay thay vì
 * chờ form. Luật mà model đã diễn đạt lại, và mọi thẻ bài học, vẫn chờ người dùng.
 */
export const cardsAutoSave = (config: Config) => config.memory?.cardsAutoSave === true

/** Thẻ gợi ý đang bật: notebook được chọn và công tắc của nó không tắt. */
export const cardsEnabled = (config: Config) => memoryChoiceOf(config) === "notebook" && cardsSwitchOn(config)

/** Sandbox shell cho session này: flag `--sandbox`, hoặc `shell.sandbox: true` trong config. */
export const shellSandboxOn = (config: Config, flag?: boolean) => flag === true || config.shell?.sandbox === true
