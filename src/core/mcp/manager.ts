import path from "node:path"
import { UnauthorizedError } from "@modelcontextprotocol/sdk/client/auth.js"
import { Client } from "@modelcontextprotocol/sdk/client/index.js"
import { appVersion } from "../build-info"
import { SSEClientTransport, SseError } from "@modelcontextprotocol/sdk/client/sse.js"
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js"
import { StreamableHTTPClientTransport, StreamableHTTPError } from "@modelcontextprotocol/sdk/client/streamableHttp.js"
import type { Transport } from "@modelcontextprotocol/sdk/shared/transport.js"
import {
  CallToolResultSchema,
  ErrorCode,
  McpError,
  PromptListChangedNotificationSchema,
  ResourceListChangedNotificationSchema,
  ToolListChangedNotificationSchema,
} from "@modelcontextprotocol/sdk/types.js"
import { z } from "zod"
import type { JSONSchema7 } from "@ai-sdk/provider"
import { Limiter } from "../subagents/limiter"
import type { ToolRegistry } from "../tools/registry"
import {
  configFiles,
  deleteServer,
  putServer,
  setServerEnabled,
  DEFAULT_MAX_CONCURRENT,
  DEFAULT_STARTUP_TIMEOUT_MS,
  DEFAULT_TOOL_TIMEOUT_MS,
  expandConfig,
  exposure,
  isRemote,
  loadServers,
  type RemoteConfig,
  type Scope,
  type ServerConfig,
  type ServerEntry,
  toolAllowed,
} from "./config"
import { ServerBreaker, type BreakerEvent } from "./breaker"
import { isDataServer } from "./catalog"
import { blockToParts, resultToOutput } from "./convert"
import { MAX_MODEL_ERROR, McpModelError, modelErrorText } from "./errors"
import { serverPrefix, toolName } from "./naming"
import { McpOAuthProvider, NeedsAuthError, oauthStatus, openBrowser, startCallbackServer } from "./oauth"
import { clearOAuth, secretEnv, setSecretEnv } from "./secrets"
import { fingerprint, TrustStore, trustKey } from "./trust"

export type McpState = "connecting" | "connected" | "failed" | "disabled" | "untrusted" | "needs-auth"
export type McpTransportKind = "stdio" | "http" | "sse"

export interface McpServerStatus {
  name: string
  scope: Scope
  /** Transport đã cấu hình; với `http` nó thành `sse` khi server chỉ nói SSE. */
  transport: McpTransportKind
  state: McpState
  error?: string
  /** Tên tool mà model nhìn thấy. */
  tools: string[]
  /** Các tool server cung cấp nhưng bị `enabledTools`/`disabledTools` ẩn đi. */
  hiddenTools: number
  /** Các danh sách server trả về vượt quá giới hạn của OpenTrading (MAX_MCP_TOOLS / MAX_MCP_PROMPTS): bị cắt tại đó. */
  capped?: ("tools" | "prompts")[]
  /** File config mà server đến từ đó. */
  file: string
  /** Thứ nó chạy hoặc kết nối tới — hiển thị trước khi người dùng phê duyệt một server của project. */
  target: string
  /** Server từ xa: có được dùng OAuth hay không (không có header Authorization tĩnh, `oauth` không phải false). */
  oauth: boolean
  /** Tên header, khóa env và các `${VAR}` mà server nhận được khi đã được phê duyệt. */
  exposure: ReturnType<typeof exposure>
  /** Các prompt (workflow) server cung cấp; TUI hiển thị chúng dưới dạng /server:prompt. */
  prompts: McpPromptInfo[]
  /** Server có cung cấp resource hay không (đọc qua list/read_mcp_resource). */
  resources: boolean
  /** `instructions` của server từ initialize (có giới hạn), gửi cho model trong system. */
  instructions?: string
}

export interface McpPromptInfo {
  name: string
  description?: string
  arguments: { name: string; description?: string; required?: boolean }[]
}

/**
 * Giới hạn cho các danh sách mà MCP server gửi. Chúng cũng chặn khối lượng validate: zod >= 4.6.6 kiểm tra
 * `.max` trước khi parse các phần tử, nên một mảng quá cỡ thất bại ngay thay vì tạo
 * một issue cho mỗi phần tử sai (GHSA-mrhx-c7xc-m3w5). Giới hạn danh sách cũng chặn các vòng lặp phân trang.
 */
export const MAX_MCP_TOOLS = 2048
export const MAX_MCP_PROMPTS = 512
export const MAX_MCP_RESOURCES = 1000
const MAX_MCP_ITEMS = 256

/**
 * `tools/list` được parse lỏng: một tool có `outputSchema` lạ (hoặc thiếu một trường)
 * không được làm cả server không dùng được, như schema chặt của SDK sẽ làm.
 */
const LooseToolList = z
  .object({
    tools: z.array(
      z
        .object({
          name: z.string(),
          description: z.string().optional(),
          inputSchema: z.unknown().optional(),
          annotations: z
            .object({
              title: z.string().optional(),
              readOnlyHint: z.boolean().optional(),
              destructiveHint: z.boolean().optional(),
              openWorldHint: z.boolean().optional(),
            })
            .passthrough()
            .optional(),
        })
        .passthrough(),
    ).max(MAX_MCP_TOOLS),
    nextCursor: z.string().optional(),
  })
  .passthrough()

const LoosePromptList = z
  .object({
    prompts: z.array(
      z
        .object({
          name: z.string(),
          description: z.string().optional(),
          arguments: z
            .array(z.object({ name: z.string(), description: z.string().optional(), required: z.boolean().optional() }).passthrough())
            .max(MAX_MCP_ITEMS)
            .optional(),
        })
        .passthrough(),
    ).max(MAX_MCP_PROMPTS),
    nextCursor: z.string().optional(),
  })
  .passthrough()

const LooseResourceList = z
  .object({
    resources: z.array(
      z.object({ uri: z.string(), name: z.string().optional(), description: z.string().optional(), mimeType: z.string().optional() }).passthrough(),
    ).max(MAX_MCP_RESOURCES),
    nextCursor: z.string().optional(),
  })
  .passthrough()

const LooseReadResource = z
  .object({
    contents: z.array(
      z.object({ uri: z.string(), mimeType: z.string().optional(), text: z.string().optional(), blob: z.string().optional() }).passthrough(),
    ).max(MAX_MCP_ITEMS),
  })
  .passthrough()

const LooseGetPrompt = z
  .object({
    description: z.string().optional(),
    messages: z.array(z.object({ role: z.string(), content: z.object({ type: z.string() }).passthrough() }).passthrough()).max(MAX_MCP_ITEMS),
  })
  .passthrough()

/** Các tool native cho resource MCP; được đăng ký khi có ít nhất một server cung cấp resource. */
export const RESOURCE_TOOLS = ["list_mcp_resources", "read_mcp_resource"] as const


interface Live {
  client: Client
  transport: Transport
  kind: McpTransportKind
  /** Coi kết nối này là đã chết: quên nó đi và bắt đầu kết nối lại. */
  drop?: () => void
}

export interface McpManagerOptions {
  /** Chỉ dùng cho eval: ngưỡng breaker và nơi nhận sự kiện. */
  breakerThreshold?: number
  onBreakerEvent?: (server: string, event: BreakerEvent) => void
  home: string
  cwd: string
  trustFile: string
  /** Khoảng chờ giữa các lần thử kết nối lại sau khi server từ xa rớt; giá trị cuối lặp lại cho tới khi nó trở lại. */
  reconnectDelaysMs?: number[]
  /** Khoảng chờ giữa các lần retry một tool call chỉ-đọc bị lỗi do server rớt hoặc quá tải. */
  callRetryDelaysMs?: number[]
  /** Thời gian các lần gọi tới server đang lỗi bị từ chối trước khi một lần gọi thử lại nó (breaker.ts). */
  breakerOpenMs?: number
  /** Đồng hồ của breaker; test thay thế nó. */
  breakerNow?: () => number
  /** Khoảng chờ giữa các lần retry initialize khi gặp lỗi tạm thời (mạng, 429, 5xx). */
  retryDelaysMs?: number[]
  /** Mở URL OAuth; test thay thế nó. */
  openBrowser?: (url: string) => boolean
  /** Đứng thay cho kết nối của server (các câu trả lời đã ghi lại của một eval); `real` tạo kết nối bình thường. */
  transport?: (server: string, real: () => Transport) => Transport
}

