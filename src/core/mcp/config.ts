import { readFile } from "node:fs/promises"
import path from "node:path"
import { z } from "zod"
import { stripBom, writeJson } from "../store"

/**
 * Config của MCP server, theo cùng dạng `{ "mcpServers": { ... } }` mà Claude Code dùng,
 * để một file `.mcp.json` dùng được ở cả hai công cụ. Các trường riêng của OpenTrading là tùy chọn.
 */
const Common = {
  enabled: z.boolean().optional(),
  /** Timeout cho kết nối + khởi tạo. Mặc định 30s. */
  startupTimeoutMs: z.number().int().positive().optional(),
  /** Timeout cho mỗi tool call. Mặc định 60s. */
  toolTimeoutMs: z.number().int().positive().optional(),
  /** Số tool call chạy đồng thời tới server này (agent chính và các subagent cộng lại); phần còn lại vào queue. Mặc định 4. */
  maxConcurrent: z.number().int().positive().optional(),
  /** Chỉ các tool này được mở ra (cho phép wildcard `*`). Không đặt = tất cả. */
  enabledTools: z.array(z.string()).optional(),
  /** Các tool này bị ẩn (cho phép wildcard `*`); áp dụng sau `enabledTools`. */
  disabledTools: z.array(z.string()).optional(),
  /** Giới hạn output cho mỗi kết quả, tính bằng ký tự. */
  maxOutputChars: z.number().int().positive().optional(),
  /** Luôn gửi các tool của server này cho model, kể cả khi tool search hoãn các MCP tool. */
  alwaysLoad: z.boolean().optional(),
}

const OAuth = z.union([
  z.literal(false),
  z.object({
    clientId: z.string().optional(),
    clientSecret: z.string().optional(),
    scope: z.string().optional(),
    callbackPort: z.number().int().min(1).max(65535).optional(),
  }),
])
export type OAuthConfig = z.infer<typeof OAuth>

const Stdio = z.object({
  type: z.literal("stdio").optional(),
  command: z.string().min(1),
  args: z.array(z.string()).optional(),
  env: z.record(z.string(), z.string()).optional(),
  cwd: z.string().optional(),
  ...Common,
})

const Remote = {
  url: z.string().url(),
  headers: z.record(z.string(), z.string()).optional(),
  /** Thiết lập OAuth; `false` thì không bao giờ thử OAuth kể cả khi server yêu cầu. */
  oauth: OAuth.optional(),
  ...Common,
}
const Http = z.object({ type: z.literal("http"), ...Remote })
const Sse = z.object({ type: z.literal("sse"), ...Remote })

/** Một `{ url }` trần (thường gặp trong các đoạn mẫu được sao chép) nghĩa là Streamable HTTP. */
const withDefaultType = (value: unknown) =>
  value && typeof value === "object" && "url" in value && !("type" in value) ? { ...value, type: "http" } : value

export const ServerConfig = z.preprocess(withDefaultType, z.union([Stdio, Http, Sse]))
export type ServerConfig = z.infer<typeof ServerConfig>
export type RemoteConfig = Extract<ServerConfig, { url: string }>
export type StdioConfig = Exclude<ServerConfig, { url: string }>

export const isRemote = (config: ServerConfig): config is RemoteConfig => "url" in config

export type Scope = "global" | "project"

export interface ServerEntry {
  name: string
  scope: Scope
  /** File mà mục này đến từ đó, dùng cho thông báo lỗi. */
  file: string
  config?: ServerConfig
  /** Được đặt khi mục không hợp lệ; server hiển thị là lỗi kèm thông báo này. */
  error?: string
}

export const DEFAULT_STARTUP_TIMEOUT_MS = 30_000
export const DEFAULT_TOOL_TIMEOUT_MS = 60_000
export const DEFAULT_MAX_CONCURRENT = 4

/** Tên server trở thành một phần của tên tool và khóa config. */
export const SERVER_NAME = /^[A-Za-z0-9_-]{1,48}$/

export function configFiles(home: string, cwd: string) {
  return {
    global: path.join(home, "mcp.json"),
    project: path.join(cwd, ".mcp.json"),
  }
}

