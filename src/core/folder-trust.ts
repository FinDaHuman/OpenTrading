import { readdir, realpath, stat } from "node:fs/promises"
import path from "node:path"
import { samePathKey } from "./fs/path-safety"
import { dataDir } from "./paths"
import { readJson, updateJson } from "./store"

/**
 * `.opentrading/skills` và `.opentrading/agents` riêng của một thư mục trở thành một phần của prompt, nên
 * một repo tải về có thể điều khiển agent. Vì `opentrading` mở được mọi thư mục, chúng chỉ được nạp
 * sau khi người dùng tin cậy thư mục đó một lần (giống hộp thoại tin cậy của Claude Code và Codex). `.mcp.json`
 * vẫn giữ cơ chế phê duyệt riêng cho từng server, chặt hơn (src/core/mcp/trust.ts).
 */

export interface ProjectExtras {
  /** `<cwd>/.opentrading` */
  dir: string
  skills: number
  agents: number
}

async function count(dir: string, match: (name: string, isDir: boolean) => Promise<boolean>) {
  const entries = await readdir(dir, { withFileTypes: true }).catch(() => [])
  let n = 0
  for (const e of entries) if (await match(e.name, e.isDirectory())) n++
  return n
}

/**
 * Những gì thư mục sẽ thêm vào, hoặc undefined khi không có gì cần hỏi: không có file skill hay agent
 * nào, hoặc `.opentrading` chính là thư mục dữ liệu của OpenTrading (khi mở ở thư mục home).
 */
export async function projectExtras(cwd: string, data = dataDir()): Promise<ProjectExtras | undefined> {
  const dir = path.join(cwd, ".opentrading")
  const real = await realpath(dir).catch(() => undefined)
  if (!real) return undefined
  if (samePathKey(real) === samePathKey(await realpath(data).catch(() => data))) return undefined
  const skills = await count(path.join(dir, "skills"), async (name, isDir) =>
    isDir ? Boolean((await stat(path.join(dir, "skills", name, "SKILL.md")).catch(() => undefined))?.isFile()) : false,
  )
  const agents = await count(path.join(dir, "agents"), async (name, isDir) => !isDir && name.endsWith(".md"))
  return skills + agents > 0 ? { dir, skills, agents } : undefined
}

type TrustFile = Record<string, { trustedAt: string }>

export class FolderTrust {
  /** Chỉ được tin cậy trong lần chạy này (các thư mục mà quyền tin cậy không bao giờ được lưu). */
  private session = new Set<string>()

  constructor(private file = path.join(dataDir(), "folder-trust.json")) {}

  private async key(cwd: string) {
    return samePathKey(await realpath(cwd).catch(() => cwd))
  }

  async isTrusted(cwd: string) {
    const key = await this.key(cwd)
    return this.session.has(key) || Boolean((await readJson<TrustFile>(this.file, {}))[key])
  }

  /**
   * `remember: false` cho các thư mục quá rộng để bảo đảm một lần cho mãi mãi (home, gốc ổ đĩa:
   * những gì Workspace.fallbackReason đánh dấu); Claude Code cũng giữ quyền tin cậy thư mục home theo từng session.
   */
  async trust(cwd: string, remember = true) {
    const key = await this.key(cwd)
    this.session.add(key)
    if (!remember) return
    await updateJson<TrustFile>(this.file, {}, (data) => ({ ...data, [key]: { trustedAt: new Date().toISOString() } }))
  }
}