/**
 * Windows cần các biến này để tiến trình con tìm được `.cmd`/`.exe` (npx, uvx) và tìm
 * các thư mục temp/program; allowlist riêng của SDK bỏ chúng ra. Không biến nào chứa secret.
 */
const WINDOWS_EXTRA_ENV = ["PATHEXT", "COMSPEC", "WINDIR", "TMP", "ProgramData", "ProgramFiles(x86)"]

const MAX_DESCRIPTION = 2048
/** Cùng giới hạn như Claude Code cho `instructions` của một server. */
export const MAX_INSTRUCTIONS = 2048
/** Được nối vào instructions bị cắt tại MAX_INSTRUCTIONS (/context đánh dấu chúng). */
export const INSTRUCTIONS_CUT_MARK = "… [cut]"
const SEARCH_HINT_META = "anthropic/searchHint"
const ALWAYS_LOAD_META = "anthropic/alwaysLoad"

/**
 * Những gì tool search đọc từ một MCP tool: mô tả của nó, gợi ý tìm kiếm của server và
 * việc nó có được hoãn (defer) hay không. Dùng chung với routing eval offline, để nó chấm điểm
 * catalog đúng như một session thật.
 */
export function mcpToolFields(
  server: string,
  tool: { name: string; description?: string; _meta?: Record<string, unknown> },
  alwaysLoad?: boolean,
) {
  const meta = tool._meta ?? {}
  const hint = typeof meta[SEARCH_HINT_META] === "string" ? (meta[SEARCH_HINT_META] as string).replace(/\s+/g, " ").trim().slice(0, 200) : undefined
  return {
    // Quy ước của Claude Code: server đánh dấu các tool cốt lõi để bỏ qua việc hoãn.
    deferrable: !alwaysLoad && meta[ALWAYS_LOAD_META] !== true,
    searchHint: hint || undefined,
    description: (tool.description ?? `Tool ${tool.name} of MCP server ${server}.`).slice(0, MAX_DESCRIPTION),
  }
}

function capInstructions(text: string | undefined) {
  const trimmed = text?.trim()
  if (!trimmed) return undefined
  return trimmed.length > MAX_INSTRUCTIONS ? trimmed.slice(0, MAX_INSTRUCTIONS) + INSTRUCTIONS_CUT_MARK : trimmed
}
const LOGIN_TIMEOUT_MS = 5 * 60_000
const RETRYABLE_STATUS = new Set([408, 429, 500, 502, 503, 504])
/** Thời gian chờ lâu nhất mà retry_after của server có thể yêu cầu cho một lần gọi; quá mức đó lần gọi thất bại ngay. */
const MAX_RETRY_AFTER_MS = 30_000

const MAX_ERROR = 1000

/**
 * Văn bản lỗi một dòng, có giới hạn độ dài. Proxy và host PaaS (Render, Cloudflare) trả lời một server nguội
 * hoặc quá tải bằng cả một trang HTML, mà SDK đưa nguyên văn vào message:
 * giữ phần đứng trước nó cùng tiêu đề trang.
 */
export function cleanErrorText(text: string): string {
  const html = text.search(/<!doctype html|<html[\s>]/i)
  let out = text
  if (html >= 0) {
    const title = text.match(/<title[^>]*>([^<]*)<\/title>/i)?.[1]?.trim()
    out = `${text.slice(0, html).trim()} [trang HTML${title ? ` "${title}"` : ""}]`
  }
  out = out.replace(/\s+/g, " ").trim()
  return out.length > MAX_ERROR ? out.slice(0, MAX_ERROR) + "…" : out
}

const errorText = (error: unknown) => cleanErrorText(error instanceof Error ? error.message : String(error))
const rawMessage = (error: unknown) => (error instanceof Error ? error.message : String(error))

/**
 * Chạy một MCP tool hướng tới model và làm cho mọi thứ nó ném ra an toàn với model (#326): các lỗi
 * do ta tự viết đi qua nguyên vẹn; mọi thứ khác (stack trace của server stdio, lỗi JSON-RPC,
 * một câu trả lời HTTP không retry được kèm trang HTML) trở thành một dòng tiếng Anh ngắn
 * giữ lại các mã của nó.
 */
async function forModel<T>(server: string | undefined, signal: AbortSignal, run: () => Promise<T>): Promise<T> {
  try {
    return await run()
  } catch (error) {
    if (signal.aborted || error instanceof McpModelError) throw error
    const prefix = server ? `MCP server "${server.slice(0, 40)}" failed: ` : "MCP resources failed: "
    throw new McpModelError(prefix + modelErrorText(rawMessage(error), { status: httpStatus(error), max: MAX_MODEL_ERROR - prefix.length }))
  }
}

/** Phía model của một lỗi xác thực; panel /mcp nhận authHint tiếng Việt. */
function authForModel(name: string, error: unknown) {
  const status = httpStatus(error)
  return `MCP server "${name}" rejected the credentials${status ? ` (HTTP ${status})` : ""}: the user must sign in again or fix the token in /mcp. Do not call this server's tools again this turn; answer with the data you have and state what is missing.`
}
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

class TimeoutError extends Error {}

function withTimeout<T>(promise: Promise<T>, ms: number, message: string): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined
  const expired = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new TimeoutError(message)), ms)
  })
  return Promise.race([promise, expired]).finally(() => clearTimeout(timer))
}

function httpStatus(error: unknown): number | undefined {
  if (error instanceof StreamableHTTPError || error instanceof SseError) return error.code
  return undefined
}

function isAuthError(error: unknown) {
  const status = httpStatus(error)
  return error instanceof UnauthorizedError || error instanceof NeedsAuthError || status === 401 || status === 403
}

/** Một lỗi 429 do hết quota trong ngày (opentrading-mcp `quota_exceeded`): không retry nào giúp được trước khi quota được đặt lại. */
function isQuotaExceeded(error: unknown) {
  return httpStatus(error) === 429 && /"error"\s*:\s*"quota_exceeded"/.test(errorText(error))
}

/**
 * Thời gian một lỗi 429/503 yêu cầu ta chờ, lấy từ JSON body mà SDK đưa vào message
 * (`{"error":"rate_limited","retry_after":12}`). SDK không giữ header của response, nên một
 * server chỉ gửi header Retry-After sẽ nhận back-off thông thường.
 */
function retryAfterMs(error: unknown) {
  const status = httpStatus(error)
  if (status !== 429 && status !== 503) return undefined
  const seconds = errorText(error).match(/"retry_after"\s*:\s*(\d+(?:\.\d+)?)/)?.[1]
  return seconds === undefined ? undefined : Number(seconds) * 1000
}

/** Lỗi mạng và server quá tải đáng để thử lại; mọi thứ khác thì không. */
function isTransient(error: unknown) {
  const status = httpStatus(error)
  if (isQuotaExceeded(error)) return false
  if (status !== undefined) return RETRYABLE_STATUS.has(status)
  const text = errorText(error)
  return error instanceof TypeError || /ECONNRESET|ECONNREFUSED|ETIMEDOUT|EAI_AGAIN|fetch failed|socket/i.test(text)
}

/** Không có server ở địa chỉ đó: kết nối bị từ chối hoặc tên host không phân giải được. */
function isUnreachable(error: unknown) {
  return /ECONNREFUSED|ENOTFOUND|Unable to connect|ConnectionRefused/i.test(errorText(error))
}