async function readServers(file: string, scope: Scope): Promise<ServerEntry[]> {
  // File không tồn tại nghĩa là không có server; file không parse được là một lỗi người dùng thấy trong
  // /mcp và `mcp list`, không bao giờ là "no servers configured".
  let text: string
  try {
    text = await readFile(file, "utf8")
  } catch (error) {
    if ((error as { code?: string }).code === "ENOENT") return []
    return [{ name: path.basename(file), scope, file, error: `Không đọc được ${file}: ${(error as Error).message}` }]
  }
  let raw: unknown
  try {
    raw = JSON.parse(stripBom(text))
  } catch (error) {
    return [{ name: path.basename(file), scope, file, error: `${file} không phải JSON hợp lệ (${(error as Error).message}); sửa file rồi chạy lại.` }]
  }
  const servers = (raw as { mcpServers?: unknown })?.mcpServers
  if (!servers || typeof servers !== "object") {
    return [{ name: path.basename(file), scope, file, error: `${file}: thiếu khoá "mcpServers".` }]
  }
  return Object.entries(servers).map(([name, value]) => {
    const parsed = ServerConfig.safeParse(value)
    if (parsed.success) return { name, scope, file, config: parsed.data }
    const issue = parsed.error.issues[0]
    return { name, scope, file, error: `Cấu hình không hợp lệ (${issue?.path.join(".") || name}): ${issue?.message}` }
  })
}

/** Server global trước, sau đó tới server của project; một mục của project thay thế mục global cùng tên. */
export async function loadServers(home: string, cwd: string): Promise<ServerEntry[]> {
  const files = configFiles(home, cwd)
  const [global, project] = await Promise.all([readServers(files.global, "global"), readServers(files.project, "project")])
  const byName = new Map<string, ServerEntry>()
  for (const entry of [...global, ...project]) byName.set(entry.name, entry)
  return [...byName.values()]
}

/**
 * Đọc một file config để chỉnh sửa. File không tồn tại là config rỗng; file có tồn tại
 * nhưng không parse được là lỗi — chúng ta không bao giờ ghi đè thứ mình không đọc được.
 */
async function readForEdit(file: string): Promise<Record<string, unknown> & { mcpServers: Record<string, unknown> }> {
  let text: string
  try {
    text = await readFile(file, "utf8")
  } catch (error) {
    // Chỉ file không tồn tại mới là rỗng: file bị khóa hoặc không đọc được thì không bị ghi đè.
    if ((error as { code?: string }).code === "ENOENT") return { mcpServers: {} }
    throw new Error(`Không đọc được ${file} (${(error as { code?: string }).code ?? (error as Error).message}). Thử lại; chưa ghi gì.`)
  }
  let raw: unknown
  try {
    raw = JSON.parse(stripBom(text))
  } catch (error) {
    throw new Error(`Không đọc được ${file} (JSON lỗi: ${(error as Error).message}). Sửa file trước rồi thử lại.`)
  }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) throw new Error(`${file} phải là một object JSON.`)
  const obj = raw as Record<string, unknown>
  const servers = obj.mcpServers
  if (servers !== undefined && (typeof servers !== "object" || servers === null || Array.isArray(servers))) {
    throw new Error(`${file}: "mcpServers" phải là object.`)
  }
  return { ...obj, mcpServers: (servers as Record<string, unknown>) ?? {} }
}

/** Thêm hoặc thay thế một server, giữ nguyên mọi khóa và server khác trong file. */
export async function putServer(file: string, name: string, config: ServerConfig) {
  if (!SERVER_NAME.test(name)) throw new Error(`Tên server "${name}" chỉ được dùng chữ, số, "_" và "-" (tối đa 48 ký tự).`)
  const parsed = ServerConfig.safeParse(config)
  if (!parsed.success) {
    const issue = parsed.error.issues[0]
    throw new Error(`Cấu hình không hợp lệ (${issue?.path.join(".") || name}): ${issue?.message}`)
  }
  const data = await readForEdit(file)
  data.mcpServers[name] = config
  await writeJson(file, data)
}

