import { createHash } from "node:crypto"
import path from "node:path"
import { readJson, updateJson } from "../store"
import type { ServerConfig } from "./config"

/**
 * Một `.mcp.json` bên trong repo có thể khiến ta chạy lệnh tùy ý, nên các server của project
 * cần được phê duyệt một lần. Phê duyệt gắn với đường dẫn project, tên server
 * và thứ nó chạy — sửa lệnh hoặc URL sẽ hỏi lại.
 */
type TrustFile = Record<string, { approvedAt: string }>

/**
 * Mọi thứ quyết định code nào được chạy. `env` và `cwd` cũng tính: NODE_OPTIONS,
 * PYTHONPATH hoặc một thư mục làm việc khác có thể khiến cùng một lệnh chạy code khác.
 * Dùng config gốc (chưa expand), nên việc xoay vòng một secret trong môi trường không hỏi lại.
 */
export function fingerprint(config: ServerConfig) {
  // Header (kể cả placeholder `${VAR}`) cũng tính: một header có thể gửi secret đã lưu tới
  // URL, nên thay đổi secret nào đi đâu phải hỏi lại.
  const what =
    "url" in config
      ? {
          type: config.type,
          url: config.url,
          headers: Object.entries(config.headers ?? {}).sort(([a], [b]) => a.localeCompare(b)),
          oauth: config.oauth ?? null,
        }
      : {
          command: config.command,
          args: config.args ?? [],
          cwd: config.cwd ?? null,
          env: Object.entries(config.env ?? {}).sort(([a], [b]) => a.localeCompare(b)),
        }
  return createHash("sha256").update(JSON.stringify(what)).digest("hex").slice(0, 16)
}

export function trustKey(cwd: string, name: string, config: ServerConfig) {
  return `${path.resolve(cwd)}::${name}::${fingerprint(config)}`
}

export class TrustStore {
  constructor(private file: string) {}

  async isTrusted(key: string) {
    const data = await readJson<TrustFile>(this.file, {})
    return Boolean(data[key])
  }

  async trust(key: string) {
    await updateJson<TrustFile>(this.file, {}, (data) => ({ ...data, [key]: { approvedAt: new Date().toISOString() } }))
  }
}