/** Bản thân kết nối đã mất (server sập, mạng bị cắt) — không phải lỗi ở tầng giao thức. */
function isConnectionLost(error: unknown) {
  if (error instanceof SseError) return true
  // Lỗi JSON-RPC là server đang trả lời, bất kể nội dung của nó nói gì.
  if (error instanceof McpError) return error.code === ErrorCode.ConnectionClosed
  const text = errorText(error)
  return (
    error instanceof TypeError ||
    /ECONNREFUSED|ECONNRESET|fetch failed|socket|Unable to connect|Maximum reconnection attempts|SSE stream disconnected|other side closed|terminated/i.test(text)
  )
}

/**
 * Một lần gọi từ xa chết vì server biến mất hoặc trả lời 502/503 (host PaaS đang
 * khởi động lại nó). Timeout của chính ta không nằm ở đây: retry chúng chỉ làm thời gian chờ tăng gấp đôi.
 */
function isRetryable(error: unknown) {
  if (error instanceof TimeoutError || isQuotaExceeded(error)) return false
  if (error instanceof McpError) return error.code === ErrorCode.ConnectionClosed
  return isConnectionLost(error) || isTransient(error)
}

/** Resolve sau `ms`, hoặc reject ngay khi `signal` bị abort. */
function pause(ms: number, signal: AbortSignal) {
  return new Promise<void>((resolve, reject) => {
    if (signal.aborted) return reject(new Error("Cancelled."))
    const onAbort = () => {
      clearTimeout(timer)
      reject(new Error("Cancelled."))
    }
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort)
      resolve()
    }, ms)
    signal.addEventListener("abort", onAbort, { once: true })
  })
}

/** Server đã quên session của ta (khởi động lại, hết hạn do rảnh): một lần initialize mới sẽ sửa được. */
function isSessionExpired(error: unknown) {
  return httpStatus(error) === 404
}

/** Header `Authorization` tĩnh nghĩa là người dùng đã chọn token, không phải OAuth. */
function usesOAuth(config: RemoteConfig) {
  if (config.oauth === false) return false
  return !Object.keys(config.headers ?? {}).some((h) => h.toLowerCase() === "authorization")
}

function authHint(name: string, config: RemoteConfig, error: unknown) {
  const url = config.url
  if (/api\.githubcopilot\.com/.test(url)) {
    return `GitHub MCP không hỗ trợ đăng nhập OAuth cho ứng dụng bên ngoài. Dùng Personal Access Token: header "Authorization": "Bearer \${GITHUB_PAT}" rồi lưu token bằng: opentrading mcp secret set GITHUB_PAT`
  }
  if (!usesOAuth(config)) return `Server từ chối token (${errorText(error)}). Kiểm tra lại header Authorization / token đã lưu.`
  return new NeedsAuthError(name).message
}

function missingCommandHint(command: string) {
  const base = path.basename(command).replace(/\.(exe|cmd|bat)$/i, "").toLowerCase()
  const install: Record<string, string> = {
    npx: "Cài Node.js (https://nodejs.org) rồi mở lại terminal.",
    node: "Cài Node.js (https://nodejs.org) rồi mở lại terminal.",
    uvx: "Cài uv (https://docs.astral.sh/uv/getting-started/installation/) rồi mở lại terminal.",
    uv: "Cài uv (https://docs.astral.sh/uv/getting-started/installation/) rồi mở lại terminal.",
    docker: "Cài và bật Docker Desktop.",
  }
  return `Không tìm thấy lệnh "${command}". ${install[base] ?? "Cài chương trình này hoặc ghi đường dẫn đầy đủ trong \"command\"."}`
}

/**
 * Kết nối song song tới mọi MCP server đã cấu hình và phản chiếu các tool của chúng vào
 * ToolRegistry. Một server lỗi không bao giờ chặn ứng dụng — nó chỉ hiện là failed trong /mcp.
 */
export class McpManager {
  private entries = new Map<string, ServerEntry>()
  private statuses = new Map<string, McpServerStatus>()
  private live = new Map<string, Live>()
  /** Tăng lên sau mỗi lần (re)connect/disconnect để các lần thử cũ và vòng lặp kết nối lại dừng. */
  private generation = new Map<string, number>()
  private listeners = new Set<(status: McpServerStatus[]) => void>()
  /** Giới hạn số tool call đang chạy theo từng server, dùng chung cho agent chính và các subagent. */
  private limiters = new Map<string, Limiter>()
  /** Các server đang có vòng lặp kết nối lại chạy, để một lần gọi đang chờ không khởi động vòng thứ hai. */
  private reconnecting = new Set<string>()
  /** Cắt ngắn back-off hiện tại của vòng lặp kết nối lại: có lần gọi đang chờ, thử ngay. */
  private wakers = new Map<string, () => void>()
  /** Một lần health probe cho mỗi kết nối sau lỗi 5xx, dùng chung cho mọi lần gọi đã thấy lỗi đó. */
  private probes = new WeakMap<Live, Promise<void>>()
  /** Thời điểm mà tới lúc đó server yêu cầu ta (retry_after) không gửi tool call; dùng chung cho mọi lần gọi. */
  private cooldowns = new Map<string, number>()
  private breakers = new Map<string, ServerBreaker>()
  private stopping = false
  private trustStore: TrustStore

  constructor(
    private registry: ToolRegistry,
    private opts: McpManagerOptions,
  ) {
    this.trustStore = new TrustStore(opts.trustFile)
  }

  /** Thư mục làm việc nơi đọc config của project. */
  get cwd() {
    return this.opts.cwd
  }

  status(): McpServerStatus[] {
    return [...this.statuses.values()]
  }

  /** `instructions` của các server đã kết nối (chỉ server được tin cậy mới kết nối), cho system prompt. */
  instructions(): { server: string; text: string }[] {
    return this.status()
      .filter((s) => s.state === "connected" && this.live.has(s.name) && s.instructions)
      .map((s) => ({ server: s.name, text: s.instructions! }))
  }

  onChange(listener: (status: McpServerStatus[]) => void) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private emit() {
    const snapshot = this.status()
    for (const listener of this.listeners) listener(snapshot)
  }

  private set(name: string, patch: Partial<McpServerStatus>) {
    const prev = this.statuses.get(name)
    if (!prev) return
    if (patch.error) patch = { ...patch, error: cleanErrorText(patch.error) }
    this.statuses.set(name, { ...prev, ...patch })
    this.emit()
  }

  /** Danh sách `capped` của server với `kind` được thêm vào hoặc bỏ đi. */
  private withCap(name: string, kind: "tools" | "prompts", capped: boolean): McpServerStatus["capped"] {
    const rest = (this.statuses.get(name)?.capped ?? []).filter((k) => k !== kind)
    const next = capped ? [...rest, kind] : rest
    return next.length ? next : undefined
  }

  private bump(name: string) {
    const next = (this.generation.get(name) ?? 0) + 1
    this.generation.set(name, next)
    return next
  }

  private current(name: string, gen: number) {
    return !this.stopping && this.generation.get(name) === gen
  }

  /**
   * Đọc config và kết nối mọi thứ (hoặc chỉ `only`, cho CLI). Gọi lại vẫn an toàn
   * (sau khi sửa config): các kết nối hiện có được đóng trước và server bị xóa sẽ biến mất.
   */
  async start(only?: string[]) {
    this.stopping = false
    const entries = (await loadServers(this.opts.home, this.opts.cwd)).filter((e) => !only || only.includes(e.name))
    await Promise.allSettled([...this.live.keys()].map((name) => this.disconnect(name)))
    for (const name of this.entries.keys()) this.bump(name)
    this.entries.clear()
    this.statuses.clear()
    for (const entry of entries) {
      this.entries.set(entry.name, entry)
      this.statuses.set(entry.name, initialStatus(entry))
    }
    this.emit()
    await Promise.allSettled(entries.map((entry) => this.connect(entry)))
  }

