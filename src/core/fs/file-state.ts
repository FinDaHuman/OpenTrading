import { createHash } from "node:crypto"
import { samePathKey } from "./path-safety"

/**
 * Những gì agent đã đọc trong session này, theo từng file: các tool chỉnh sửa yêu cầu đọc toàn bộ trước khi
 * ghi đè hoặc chỉnh sửa, và từ chối khi file đã thay đổi kể từ lúc đó (tool Edit của Claude Code,
 * deepseek fs-observation-policy). Chỉ giữ trong bộ nhớ: một session được resume sẽ phải đọc lại.
 */

export interface Observation {
  mtimeMs: number
  size: number
  /** sha1 của các byte như lúc đọc. */
  hash: string
  /** Toàn bộ file đã được hiển thị: trong một lần đọc, hoặc qua nhiều trang cộng lại phủ từ dòng 1 đến cuối. */
  full: boolean
  /** Các khoảng dòng đã hiển thị đến giờ cho các byte này (đánh số từ 1, bao gồm hai đầu, đã gộp), và số dòng. */
  ranges?: [number, number][]
  lines?: number
  at: number
}

/** Một lần đọc theo trang: các dòng `first`–`last` trong tổng `lines`, mọi dòng được hiển thị trọn vẹn. */
export interface ReadRange {
  first: number
  last: number
  lines: number
}

export const hashBytes = (bytes: Uint8Array) => createHash("sha1").update(bytes).digest("hex")

/** Đã sắp xếp, các khoảng chạm nhau hoặc chồng lấn được nối lại. */
function mergeRanges(ranges: [number, number][]): [number, number][] {
  const out: [number, number][] = []
  for (const [a, b] of [...ranges].sort((x, y) => x[0] - y[0])) {
    const last = out.at(-1)
    if (last && a <= last[1] + 1) last[1] = Math.max(last[1], b)
    else out.push([a, b])
  }
  return out
}

export class FileState {
  private seen = new Map<string, Observation>()

  /**
   * `range`: các dòng mà lần đọc này hiển thị trọn vẹn. Các trang của cùng các byte được cộng dồn: khi chúng
   * phủ từ 1 đến EOF không có khoảng trống, file được tính là đã đọc đầy đủ. Trang có dòng bị cắt không truyền
   * range nào, nên nó không bao giờ được tính.
   */
  record(abs: string, obs: Omit<Observation, "at" | "ranges" | "lines">, range?: ReadRange) {
    const key = samePathKey(abs)
    const prev = this.seen.get(key)
    const same = prev?.hash === obs.hash
    const lines = range?.lines ?? (same ? prev?.lines : undefined)
    const ranges = mergeRanges([...(same ? (prev?.ranges ?? []) : []), ...(range ? [[range.first, range.last] as [number, number]] : [])])
    const covered = lines !== undefined && ranges.length === 1 && ranges[0]![0] <= 1 && ranges[0]![1] >= lines
    // Một lần đọc một phần sau lần đọc đầy đủ của cùng các byte vẫn giữ cờ đầy đủ.
    const full = obs.full || (same && prev?.full === true) || covered
    this.seen.set(key, { ...obs, full, ...(ranges.length ? { ranges } : {}), ...(lines !== undefined ? { lines } : {}), at: Date.now() })
  }

  get(abs: string): Observation | undefined {
    return this.seen.get(samePathKey(abs))
  }

  forget(abs: string) {
    this.seen.delete(samePathKey(abs))
  }

  clear() {
    this.seen.clear()
  }
}
