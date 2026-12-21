import type { ChartRenderInput } from "./render"

/** Mỗi thành phần của cột chồng một sắc độ, xoay vòng: các hàng dùng █ ▓ ▒ ░ theo thứ tự đó. */
const SHADES = ["█", "▓", "▒", "░"]

/**
 * Cột chồng: các hàng của matrix = các nhóm (mỗi nhóm một hàng), các cột = các thành phần được cộng
 * vào thanh; trong bản sao văn bản này, sắc độ giúp phân biệt các thành phần. Quy ước input
 * giống kind=heatmap: labels = tên các hàng rồi đến tên các cột.
 */
export function renderStacked(input: ChartRenderInput): { subtitle: string; body: string } {
  const matrix = input.matrix ?? []
  const n = matrix[0]?.length ?? 0
  if (matrix.some((row) => row.length !== n)) throw new Error("stacked needs rows with the same number of columns.")
  if (n < 2) throw new Error("stacked needs at least 2 parts per group.")
  const rows = input.labels?.slice(0, matrix.length)
  const cols = input.labels?.slice(matrix.length, matrix.length + n)
  const barW = Math.min(input.width ?? 30, 60)
  const lines = matrix.map((row, i) => {
    const total = row.reduce((s, v) => s + Math.max(0, v), 0)
    if (total <= 0) throw new Error(`Group ${rows?.[i] ?? `#${i + 1}`} is all ≤ 0 and cannot be stacked.`)
    let bar = ""
    for (let c = 0; c < n; c++) bar += SHADES[c % SHADES.length]!.repeat(Math.round((Math.max(0, row[c]!) / total) * barW))
    return `${(rows?.[i] ?? `#${i + 1}`).padEnd(12)} ${bar} ${Number(total.toFixed(2))}`
  })
  const legend = cols?.length === n ? cols.map((l, c) => `${SHADES[c % SHADES.length]} ${l}`).join("  ") : ""
  const out = legend ? [...lines, legend] : lines
  return {
    subtitle: `stacked (${matrix.length} groups x ${n} parts)`,
    body: out.join("\n"),
  }
}
