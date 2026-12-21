/**
 * Các tool mà issue #278 đã gộp vào tool khác: tên cũ, tool tiếp quản nó, và
 * giá trị `action` / `kind` mà tool cũ trở thành. Config viết cho tên cũ vẫn hoạt động:
 * quy tắc deny/ask khớp đúng các lời gọi như trước (permission/index.ts), `tools` /
 * `disallowedTools` của agent không bao giờ cấp nhiều hơn trước (agents/resolve.ts), và lời gọi bằng tên
 * cũ trong một hội thoại được mở lại sẽ chạy như tool mới (agent.ts repairCall).
 */
export interface Renamed {
  tool: string
  field: string
  value: string
  /** Tool cũ có ghi dữ liệu (watchlist create/add/…): agent liệt kê nó không được chỉ nhận biến thể chỉ đọc. */
  writes?: boolean
  /** Input của tool cũ đặt vào các trường của tool mới (đối số đổi tên hoặc đổi cấu trúc). */
  adapt?: (input: Record<string, unknown>) => Record<string, unknown>
}

const watchlist = (action: string, writes = true): Renamed => ({ tool: "watchlist_local", field: "action", value: action, writes })

/** chart_compare nhận `title`, `series: [{label, values}]` và `width` hẹp hơn; chart_render nhận symbol, labels + matrix. */
function adaptCompare(input: Record<string, unknown>) {
  const { title, series, width, ymin: _ymin, ymax: _ymax, ...rest } = input
  const out: Record<string, unknown> = { ...rest }
  if (typeof title === "string" && out.symbol === undefined) out.symbol = title
  if (Array.isArray(series) && series.every((s) => s && typeof s === "object" && !Array.isArray(s))) {
    out.labels = series.map((s) => (s as { label?: unknown }).label)
    out.matrix = series.map((s) => (s as { values?: unknown }).values)
  }
  if (typeof width === "number" && width >= 20) out.width = width
  return out
}

/** `depth` của chart_depth (số mức mỗi bên) là `levels` của chart_render. */
function adaptDepth(input: Record<string, unknown>) {
  const { depth, ...rest } = input
  return depth !== undefined && rest.levels === undefined ? { ...rest, levels: depth } : rest
}

export const RENAMED_TOOLS: Readonly<Record<string, Renamed>> = {
  watchlist_local_list: watchlist("list", false),
  watchlist_local_get: watchlist("get", false),
  watchlist_local_create: watchlist("create"),
  watchlist_local_add: watchlist("add"),
  watchlist_local_remove: watchlist("remove"),
  watchlist_local_rename: watchlist("rename"),
  watchlist_local_delete: watchlist("delete"),
  chart_compare: { tool: "chart_render", field: "kind", value: "compare", adapt: adaptCompare },
  chart_depth: { tool: "chart_render", field: "kind", value: "depth", adapt: adaptDepth },
}

/** Input của lời gọi bằng tên cũ theo dạng tool mới nhận: đổi cấu trúc, rồi đặt action/kind. */
export function renamedInput(to: Renamed, input: Record<string, unknown>): Record<string, unknown> {
  return { ...(to.adapt ? to.adapt(input) : input), [to.field]: to.value }
}

/** Các tên cũ mà `matches` chấp nhận, có lời gọi giờ chuyển tới `tool` với input này. */
export function renamedCallMatches(matches: (oldName: string) => boolean, tool: string, input: unknown): boolean {
  for (const [old, to] of Object.entries(RENAMED_TOOLS)) {
    if (to.tool !== tool || !matches(old)) continue
    if ((input as Record<string, unknown> | undefined)?.[to.field] === to.value) return true
  }
  return false
}

/**
 * Các tên cũ của `tool` mà một danh sách mẫu cấp tool (tools / disallowedTools của agent) nêu ra:
 * `matched`, và `all` = mọi tên cũ của tool đó (một wildcard như `watchlist_local_*`).
 */
export function renamedToolNames(matches: (oldName: string) => boolean, tool: string): { matched: Renamed[]; all: boolean } {
  const olds = Object.entries(RENAMED_TOOLS).filter(([, to]) => to.tool === tool)
  const matched = olds.filter(([old]) => matches(old)).map(([, to]) => to)
  return { matched, all: olds.length > 0 && matched.length === olds.length }
}
