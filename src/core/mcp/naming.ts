import { createHash } from "node:crypto"

/** Giới hạn tên tool của provider: phần lớn chấp nhận [A-Za-z0-9_-] tối đa 64 ký tự. */
export const MAX_TOOL_NAME = 64

export const sanitize = (value: string) => value.replace(/[^A-Za-z0-9_-]/g, "_")

export const serverPrefix = (server: string) => `mcp__${sanitize(server)}__`

/**
 * Tên mà model nhìn thấy cho một MCP tool: `mcp__<server>__<tool>`.
 * Nếu tên quá dài hoặc trùng với một tên đã có, nó được rút gọn và gắn thêm một
 * hash ngắn của danh tính gốc, để hai tool khác nhau không bao giờ dùng chung một tên.
 * Tên server/tool gốc được giữ riêng để dùng cho lần gọi MCP thật.
 */
export function toolName(server: string, tool: string, taken: ReadonlySet<string> = new Set()) {
  const base = serverPrefix(server) + sanitize(tool)
  if (base.length <= MAX_TOOL_NAME && !taken.has(base)) return base
  // Bản thân tên rút gọn cũng có thể đã bị dùng (tên gốc của tool khác có thể trùng với nó): thêm
  // bộ đếm vào hash cho đến khi tên còn trống. Kết quả xác định với cùng một tập tên.
  for (let n = 0; ; n++) {
    const hash = createHash("sha1")
      .update(`${server}\u0000${tool}${n ? `\u0000${n}` : ""}`)
      .digest("hex")
      .slice(0, 8)
    const name = `${base.slice(0, MAX_TOOL_NAME - hash.length - 1)}_${hash}`
    if (!taken.has(name)) return name
  }
}