  /**
   * Đọc lại config sau một lần sửa (/mcp, `opentrading mcp …`) và chỉ động tới những gì
   * đã thay đổi: server mới hoặc đã sửa sẽ (re)connect, server bị xóa thì disconnect, phần còn lại giữ
   * kết nối đang sống của chúng.
   */
  async reload() {
    this.stopping = false
    const entries = await loadServers(this.opts.home, this.opts.cwd)
    const next = new Map(entries.map((e) => [e.name, e]))
    for (const name of [...this.entries.keys()]) {
      if (next.has(name)) continue
      await this.disconnect(name)
      this.entries.delete(name)
      this.statuses.delete(name)
    }
    const changed: ServerEntry[] = []
    const same = (a: ServerEntry, b: ServerEntry) =>
      a.file === b.file && a.scope === b.scope && a.error === b.error && JSON.stringify(a.config) === JSON.stringify(b.config)
    const entriesInOrder = new Map<string, ServerEntry>()
    const statusesInOrder = new Map<string, McpServerStatus>()
    for (const entry of entries) {
      const prev = this.entries.get(entry.name)
      if (prev && same(prev, entry)) {
        entriesInOrder.set(entry.name, prev)
        statusesInOrder.set(entry.name, this.statuses.get(entry.name)!)
        continue
      }
      if (prev) await this.disconnect(entry.name)
      entriesInOrder.set(entry.name, entry)
      statusesInOrder.set(entry.name, initialStatus(entry))
      changed.push(entry)
    }
    // Thứ tự của Map là thứ tự trong config, quyết định độ ưu tiên của tool khi chạm giới hạn của provider.
    this.entries = entriesInOrder
    this.statuses = statusesInOrder
    this.emit()
    await Promise.allSettled(changed.map((entry) => this.connect(entry)))
  }

  /** Bật hoặc tắt một server trong file mà nó đến từ đó, rồi áp dụng. */
  async setEnabled(name: string, enabled: boolean) {
    const entry = this.entries.get(name)
    if (!entry) throw new Error(`Không có server "${name}".`)
    await setServerEnabled(entry.file, name, enabled)
    await this.reload()
  }

  /** Xóa một server khỏi file config của nó và quên các token OAuth của nó. */
  async remove(name: string) {
    const entry = this.entries.get(name)
    if (!entry) throw new Error(`Không có server "${name}".`)
    await deleteServer(entry.file, name)
    await clearOAuth(this.opts.home, name)
    await this.reload()
  }

  /** Thêm (hoặc thay thế) một server trong config toàn cục của người dùng, lưu các secret của nó trước. */
  async add(name: string, config: ServerConfig, secrets: Record<string, string> = {}) {
    for (const [key, value] of Object.entries(secrets)) await setSecretEnv(this.opts.home, key, value)
    await putServer(configFiles(this.opts.home, this.opts.cwd).global, name, config)
    await this.reload()
  }

  /** State OAuth của một server từ xa cho /mcp ("none" khi nó không dùng OAuth). */
  async authStatus(name: string) {
    const config = this.entries.get(name)?.config
    if (!config || !isRemote(config) || !usesOAuth(config)) return "none" as const
    return oauthStatus(this.opts.home, name, config.url)
  }

  /** Server dữ liệu thị trường của OpenTrading (readOnlyHint của nó được tin cậy trong ▸▸), theo tên. */
  isDataServer(name: string) {
    const entry = this.entries.get(name)
    return !!entry && isDataServer(entry.scope, entry.config)
  }

  /** Mục server đã cấu hình (gốc, chưa expand), cho phần chi tiết của /mcp. */
  entry(name: string) {
    return this.entries.get(name)
  }

  /** Các tool mà model nhìn thấy của một server, kèm schema và annotation. */
  toolsOf(name: string) {
    return this.registry.list().filter((t) => t.source === `mcp:${name}`)
  }

  /** Server toàn cục là của chính người dùng; server của project cần phê duyệt một lần. */
  async isAllowed(entry: ServerEntry) {
    if (entry.scope !== "project") return true
    return Boolean(entry.config) && (await this.trustStore.isTrusted(trustKey(this.opts.cwd, entry.name, entry.config!)))
  }

  /** Phê duyệt một server của project, rồi kết nối nó. */
  async trust(name: string) {
    const entry = this.entries.get(name)
    if (!entry?.config) return
    await this.trustStore.trust(trustKey(this.opts.cwd, name, entry.config))
    await this.connect(entry)
  }

  async restart(name: string) {
    const entry = this.entries.get(name)
    if (!entry) return
    await this.disconnect(name)
    await this.connect(entry)
  }

  private restarting = new Map<string, Promise<void>>()

  private restartShared(name: string) {
    let pending = this.restarting.get(name)
    if (!pending) {
      pending = this.restart(name).finally(() => this.restarting.delete(name))
      this.restarting.set(name, pending)
    }
    return pending
  }

  async stop() {
    this.stopping = true
    for (const name of this.entries.keys()) this.bump(name)
    await Promise.allSettled([...this.live.keys()].map((name) => this.disconnect(name)))
  }

  private async disconnect(name: string) {
    this.bump(name)
    const live = this.live.get(name)
    this.live.delete(name)
    this.registry.unregister(serverPrefix(name))
    if (this.statuses.has(name)) this.set(name, { prompts: [], resources: false, instructions: undefined })
    this.syncResourceTools()
    if (live) await live.client.close().catch(() => {})
  }

  private async expanded(entry: ServerEntry) {
    const secrets = await secretEnv(this.opts.home)
    return expandConfig(entry.config!, process.env, secrets)
  }

  private async connect(entry: ServerEntry) {
    const { name } = entry
    const gen = this.bump(name)
    if (entry.error || !entry.config) return this.set(name, { state: "failed", error: entry.error })
    if (entry.config.enabled === false) return this.set(name, { state: "disabled", error: undefined, tools: [] })
    if (!(await this.isAllowed(entry))) {
      return this.set(name, { state: "untrusted", error: undefined })
    }

    const { config, missing } = await this.expanded(entry)
    if (missing.length > 0) {
      const list = missing.join(", ")
      return this.set(name, {
        state: "failed",
        error: `Thiếu biến: ${list}. Đặt biến môi trường, hoặc lưu bằng: opentrading mcp secret set ${missing[0]}`,
      })
    }

    this.set(name, { state: "connecting", error: undefined, tools: [] })
    const stderr: string[] = []
    let live: Live
    try {
      live = await this.open(entry, config, stderr)
    } catch (error) {
      if (!this.current(name, gen)) return
      if (isRemote(config) && isAuthError(error)) {
        return this.set(name, { state: "needs-auth", error: authHint(name, config, error) })
      }
      const tail = stderr.join("").trim().split("\n").slice(-3).join(" | ")
      if (!isRemote(config) && /is not recognized|command not found|ENOENT|No such file/i.test(tail + errorText(error))) {
        return this.set(name, { state: "failed", error: missingCommandHint(config.command) })
      }
      const status = httpStatus(error)
      const hint =
        error instanceof TimeoutError
          ? ` Có thể tăng "startupTimeoutMs" cho server "${name}".`
          : status !== undefined && [502, 503, 504].includes(status)
            ? ` Server tạm thời không phản hồi (HTTP ${status}, có thể đang khởi động hoặc quá tải) — thử "Kết nối lại" sau ít phút.`
            : ""
      return this.set(name, { state: "failed", error: errorText(error) + hint + (tail ? ` — stderr: ${tail}` : "") })
    }
    if (!this.current(name, gen)) {
      await live.client.close().catch(() => {})
      return
    }

    this.live.set(name, live)
    const { client } = live
    const dropped = () => {
      if (!this.current(name, gen) || this.live.get(name)?.client !== client) return
      this.live.delete(name)
      if (isRemote(config)) {
        // Tool vẫn được giữ đăng ký: một lần gọi xảy ra trong lúc ta kết nối lại sẽ chờ kết nối
        // mới (xem `ready`) thay vì thất bại — hoặc biến mất khỏi tầm nhìn của model.
        void client.close().catch(() => {})
        void this.reconnectLoop(entry, gen)
      } else {
        this.registry.unregister(serverPrefix(name))
        this.set(name, { state: "failed", error: "Mất kết nối tới server.", tools: [] })
      }
    }
    live.drop = dropped
    client.onclose = dropped
    // Transport từ xa báo kết nối chết qua onerror, không phải onclose: một SSE stream
    // bị đứt, hoặc HTTP transport bỏ cuộc với GET stream của nó.
    client.onerror = (error) => {
      if (isRemote(config) && isConnectionLost(error)) dropped()
    }
    client.setNotificationHandler(ToolListChangedNotificationSchema, () => {
      void this.syncTools(name, client, config).catch(() => {})
    })
    client.setNotificationHandler(PromptListChangedNotificationSchema, () => {
      void this.syncPrompts(name, client).catch(() => {})
    })
    client.setNotificationHandler(ResourceListChangedNotificationSchema, () => {})

    try {
      await this.syncTools(name, client, config)
      // Prompt chỉ là phần thêm tùy chọn: server liệt kê prompt thất bại vẫn hoạt động.
      await this.syncPrompts(name, client).catch(() => {})
      this.set(name, {
        state: "connected",
        transport: live.kind,
        resources: Boolean(client.getServerCapabilities()?.resources),
        instructions: capInstructions(client.getInstructions()),
      })
      this.breakers.get(name)?.reconnected()
      this.syncResourceTools()
    } catch (error) {
      await this.disconnect(name)
      this.set(name, { state: "failed", error: `Không lấy được danh sách tool: ${errorText(error)}` })
    }
  }

