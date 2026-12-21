import { createHash } from "node:crypto"
import path from "node:path"
import type { OAuthClientInformationMixed, OAuthTokens } from "@modelcontextprotocol/sdk/shared/auth.js"
import { readJson, updateJson } from "../store"

/**
 * `~/.opentrading/mcp-auth.json` (mode 0600 trừ trên Windows): mọi thứ bí mật về MCP.
 * - `env`: giá trị cho `${NAME}` trong mcp.json (token của nhóm, PAT) để chúng không bao giờ nằm trong config.
 * - `oauth`: thông tin đăng ký client OAuth và token theo từng server, khóa theo tên + hash URL để
 *   server đổi URL bắt đầu lại từ đầu thay vì gửi token tới một host mới.
 */
export interface OAuthRecord {
  serverUrl: string
  clientInfo?: OAuthClientInformationMixed
  /** Cổng callback mà client đã được đăng ký cùng — redirect URI của nó phải giữ nguyên. */
  callbackPort?: number
  tokens?: OAuthTokens
  /** Epoch ms; suy ra từ `expires_in` khi lưu token. */
  expiresAt?: number
}

interface McpAuthFile {
  env?: Record<string, string>
  oauth?: Record<string, OAuthRecord>
}

export const mcpAuthFile = (home: string) => path.join(home, "mcp-auth.json")

export function oauthKey(name: string, url: string) {
  return `${name}|${createHash("sha256").update(url).digest("hex").slice(0, 16)}`
}

async function read(home: string) {
  return readJson<McpAuthFile>(mcpAuthFile(home), {})
}

/** Các luồng OAuth / refresh song song không được làm mất thay đổi của nhau, cũng như một file đọc thất bại. */
async function update(home: string, change: (data: McpAuthFile) => void) {
  await updateJson<McpAuthFile>(
    mcpAuthFile(home),
    {},
    (data) => {
      change(data)
      return data
    },
    { secret: true },
  )
}

export async function secretEnv(home: string): Promise<Record<string, string>> {
  return (await read(home)).env ?? {}
}

export async function setSecretEnv(home: string, name: string, value: string | undefined) {
  await update(home, (data) => {
    data.env ??= {}
    if (value === undefined) delete data.env[name]
    else data.env[name] = value
  })
}

export async function readOAuth(home: string, key: string): Promise<OAuthRecord | undefined> {
  return (await read(home)).oauth?.[key]
}

export async function writeOAuth(home: string, key: string, record: OAuthRecord | undefined) {
  await update(home, (data) => {
    data.oauth ??= {}
    if (record === undefined) delete data.oauth[key]
    else data.oauth[key] = record
  })
}

/** Xóa mọi bản ghi OAuth của một server, bất kể nó được lưu dưới URL nào. */
export async function clearOAuth(home: string, name: string) {
  await update(home, (data) => {
    for (const key of Object.keys(data.oauth ?? {})) if (key.startsWith(`${name}|`)) delete data.oauth![key]
  })
}
