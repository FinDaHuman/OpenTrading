import type { ChartRenderInput } from "./render"

/**
 * Biểu đồ tròn nhiều phần dưới dạng thanh tỉ lệ: mỗi phần một hàng, % trên tổng, sắp xếp
 * giảm dần. Một biểu đồ tròn bằng văn bản vẽ bằng cung giả sẽ không đọc được trong TUI; các thanh tỉ lệ
 * cùng chiều rộng giữ cho kích thước các phần dễ đọc (cùng kiểu với kind=bar).
 */
export function renderPie(input: ChartRenderInput): { subtitle: string; body: string } {
  const series = input.series ?? []
  if (series.length < 2) throw new Error(`pie needs a series of at least 2 slices, got ${series.length}.`)
  const positive = series.filter((v) => v > 0)
  if (positive.length === 0) throw new Error("pie needs at least one slice > 0; all values are ≤ 0.")
  const total = positive.reduce((s, v) => s + v, 0)
  const barMax = Math.min(input.width ?? 24, 60)
  const rows = series
    .map((v, i) => ({ label: input.labels?.[i] ?? `#${i + 1}`, value: v }))
    .filter((s) => s.value > 0)
    .sort((a, b) => b.value - a.value)
    .map((s) => {
      const bar = "█".repeat(Math.max(1, Math.round((s.value / total) * barMax)))
      return `${s.label.padEnd(12)} ${bar} ${((s.value / total) * 100).toFixed(1)}%`
    })
  const skipped = series.length - rows.length
  return {
    subtitle: `pie (${rows.length} slices${skipped ? `, ${skipped} slices ≤0 dropped` : ""}, total 100%)`,
    body: rows.join("\n"),
  }
}