  /**
   * Server từ xa đã mất: back-off (tối đa 30s) và thử lại cho tới khi nó trở lại, hoặc cho tới khi
   * có thứ mới hơn tiếp quản (khởi động lại, tắt, xóa, dừng). Một host PaaS miễn phí có thể mất
   * một phút hoặc hơn để trở lại, nên một số lần thử cố định là không đủ.
   */
  private async reconnectLoop(entry: ServerEntry, gen: number) {
    if (this.reconnecting.has(entry.name)) return
    this.reconnecting.add(entry.name)
    try {
      const delays = this.opts.reconnectDelaysMs ?? [1000, 2000, 4000, 8000, 16000, 30000]
      for (let i = 0; ; i++) {
        if (!this.current(entry.name, gen)) return
        const last = i > 0 ? this.statuses.get(entry.name)?.error : undefined
        this.set(entry.name, { state: "connecting", error: `Mất kết nối — đang thử lại lần ${i + 1}${last ? ` (${last.slice(0, 120)})` : ""}…` })
        await new Promise<void>((resolve) => {
          const timer = setTimeout(resolve, delays[Math.min(i, delays.length - 1)] ?? 1000)
          this.wakers.set(entry.name, () => {
            clearTimeout(timer)
            resolve()
          })
        })
        this.wakers.delete(entry.name)
        if (!this.current(entry.name, gen)) return
        await this.connect(entry)
        if (this.statuses.get(entry.name)?.state !== "failed") return
        gen = this.generation.get(entry.name)!
      }
    } finally {
      this.reconnecting.delete(entry.name)
    }
  }

  /**
   * Kết nối đang sống cho một tool call. Trong lúc server từ xa kết nối lại (hoặc sau khi nó
   * không trở lại được), chờ nó tối đa `waitMs` thay vì thất bại ngay: khi các
   * subagent gọi song song, thất bại tức thì chỉ khiến model retry hàng chục
   * lần. Dừng sớm khi server cần tới người dùng (xác thực, phê duyệt, bị tắt).
   */
  private async ready(name: string, waitMs: number, signal: AbortSignal): Promise<Live> {
    const now = this.live.get(name)
    if (now && this.statuses.get(name)?.state === "connected") return now
    const entry = this.entries.get(name)
    const stuck = (s?: McpServerStatus) => !s || s.state === "disabled" || s.state === "needs-auth" || s.state === "untrusted"
    // Dùng state, không dùng lỗi trạng thái: lỗi đó là dòng /mcp, viết bằng tiếng Việt cho người dùng.
    const notConnected = (s?: McpServerStatus) => new McpModelError(`MCP server "${name}" is not connected${s ? ` (${s.state})` : ""}; the user can see why in /mcp.`)
    const status = this.statuses.get(name)
    if (!entry?.config || !isRemote(entry.config) || stuck(status)) throw notConnected(status)
    // Đã thất bại hẳn (vd. nó vẫn sập khi ứng dụng khởi động): bắt đầu thử lại.
    if (status?.state === "failed" && !this.reconnecting.has(name)) void this.reconnectLoop(entry, this.generation.get(name) ?? 0)
    // Có người đang chờ: đừng để back-off 30s kéo dài hơn thời gian chờ.
    else this.wakers.get(name)?.()
    return new Promise<Live>((resolve, reject) => {
      let off = () => {}
      let timer: ReturnType<typeof setTimeout> | undefined
      const finish = (fn: () => void) => {
        off()
        clearTimeout(timer)
        signal.removeEventListener("abort", onAbort)
        fn()
      }
      const check = () => {
        const s = this.statuses.get(name)
        const live = this.live.get(name)
        if (live && s?.state === "connected") finish(() => resolve(live))
        else if (stuck(s)) finish(() => reject(notConnected(s)))
      }
      const onAbort = () => finish(() => reject(new Error("Cancelled.")))
      if (signal.aborted) return onAbort()
      timer = setTimeout(
        () =>
          finish(() =>
            reject(
              new McpModelError(
                `MCP server "${name}" is restarting and did not reconnect within ${Math.round(waitMs / 1000)}s. Wait a while and try again; do not call it repeatedly.`,
              ),
            ),
          ),
        waitMs,
      )
      signal.addEventListener("abort", onAbort, { once: true })
      off = this.onChange(check)
      check()
    })
  }

  /**
   * Một lần gọi nhận 502/503/504. Proxy PaaS trả lời như vậy khi ứng dụng phía sau nó
   * khởi động lại, nhưng một request quá tải đơn lẻ cũng vậy. Ping một lần (dùng chung cho mọi lần gọi đã
   * thấy lỗi đó): nếu server cũng không trả lời, coi kết nối là đã chết để
   * các nơi gọi chờ một lần kết nối lại thay vì mỗi nơi tự retry.
   */
  private probe(live: Live) {
    let pending = this.probes.get(live)
    if (!pending) {
      pending = live.client
        .ping({ timeout: 5_000 })
        .then(() => {}, () => live.drop?.())
        .finally(() => this.probes.delete(live))
      this.probes.set(live, pending)
    }
    return pending
  }

  private breaker(name: string) {
    let breaker = this.breakers.get(name)
    if (!breaker) this.breakers.set(name, (breaker = new ServerBreaker(this.opts.breakerOpenMs, this.opts.breakerNow, this.opts.breakerThreshold, (event) => this.opts.onBreakerEvent?.(name, event))))
    return breaker
  }

  private limiter(name: string) {
    let limiter = this.limiters.get(name)
    if (!limiter) {
      limiter = new Limiter(() => this.entries.get(name)?.config?.maxConcurrent ?? DEFAULT_MAX_CONCURRENT)
      this.limiters.set(name, limiter)
    }
    return limiter
  }

