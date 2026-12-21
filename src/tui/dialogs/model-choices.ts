import type { AddedModel } from "../../core/catalog"
import { sameModel, type ModelPrefs, type ModelRef } from "../../core/model-prefs"
import { chatModels } from "../../core/providers"
import { state } from "../state"
import { color } from "../theme"
import type { PickerItem } from "./picker"

/**
  * Danh sách model được nhóm giống hộp thoại model của opencode: ★ Yêu thích, rồi Gần đây (trừ các
  * model yêu thích), rồi mỗi provider đã kết nối một nhóm (provider hiện tại trước, phần còn lại theo
  * tên). Hai nhóm lối tắt biến mất khi đang lọc, nên một lần tìm kiếm liệt kê mỗi model
  * một lần với provider của nó bên cạnh.
 */

export const FAVORITES = "★ Yêu thích"
export const RECENT = "Gần đây"

export type ModelChoice = ModelRef & { unavailable?: string }

export function contextLabel(tokens?: number) {
  if (!tokens) return ""
  return tokens >= 1_000_000 ? `${Math.round(tokens / 100_000) / 10}M` : `${Math.round(tokens / 1000)}k`
}

/** Vì sao một model đã lưu không dùng được lúc này, hoặc undefined khi dùng được. */
export function unavailable(ref: ModelRef): string | undefined {
  if (!state.connected.includes(ref.provider)) return "provider chưa kết nối"
  if (!state.catalog[ref.provider]?.models[ref.model]) return "không còn trong danh mục"
  return undefined
}

const name = (ref: ModelRef) => state.catalog[ref.provider]?.models[ref.model]?.name ?? ref.model
const providerLabel = (id: string) => state.catalog[id]?.name ?? id
const context = (ref: ModelRef) => contextLabel(state.catalog[ref.provider]?.models[ref.model]?.limit?.context)

/**
  * Trong số các model mà một catalog mới đã thêm, những model mà /model liệt kê: các chat model của một provider đã kết nối.
  * Một con số thô trên mọi provider của models.dev phần lớn sẽ nêu tên các model mà người dùng không chọn được.
 */
export function pickableAdded(added: AddedModel[]): AddedModel[] {
  const lists = new Map<string, Set<string>>()
  const listed = (provider: string) => {
    let ids = lists.get(provider)
    if (!ids) {
      const p = state.connected.includes(provider) ? state.catalog[provider] : undefined
      ids = new Set(p ? chatModels(p, []).map((m) => m.id) : [])
      lists.set(provider, ids)
    }
    return ids
  }
  return added.filter((a) => listed(a.provider).has(a.model))
}

/** Định danh hàng ổn định (cùng một model nằm trong một nhóm lối tắt và trong nhóm của provider của nó). */
export const choiceKey = (item: PickerItem<ModelChoice>) => `${item.group ?? ""}|${item.value.provider}/${item.value.model}`

export function modelChoices(opts: { prefs: ModelPrefs; current?: ModelRef; keep?: (ModelRef | undefined)[] }): PickerItem<ModelChoice>[] {
  const { prefs, current } = opts
  const isCurrent = (ref: ModelRef) => current !== undefined && sameModel(ref, current)
  const isFavorite = (ref: ModelRef) => prefs.favorite.some((f) => sameModel(f, ref))

  const shortcut = (ref: ModelRef, group: string): PickerItem<ModelChoice> => {
    const why = unavailable(ref)
    return {
      label: name(ref),
      hint: [providerLabel(ref.provider), context(ref)].filter(Boolean).join(" · "),
      mark: isCurrent(ref) ? "●" : " ",
      right: why ? `[${why}]` : undefined,
      rightColor: color.tx3,
      group,
      shortcut: true,
      value: why ? { ...ref, unavailable: why } : ref,
    }
  }
  const favorites = prefs.favorite.map((ref) => shortcut(ref, FAVORITES))
  const recent = prefs.recent.filter((ref) => !isFavorite(ref) && !unavailable(ref)).map((ref) => shortcut(ref, RECENT))

  const providers = [...state.connected].sort((a, b) => Number(b === current?.provider) - Number(a === current?.provider) || providerLabel(a).localeCompare(providerLabel(b)))
  const byProvider = providers.flatMap((id) => {
    const provider = state.catalog[id]
    if (!provider) return []
    // Các model đã chọn, yêu thích và gần đây vẫn được liệt kê bất kể bộ lọc chat nói gì.
    const keep = [...(opts.keep ?? []), current, ...prefs.favorite, ...prefs.recent].filter((r): r is ModelRef => r?.provider === id).map((r) => r.model)
    return chatModels(provider, keep).map((m): PickerItem<ModelChoice> => {
      const ref = { provider: id, model: m.id }
      return {
        label: m.name,
        hint: [provider.name, contextLabel(m.limit?.context)].filter(Boolean).join(" · "),
        mark: isCurrent(ref) ? "●" : isFavorite(ref) ? "★" : " ",
        markColor: isCurrent(ref) ? color.tang : color.tham,
        group: provider.name,
        value: ref,
      }
    })
  })
  return [...favorites, ...recent, ...byProvider]
}