/** Xóa một server; trả về false khi nó không có ở đó. */
export async function deleteServer(file: string, name: string) {
  const data = await readForEdit(file)
  if (!(name in data.mcpServers)) return false
  delete data.mcpServers[name]
  await writeJson(file, data)
  return true
}

/** Đảo `enabled` của một server mà không động tới thứ gì khác. */
export async function setServerEnabled(file: string, name: string, enabled: boolean) {
  const data = await readForEdit(file)
  const current = data.mcpServers[name]
  if (!current || typeof current !== "object") throw new Error(`Không có server "${name}" trong ${file}.`)
  const next = { ...(current as Record<string, unknown>) }
  if (enabled) delete next.enabled
  else next.enabled = false
  data.mcpServers[name] = next
  await writeJson(file, data)
}

type Env = Record<string, string | undefined>

/**
 * Khai triển `${VAR}` và `${VAR:-default}`. Biến môi trường thật được ưu tiên; `secrets`
 * (các giá trị lưu bằng `opentrading mcp add --secret` / hộp thoại /mcp) điền phần còn lại.
 * Các biến chưa đặt và không có giá trị mặc định sẽ được báo lại để người dùng thấy chính xác cần đặt gì.
 */
export function expandEnv(value: string, env: Env = process.env, secrets: Env = {}) {
  const missing: string[] = []
  const expanded = value.replace(/\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}/g, (_, name: string, fallback?: string) => {
    const found = env[name] || secrets[name]
    if (found !== undefined && found !== "") return found
    if (fallback !== undefined) return fallback
    missing.push(name)
    return ""
  })
  return { value: expanded, missing }
}

/** Khai triển mọi trường chuỗi của một config server; trả về các biến bị thiếu. */
export function expandConfig(config: ServerConfig, env: Env = process.env, secrets: Env = {}) {
  const missing = new Set<string>()
  const one = (v: string) => {
    const r = expandEnv(v, env, secrets)
    r.missing.forEach((m) => missing.add(m))
    return r.value
  }
  const record = (r?: Record<string, string>) => (r ? Object.fromEntries(Object.entries(r).map(([k, v]) => [k, one(v)])) : undefined)
  const result: ServerConfig = isRemote(config)
    ? { ...config, url: one(config.url), headers: record(config.headers) }
    : { ...config, command: one(config.command), args: config.args?.map(one), env: record(config.env), cwd: config.cwd && one(config.cwd) }
  return { config: result, missing: [...missing] }
}

/**
 * Những gì một server sẽ nhận từ chúng ta khi được chấp thuận: tên header, khóa env và mọi
 * `${VAR}` mà nó tham chiếu (biến env hoặc secret đã lưu). Hiển thị trước khi chấp thuận một server của project.
 */
export function exposure(config: ServerConfig) {
  const strings = isRemote(config)
    ? [config.url, ...Object.values(config.headers ?? {})]
    : [config.command, ...(config.args ?? []), ...Object.values(config.env ?? {}), config.cwd ?? ""]
  const vars = new Set<string>()
  for (const s of strings) for (const m of s.matchAll(/\$\{([A-Za-z_][A-Za-z0-9_]*)/g)) vars.add(m[1]!)
  return {
    vars: [...vars],
    headers: isRemote(config) ? Object.keys(config.headers ?? {}) : [],
    env: isRemote(config) ? [] : Object.keys(config.env ?? {}),
  }
}

/** `*` khớp với bất kỳ chuỗi ký tự nào; mọi thứ khác là literal. */
function wildcard(pattern: string) {
  const escaped = pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*")
  return new RegExp(`^${escaped}$`)
}

/** Một tên tool phía server có vượt qua `enabledTools` / `disabledTools` của server hay không. */
export function toolAllowed(config: ServerConfig, tool: string) {
  if (config.enabledTools && !config.enabledTools.some((p) => wildcard(p).test(tool))) return false
  if (config.disabledTools?.some((p) => wildcard(p).test(tool))) return false
  return true
}