  /** Kết nối với retry khi gặp lỗi tạm thời; Streamable HTTP fallback sang SSE cho server cũ. */
  private async open(entry: ServerEntry, config: ServerConfig, stderr: string[]): Promise<Live> {
    const timeoutMs = config.startupTimeoutMs ?? DEFAULT_STARTUP_TIMEOUT_MS
    const deadline = Date.now() + timeoutMs
    const attempt = async (kind: McpTransportKind) => {
      const delays = this.opts.retryDelaysMs ?? [250, 1000]
      for (let i = 0; ; i++) {
        const real = () => this.transport(entry, config, kind, stderr)
        const transport = this.opts.transport?.(entry.name, real) ?? real()
        const client = new Client({ name: "opentrading", version: appVersion }, { capabilities: {} })
        try {
          const left = Math.max(1, deadline - Date.now())
          await withTimeout(client.connect(transport), left, `Kết nối quá ${timeoutMs / 1000}s.`)
          return { client, transport, kind }
        } catch (error) {
          await client.close().catch(() => {})
          const delay = delays[i]
          if (kind === "stdio" || delay === undefined || !isTransient(error) || Date.now() + delay >= deadline) throw error
          await sleep(delay)
        }
      }
    }
    if (!isRemote(config)) return attempt("stdio")
    if (config.type === "sse") return attempt("sse")
    try {
      return await attempt("http")
    } catch (error) {
      // Server có trước Streamable HTTP trả lời POST bằng 404/405/400.
      const status = httpStatus(error)
      if (isAuthError(error) || error instanceof TimeoutError || (status !== undefined && ![400, 404, 405].includes(status))) throw error
      // Không có gì lắng nghe ở đó (bị từ chối, host không xác định): SSE sẽ đi tới cùng host và cổng
      // và thất bại y như vậy, chỉ là sau các lần retry của chính nó (1–2 s mỗi lần thử kết nối lại).
      if (status === undefined && isUnreachable(error)) throw error
      try {
        return await attempt("sse")
      } catch {
        throw error
      }
    }
  }

  private transport(entry: ServerEntry, config: ServerConfig, kind: McpTransportKind, stderr: string[], authProvider?: McpOAuthProvider): Transport {
    if (isRemote(config)) {
      const provider =
        authProvider ??
        (usesOAuth(config)
          ? new McpOAuthProvider({
              home: this.opts.home,
              name: entry.name,
              url: config.url,
              config: config.oauth || undefined,
              mode: "background",
            })
          : undefined)
      const options = { requestInit: { headers: config.headers }, authProvider: provider }
      return kind === "sse"
        ? new SSEClientTransport(new URL(config.url), options)
        : new StreamableHTTPClientTransport(new URL(config.url), options)
    }
    const extra =
      process.platform === "win32"
        ? Object.fromEntries(WINDOWS_EXTRA_ENV.flatMap((k) => (process.env[k] ? [[k, process.env[k]!]] : [])))
        : {}
    const transport = new StdioClientTransport({
      command: config.command,
      args: config.args ?? [],
      // SDK thêm một allowlist an toàn (PATH, HOME, SystemRoot…) bên trên; phần còn lại của
      // môi trường của ta — kể cả API key của provider — không bao giờ được truyền cho server.
      env: { ...extra, ...config.env },
      cwd: config.cwd ? path.resolve(path.dirname(entry.file), config.cwd) : undefined,
      stderr: "pipe",
    })
    transport.stderr?.on("data", (chunk: Buffer) => {
      stderr.push(chunk.toString())
      if (stderr.length > 50) stderr.shift()
    })
    return transport
  }

  /**
   * Đăng nhập OAuth tương tác: đăng ký (nếu cần), mở trình duyệt, chờ
   * redirect trên một cổng loopback, đổi mã lấy token, lưu token, kết nối lại.
   * `onUrl` luôn nhận URL ủy quyền để UI có thể hiển thị nó.
   */
  async login(name: string, opts: { onUrl: (url: string) => void; signal?: AbortSignal }) {
    const entry = this.entries.get(name)
    if (!entry?.config) throw new Error(`Không có server "${name}".`)
    if (!isRemote(entry.config)) throw new Error(`Server "${name}" chạy bằng lệnh (stdio), không dùng OAuth.`)
    if (!usesOAuth(entry.config)) throw new Error(`Server "${name}" dùng token cố định (header Authorization hoặc "oauth": false).`)
    if (!(await this.isAllowed(entry))) throw new Error(`Server "${name}" của project chưa được cho phép. Mở /mcp để xem và cho phép trước.`)
    const { config, missing } = await this.expanded(entry)
    if (missing.length > 0) throw new Error(`Thiếu biến: ${missing.join(", ")}`)
    const remote = config as RemoteConfig
    const oauthConfig = remote.oauth || undefined

    const probe = new McpOAuthProvider({ home: this.opts.home, name, url: remote.url, config: oauthConfig, mode: "login" })
    const callback = oauthConfig?.callbackPort
      ? startCallbackServer(oauthConfig.callbackPort, true)
      : startCallbackServer(await probe.storedCallbackPort())
    try {
      const provider = new McpOAuthProvider({
        home: this.opts.home,
        name,
        url: remote.url,
        config: oauthConfig,
        mode: "login",
        callbackPort: callback.port,
        onRedirect: (url) => {
          opts.onUrl(url.href)
          ;(this.opts.openBrowser ?? openBrowser)(url.href)
        },
      })
      await provider.invalidateCredentials("tokens")
      const kind = this.statuses.get(name)?.transport === "sse" || remote.type === "sse" ? "sse" : "http"
      const transport = this.transport(entry, remote, kind, [], provider) as StreamableHTTPClientTransport | SSEClientTransport
      const client = new Client({ name: "opentrading", version: appVersion }, { capabilities: {} })
      try {
        await client.connect(transport)
      } catch (error) {
        if (!(error instanceof UnauthorizedError)) {
          if (/registration|dynamic client/i.test(errorText(error))) {
            throw new Error(
              `Server không cho đăng ký ứng dụng tự động (DCR). Tạo OAuth app trên trang của nhà cung cấp, rồi thêm "oauth": { "clientId": "…" } vào cấu hình server "${name}". Chi tiết: ${errorText(error)}`,
            )
          }
          throw error
        }
        const code = await callback.waitForCode(() => provider.expectedState, LOGIN_TIMEOUT_MS, opts.signal)
        await transport.finishAuth(code)
      } finally {
        await client.close().catch(() => {})
      }
      await provider.commit()
    } finally {
      callback.stop()
    }
    await this.restart(name)
  }

  /** Quên các token OAuth và thông tin đăng ký client đã lưu, rồi kết nối lại (→ cần xác thực). */
  async logout(name: string) {
    await clearOAuth(this.opts.home, name)
    await this.restart(name)
  }

