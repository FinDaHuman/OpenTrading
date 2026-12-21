import path from "node:path"
import { dataDir } from "./paths"
import { readJson, updateJson } from "./store"

/**
 * Các model yêu thích và dùng gần đây (model.json của opencode): `~/.opentrading/model.json`,
 * được tách riêng khỏi config.json vì TUI ghi nó mỗi lần đổi model.
 */

export interface ModelRef {
  provider: string
  model: string
}

export interface ModelPrefs {
  /** Mới nhất trước. */
  favorite: ModelRef[]
  /** Mới nhất trước, tối đa MAX_RECENT. */
  recent: ModelRef[]
}

export const MAX_RECENT = 10

export const modelPrefsFile = () => path.join(dataDir(), "model.json")

export const sameModel = (a: ModelRef, b: ModelRef) => a.provider === b.provider && a.model === b.model

const refs = (value: unknown): ModelRef[] =>
  Array.isArray(value)
    ? value.filter((r): r is ModelRef => typeof r?.provider === "string" && typeof r?.model === "string").map((r) => ({ provider: r.provider, model: r.model }))
    : []

export async function loadModelPrefs(): Promise<ModelPrefs> {
  const raw = await readJson<Partial<ModelPrefs>>(modelPrefsFile(), {})
  return { favorite: refs(raw.favorite), recent: refs(raw.recent).slice(0, MAX_RECENT) }
}

/** Bản sao của TUI là toàn bộ sự thật, nhưng một model.json có tồn tại mà không đọc được thì không bị thay thế. */
export const saveModelPrefs = (prefs: ModelPrefs) => updateJson<Partial<ModelPrefs>>(modelPrefsFile(), {}, () => prefs)

/** `ref` trở thành model gần đây nhất. */
export function withRecent(prefs: ModelPrefs, ref: ModelRef): ModelPrefs {
  return { ...prefs, recent: [ref, ...prefs.recent.filter((r) => !sameModel(r, ref))].slice(0, MAX_RECENT) }
}

/** Thêm `ref` vào danh sách yêu thích (ở đầu), hoặc bỏ nó ra. */
export function toggleFavorite(prefs: ModelPrefs, ref: ModelRef): ModelPrefs {
  const on = prefs.favorite.some((r) => sameModel(r, ref))
  return { ...prefs, favorite: on ? prefs.favorite.filter((r) => !sameModel(r, ref)) : [ref, ...prefs.favorite] }
}
