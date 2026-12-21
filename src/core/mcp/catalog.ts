import { isRemote, type Scope, type ServerConfig } from "./config"

/** Nơi server dữ liệu thị trường OpenTrading chạy. */
const DATA_HOST = "opentrading-mcp-web.onrender.com"

/**
 * Các MCP server phổ biến được đề xuất trong /mcp dưới mục "Có sẵn". Chúng **mặc định tắt**: không có gì
 * ở đây được ghi vào config hay kết nối cho đến khi người dùng bật một mục. Việc bật sẽ ghi
 * config của mục đó vào ~/.opentrading/mcp.json (gộp vào) và secret của nó vào mcp-auth.json.
 *
 * Các URL remote đã kiểm tra ngày 2026-10-02 bằng `opentrading mcp debug` (initialize → 401 +
 * metadata OAuth; GitHub không có đăng ký client động, vì thế dùng PAT).
 */

export interface CatalogEntry {
  /** Tên server dùng trong config và trong tên tool (`mcp__<id>__…`). */
  id: string
  name: string
  description: string
  /** Cách người dùng đăng nhập. */
  auth: "none" | "oauth" | "token"
  /** Một token người dùng dán vào; được lưu như secret và được tham chiếu dưới dạng `${env}`. */
  secret?: { env: string; label: string; url?: string }
  /** Một chương trình phải được cài đặt (được kiểm tra trước khi bật). */
  requires?: { command: string; hint: string }
  /** Một thư mục người dùng chọn (filesystem). */
  folder?: { label: string }
  build(input: { folder?: string }): ServerConfig
}

const NODE_HINT = "Cần Node.js (npx): https://nodejs.org"
const UV_HINT = "Cần uv (uvx): https://docs.astral.sh/uv/getting-started/installation/"

export const MCP_CATALOG: CatalogEntry[] = [
  {
    id: "context7",
    name: "Context7",
    description: "Tài liệu và ví dụ code mới nhất của các thư viện lập trình.",
    auth: "none",
    build: () => ({ type: "http", url: "https://mcp.context7.com/mcp" }),
  },
  {
    id: "github",
    name: "GitHub",
    description: "Đọc/ghi repository, issue, pull request.",
    auth: "token",
    secret: {
      env: "GITHUB_PAT",
      label: "GitHub Personal Access Token",
      url: "https://github.com/settings/personal-access-tokens/new",
    },
    build: () => ({
      type: "http",
      url: "https://api.githubcopilot.com/mcp/",
      headers: { Authorization: "Bearer ${GITHUB_PAT}" },
    }),
  },
  {
    id: "notion",
    name: "Notion",
    description: "Tìm, đọc và cập nhật trang, database Notion.",
    auth: "oauth",
    build: () => ({ type: "http", url: "https://mcp.notion.com/mcp" }),
  },
  {
    id: "linear",
    name: "Linear",
    description: "Issue, project và chu kỳ trên Linear.",
    auth: "oauth",
    build: () => ({ type: "http", url: "https://mcp.linear.app/mcp" }),
  },
  {
    id: "sentry",
    name: "Sentry",
    description: "Lỗi và sự cố ứng dụng trên Sentry.",
    auth: "oauth",
    build: () => ({ type: "http", url: "https://mcp.sentry.dev/mcp" }),
  },
  {
    id: "atlassian",
    name: "Atlassian (Jira, Confluence)",
    description: "Issue Jira và trang Confluence.",
    auth: "oauth",
    build: () => ({ type: "sse", url: "https://mcp.atlassian.com/v1/sse" }),
  },
  {
    id: "playwright",
    name: "Playwright",
    description: "Điều khiển trình duyệt: mở trang, click, điền form, chụp màn hình.",
    auth: "none",
    requires: { command: "npx", hint: NODE_HINT },
    build: () => ({ command: "npx", args: ["-y", "@playwright/mcp@latest"] }),
  },
  {
    id: "filesystem",
    name: "Filesystem",
    description: "Đọc/ghi file trong một thư mục bạn chọn (chỉ thư mục đó).",
    auth: "none",
    requires: { command: "npx", hint: NODE_HINT },
    folder: { label: "Thư mục cho phép truy cập" },
    build: ({ folder }) => ({ command: "npx", args: ["-y", "@modelcontextprotocol/server-filesystem", folder ?? "."] }),
  },
  {
    id: "fetch",
    name: "Fetch",
    description: "Tải một trang web và chuyển thành markdown.",
    auth: "none",
    requires: { command: "uvx", hint: UV_HINT },
    build: () => ({ command: "uvx", args: ["mcp-server-fetch"] }),
  },
  {
    id: "opentrading",
    name: "OpenTrading data",
    description: "Dữ liệu thị trường Việt Nam: giá, BCTC, dòng tiền, tin tức (cần token).",
    auth: "token",
    secret: { env: "OPENTRADING_MCP_TOKEN", label: "Token (xin người quản lý server)" },
    build: () => ({
      type: "http",
      url: `https://${DATA_HOST}/mcp`,
      headers: { Authorization: "Bearer ${OPENTRADING_MCP_TOKEN}" },
      // Gói miễn phí của Render khởi động nguội mất 20–40s.
      startupTimeoutMs: 60_000,
      toolTimeoutMs: 180_000,
    }),
  },
]

/**
 * Server dữ liệu thị trường OpenTrading, do người dùng cấu hình (phạm vi global) tại địa chỉ
 * đã biết của nó: ▸▸ auto mode tin readOnlyHint của các tool của nó. Hint của bất kỳ server nào khác
 * chỉ là điều server đó tự nói về mình, nên các lời gọi "read-only" của nó vẫn đi qua bộ phân loại.
 */
export function isDataServer(scope: Scope, config: ServerConfig | undefined) {
  if (scope !== "global" || !config || !isRemote(config)) return false
  try {
    return new URL(config.url).hostname.toLowerCase() === DATA_HOST
  } catch {
    return false
  }
}

/** Các mục catalog mà người dùng chưa cấu hình (theo tên server). */
export function availableCatalog(configured: string[]) {
  const taken = new Set(configured)
  return MCP_CATALOG.filter((e) => !taken.has(e.id))
}

/** Chương trình bắt buộc của mục đó có trên PATH hay không. */
export function missingRequirement(entry: CatalogEntry): string | undefined {
  if (!entry.requires) return undefined
  return Bun.which(entry.requires.command) ? undefined : entry.requires.hint
}