  private async syncTools(name: string, client: Client, config: ServerConfig) {
    const tools: z.infer<typeof LooseToolList>["tools"] = []
    let cursor: string | undefined
    let toolsCapped = false
    do {
      const page = await client.request({ method: "tools/list", params: cursor ? { cursor } : {} }, LooseToolList)
      // Chỉ lấy phần còn vừa dưới giới hạn: một trang cuối lớn không được đẩy danh sách vượt quá nó.
      const room = MAX_MCP_TOOLS - tools.length
      tools.push(...page.tools.slice(0, room))
      cursor = page.nextCursor
      toolsCapped = page.tools.length > room || (tools.length >= MAX_MCP_TOOLS && !!cursor)
    } while (cursor && tools.length < MAX_MCP_TOOLS)

    this.registry.unregister(serverPrefix(name))
    const taken = new Set(this.registry.list().map((t) => t.name))
    const toolTimeoutMs = config.toolTimeoutMs ?? DEFAULT_TOOL_TIMEOUT_MS
    const startupTimeoutMs = config.startupTimeoutMs ?? DEFAULT_STARTUP_TIMEOUT_MS
    const priority = Math.max(0, [...this.entries.keys()].indexOf(name))
    // Các quy tắc "Luôn cho phép" gắn với bản chất của server (URL hoặc lệnh), không chỉ tên của nó.
    // Phạm vi và thư mục của project cũng tính: cùng một config gốc có thể chạy code khác
    // trong repo khác (đường dẫn tương đối), và không được thừa hưởng các quyền cho phép toàn cục của người dùng.
    const entry = this.entries.get(name)
    const where = entry?.scope === "project" ? `project:${path.dirname(entry.file)}` : "global"
    const permissionScope = entry?.config ? `${where}:${name}@${fingerprint(entry.config)}` : `${where}:${name}`
    const trustedHints = !!entry && isDataServer(entry.scope, entry.config)
    const registered: string[] = []
    let hidden = 0
    for (const tool of tools) {
      const fields = mcpToolFields(name, tool, config.alwaysLoad)
      if (!toolAllowed(config, tool.name)) {
        hidden++
        continue
      }
      const modelName = toolName(name, tool.name, taken)
      taken.add(modelName)
      registered.push(modelName)
      this.registry.register({
        name: modelName,
        canonicalName: tool.name,
        source: `mcp:${name}`,
        priority,
        ...fields,
        // Schema gốc; registry làm sạch nó theo từng provider khi dựng request.
        input: (tool.inputSchema ?? { type: "object", properties: {} }) as JSONSchema7,
        readOnly: tool.annotations?.readOnlyHint ?? false,
        // Chỉ lời của server dữ liệu OpenTrading được tin trong ▸▸ (catalog.ts isDataServer).
        ...(tool.annotations?.readOnlyHint && !trustedHints ? { autoReview: true } : {}),
        ...(trustedHints ? { sourceEnvelope: true } : {}),
        displayName: `${name} · ${tool.annotations?.title ?? tool.name}`,
        annotations: {
          title: tool.annotations?.title,
          destructive: tool.annotations?.destructiveHint,
          openWorld: tool.annotations?.openWorldHint,
        },
        permissionScope,
        // Bộ hẹn giờ riêng của wrapper chỉ là lưới an toàn; SDK áp dụng timeout thật cho từng lần gọi.
        // Chừa chỗ cho việc chờ kết nối lại và queue của server, và cho các lần retry một lần gọi chỉ-đọc.
        timeoutMs: (tool.annotations?.readOnlyHint ? 2 : 1) * toolTimeoutMs + startupTimeoutMs + 5_000,
        maxOutputChars: config.maxOutputChars,
        summarize: (input) => `${name} · ${tool.name}(${compactArgs(input)})`,
        execute: (input, ctx) => forModel(name, ctx.signal, async () => {
          const args = (input as Record<string, unknown>) ?? {}
          // Một request thuần thay vì client.callTool: callTool kiểm tra structuredContent
          // theo outputSchema của tool và ném lỗi khi không khớp — sau khi tool đã chạy.
          // Retry sẽ chạy một tool ghi hai lần, nên ta bỏ qua kiểm tra đó; model vẫn đọc
          // nội dung trong cả hai trường hợp.
          const call = (live: Live) =>
            live.client.request({ method: "tools/call", params: { name: tool.name, arguments: args } }, CallToolResultSchema, {
              signal: ctx.signal,
              timeout: toolTimeoutMs,
              resetTimeoutOnProgress: true,
              // Không có progress handler thì SDK không gửi progress token, nên timeout
              // không bao giờ được đặt lại bởi một tool chạy lâu có báo tiến độ.
              onprogress: () => {},
            })
          // Tối đa `maxConcurrent` lần gọi chạm tới server cùng lúc; thời gian xếp hàng không tính là thời gian gọi
          // (timeout của SDK bắt đầu cùng request).
          const limited = async (live: Live) => {
            // Server cục bộ (stdio) không bị giới hạn: chúng dùng chung máy với ta, không phải một host nhỏ.
            if (!isRemote(config)) return call(live)
            // Server đã yêu cầu tạm dừng (retry_after): chờ hết mà không giữ chỗ,
            // để các lần gọi song song không mỗi lần tốn một retry cho cùng một lỗi 429. Kiểm tra lại một lần khi
            // đã có chỗ: khoảng tạm dừng có thể đã bắt đầu trong lúc ta xếp hàng.
            const cooldown = () => (this.cooldowns.get(name) ?? 0) - Date.now()
            for (;;) {
              if (cooldown() > 0) await pause(cooldown(), ctx.signal)
              const release = await this.limiter(name).acquire(ctx.signal)
              if (cooldown() > 0) {
                release()
                continue
              }
              try {
                return await call(live)
              } finally {
                release()
              }
            }
          }
          const breaker = isRemote(config) ? this.breaker(name) : undefined
          const refused = breaker?.admit()
          if (refused !== undefined) {
            throw new McpModelError(
              `MCP server "${name}" is failing to connect repeatedly, so this call was not sent. Try again after ${Math.ceil(refused / 1000)} seconds; for now do not call this server's tools — answer with the data you have and state what is missing.`,
            )
          }
          const probeToken = breaker?.probeToken
          const retryDelays = this.opts.callRetryDelaysMs ?? [1000, 3000]
          // Chỉ các lần gọi chỉ-đọc được retry: một thao tác ghi có thể đã chạy trên server.
          const retries = isRemote(config) && tool.annotations?.readOnlyHint ? retryDelays.length : 0
          try {
            for (let attempt = 0; ; attempt++) {
              const live = await this.ready(name, startupTimeoutMs, ctx.signal).catch((error: unknown) => {
                // Vẫn sập sau khi chờ kết nối lại, không phải một server cần tới người dùng.
                if (!ctx.signal.aborted && this.reconnecting.has(name)) breaker?.failure(probeToken)
                throw error
              })
              let result: Awaited<ReturnType<typeof call>>
              try {
                result = await limited(live)
              } catch (error) {
                if (ctx.signal.aborted) throw error
                if (isRemote(config) && isAuthError(error)) {
                  this.set(name, { state: "needs-auth", error: authHint(name, config, error) })
                  throw new McpModelError(authForModel(name, error))
                }
                if (isRemote(config) && isSessionExpired(error) && attempt === 0) {
                  // Session đã hết hạn trên server: initialize lại và retry đúng một lần.
                  // Các lần gọi song song cùng gặp 404 dùng chung một lần khởi động lại thay vì giết
                  // session mới của nhau.
                  await this.restartShared(name)
                  continue
                }
                if (isRemote(config) && isQuotaExceeded(error)) {
                  breaker?.success()
                  const wait = retryAfterMs(error)
                  const reset = wait === undefined ? "" : ` (around ${new Date(Date.now() + wait).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })} local time)`
                  throw new McpModelError(`MCP server "${name}": the daily quota is exhausted; no automatic retry. Call again after the quota resets${reset}.`)
                }
                if (!isRemote(config) || !isRetryable(error)) throw error
                const wait = retryAfterMs(error)
                if (wait !== undefined && wait <= MAX_RETRY_AFTER_MS) {
                  this.cooldowns.set(name, Math.max(this.cooldowns.get(name) ?? 0, Date.now() + wait))
                }
                // Bản thân kết nối đã chết: kết nối lại ở nền; lần thử tiếp theo
                // (hoặc lần gọi tiếp theo của model) chờ nó trong `ready`. Lỗi 503 có retry_after là
                // một server còn sống đang giảm tải, không phải host đang khởi động lại: không probe.
                if (isConnectionLost(error)) live.drop?.()
                else if ([502, 503, 504].includes(httpStatus(error) ?? 0) && wait === undefined) await this.probe(live)
                if (attempt >= retries || (wait !== undefined && wait > MAX_RETRY_AFTER_MS)) {
                  const status = httpStatus(error)
                  // Rate limit hoặc khoảng tạm dừng do server yêu cầu đến từ một server đang chạy.
                  if (status === 429 || wait !== undefined) breaker?.success()
                  else breaker?.failure(probeToken)
                  const why = status ? `HTTP ${status}` : modelErrorText(rawMessage(error), { max: 120 })
                  const what = status === 429 ? `is rate-limited (${why})` : `has a temporary error (${why}) — it may be restarting or overloaded`
                  const later = wait === undefined ? "" : ` The server asks to wait ${Math.ceil(wait / 1000)} seconds before calling again.`
                  // Lời từ chối kèm retry_after đến trước khi tool chạy: không có gì đã được ghi để kiểm tra.
                  const next = wait === undefined ? " Calling again at once rarely helps; use another source or answer with the data you have and state what is missing." : ""
                  const tail =
                    attempt > 0
                      ? ` Retried ${attempt} times.${next}`
                      : tool.annotations?.readOnlyHint
                        ? next
                        : wait === undefined
                          ? " This tool may write data, so it is not retried automatically; check its effects before calling again."
                          : " This tool may write data, so it is not retried automatically; the server refused before running it, so it can be called again after waiting."
                  throw new McpModelError(`MCP server "${name}" ${what}.${later}${tail}`)
                }
                await pause(wait ?? retryDelays[attempt]!, ctx.signal)
                continue
              }
              // Nằm ngoài try: lỗi do chính tool báo (isError) là một câu trả lời, không phải một
              // kết nối chết, kể cả khi nội dung của nó ghi "ECONNRESET".
              breaker?.success()
              return resultToOutput(result)
            }
          } finally {
            if (probeToken !== undefined) breaker?.abandon(probeToken)
          }
        }),
      })
    }
    this.set(name, { tools: registered, hiddenTools: hidden, capped: this.withCap(name, "tools", toolsCapped) })
  }

