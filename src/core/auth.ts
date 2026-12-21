import { loadCatalog } from "./catalog"
import { authFile } from "./paths"
import type { ProviderId } from "./providers"
import { readJson, updateJson } from "./store"

/** Cùng dạng với auth.json của opencode để định dạng quen thuộc. */
export type ApiAuth = { type: "api"; key: string }
type AuthFile = Record<ProviderId, ApiAuth>

/** Key đã lưu trước, sau đó tới bất kỳ biến môi trường nào của provider lấy từ catalog. */
export async function getKey(provider: ProviderId): Promise<string | undefined> {
  const file = await readJson<AuthFile>(authFile(), {})
  if (file[provider]?.key) return file[provider].key
  const env = (await loadCatalog())[provider]?.env ?? []
  for (const name of env) if (process.env[name]) return process.env[name]
  return undefined
}

/** Dưới cùng khóa và cách đọc nghiêm ngặt như config.json: một lần đọc thất bại không bao giờ được làm mất các key khác. */
export async function setKey(provider: ProviderId, key: string) {
  await updateJson<AuthFile>(authFile(), {}, (file) => ({ ...file, [provider]: { type: "api", key: key.trim() } }), { secret: true })
}

/** Các provider có key dùng được, theo thứ tự trong catalog: key đã lưu, rồi biến môi trường. */
export async function connectedProviders(): Promise<ProviderId[]> {
  const [file, catalog] = await Promise.all([readJson<AuthFile>(authFile(), {}), loadCatalog()])
  const stored = Object.keys(file).filter((id) => file[id]?.key && catalog[id])
  const fromEnv = Object.values(catalog)
    .filter((p) => !stored.includes(p.id) && p.env.some((name) => process.env[name]))
    .map((p) => p.id)
  return [...stored, ...fromEnv]
}

/** Chỉ hiện vừa đủ một phần key để nhận ra nó: `gsk_…abcd`. */
export function maskKey(key: string) {
  if (key.length <= 10) return "•".repeat(key.length)
  return `${key.slice(0, 4)}…${key.slice(-4)}`
}