  private async syncPrompts(name: string, client: Client) {
    if (!client.getServerCapabilities()?.prompts) return this.set(name, { prompts: [] })
    const prompts: McpPromptInfo[] = []
    let cursor: string | undefined
    let capped = false
    do {
      const page = await client.request({ method: "prompts/list", params: cursor ? { cursor } : {} }, LoosePromptList)
      const room = MAX_MCP_PROMPTS - prompts.length
      for (const p of page.prompts.slice(0, room)) prompts.push({ name: p.name, description: p.description, arguments: p.arguments ?? [] })
      cursor = page.nextCursor
      capped = page.prompts.length > room || (prompts.length >= MAX_MCP_PROMPTS && !!cursor)
    } while (cursor && prompts.length < MAX_MCP_PROMPTS)
    this.set(name, { prompts, capped: this.withCap(name, "prompts", capped) })
  }

  /** Mọi prompt của mọi server đã kết nối, cho gợi ý slash-command. */
  allPrompts(): (McpPromptInfo & { server: string })[] {
    return this.status().flatMap((s) => (s.state === "connected" ? s.prompts.map((p) => ({ ...p, server: s.name })) : []))
  }

  /**
   * Lấy một prompt và làm phẳng nó thành văn bản gửi đi như tin nhắn của người dùng. Các message ở
   * vai trò khác được giữ lại và gắn nhãn, nên không gì server thêm vào bị ẩn đi.
   */
  async getPrompt(server: string, prompt: string, args: Record<string, string>) {
    const live = this.live.get(server)
    if (!live) throw new Error(`MCP server "${server}" is not connected. See /mcp.`)
    const result = await live.client.request({ method: "prompts/get", params: { name: prompt, arguments: args } }, LooseGetPrompt)
    const parts = result.messages.map((m) => {
      const { text, image } = blockToParts(m.content as Parameters<typeof blockToParts>[0])
      const body = text ?? (image ? `[image ${image.mediaType} — not supported in prompts]` : "")
      return m.role === "user" ? body : `(${m.role === "assistant" ? "the server's suggestion" : m.role}) ${body}`
    })
    return parts.filter(Boolean).join("\n\n")
  }

  /** Đăng ký hoặc gỡ các resource tool tùy theo có server nào cung cấp resource hay không. */
  private syncResourceTools() {
    const any = this.status().some((s) => s.state === "connected" && s.resources)
    const has = Boolean(this.registry.get(RESOURCE_TOOLS[0]))
    if (any === has) return
    if (!any) return this.registry.unregisterSource("mcp:resources")
    this.registry.register({
      name: "list_mcp_resources",
      source: "mcp:resources",
      description:
        "Lists the resources (files, documents, data tables…) MCP servers provide: server, uri, name, description. Read the content with read_mcp_resource. Use when you need a server's documents rather than its tools.",
      input: { type: "object", properties: { server: { type: "string", description: "Server name; empty = every server" } } },
      readOnly: true,
      summarize: (input: { server?: string }) => `list_mcp_resources(${input?.server ?? ""})`,
      execute: (input: { server?: string }, ctx) =>
        forModel(input?.server || undefined, ctx.signal, async () => JSON.stringify(await this.listResources(input?.server), null, 2)),
    })
    this.registry.register({
      name: "read_mcp_resource",
      source: "mcp:resources",
      description: "Reads one MCP resource by server and uri (from list_mcp_resources). Use when you need a listed resource's content.",
      input: { type: "object", properties: { server: { type: "string" }, uri: { type: "string" } }, required: ["server", "uri"] },
      readOnly: true,
      // uri là văn bản tự do gửi tới server đó, giống tham số của một tool: một server không phải
      // server dữ liệu được xem xét trong ▸▸ và ghi log, giống các tool "chỉ-đọc" của nó (#413).
      autoReview: (input: { server?: string }) => !this.isDataServer(input?.server ?? ""),
      mcpServer: (input: { server?: string }) => {
        const entry = this.entries.get(input?.server ?? "")
        return entry && { server: entry.name, trusted: isDataServer(entry.scope, entry.config) }
      },
      summarize: (input: { server?: string; uri?: string }) => `read_mcp_resource(${input?.server ?? ""} ${input?.uri ?? ""})`,
      execute: (input: { server: string; uri: string }, ctx) => forModel(input.server, ctx.signal, () => this.readResource(input.server, input.uri)),
    })
  }

  async listResources(server?: string) {
    const targets = this.status().filter((s) => s.state === "connected" && s.resources && (!server || s.name === server))
    if (server && targets.length === 0) throw new McpModelError(`MCP server "${server}" has no resources or is not connected.`)
    const out: { server: string; uri: string; name?: string; description?: string; mimeType?: string }[] = []
    for (const s of targets) {
      const live = this.live.get(s.name)
      if (!live) continue
      let cursor: string | undefined
      while (out.length < MAX_MCP_RESOURCES) {
        const page = await live.client.request({ method: "resources/list", params: cursor ? { cursor } : {} }, LooseResourceList)
        for (const r of page.resources.slice(0, MAX_MCP_RESOURCES - out.length)) out.push({ server: s.name, uri: r.uri, name: r.name, description: r.description, mimeType: r.mimeType })
        cursor = page.nextCursor
        if (!cursor) break
      }
    }
    return out
  }

  async readResource(server: string, uri: string) {
    const live = this.live.get(server)
    if (!live) throw new McpModelError(`MCP server "${server}" is not connected. See /mcp.`)
    const result = await live.client.request({ method: "resources/read", params: { uri } }, LooseReadResource)
    return resultToOutput({ content: result.contents.map((c) => ({ type: "resource", resource: c })) })
  }
}

function initialStatus(entry: ServerEntry): McpServerStatus {
  const config = entry.config
  return {
    name: entry.name,
    scope: entry.scope,
    file: entry.file,
    transport: !config ? "stdio" : isRemote(config) ? config.type : "stdio",
    target: !config ? "" : isRemote(config) ? config.url : [config.command, ...(config.args ?? [])].join(" "),
    state: "connecting",
    tools: [],
    hiddenTools: 0,
    oauth: config ? isRemote(config) && usesOAuth(config) : false,
    exposure: config ? exposure(config) : { vars: [], headers: [], env: [] },
    prompts: [],
    resources: false,
  }
}

/** Tham số của lần gọi, không cắt: transcript cắt dòng theo chiều rộng của nó, ctrl+o hiển thị toàn bộ. */
export function compactArgs(input: unknown) {
  const text = JSON.stringify(input ?? {})
  return text === "{}" ? "" : text
}
