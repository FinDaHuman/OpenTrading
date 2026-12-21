/**
 * Payload biểu đồ có cấu trúc mà TUI render thành một khung biểu đồ có màu.
 *
 * Core không bao giờ import code UI: đây là JSON thuần, được dùng bởi
 * src/tui/ui/chart-box.tsx. Model chỉ thấy văn bản `output`
 * (xem modelOutput trong registry.ts), nên mang theo phần này tốn 0 token.
 */
export type ChartBar = { o: number; h: number; l: number; c: number; v?: number }
export type ChartPoint = { x: number; y: number }
export type ChartLevel = { price: number; volume: number }

export type ChartData =
  | { kind: "candlestick"; symbol?: string; bars: ChartBar[]; times?: string[]; unit?: string }
  | { kind: "line" | "area" | "sparkline" | "linebox"; symbol?: string; series: number[]; times?: string[]; unit?: string }
  | { kind: "sparkcolumn"; symbol?: string; series: number[]; dirs?: boolean[]; unit?: string }
  | { kind: "bar" | "pie" | "winloss" | "histogram"; symbol?: string; series: number[]; labels?: string[]; unit?: string }
  | { kind: "heatmap" | "multiline" | "stacked" | "boxplot"; symbol?: string; matrix: number[][]; labels?: string[]; times?: string[]; unit?: string }
  | { kind: "waterfall"; symbol?: string; start: number; series: number[]; labels?: string[]; unit?: string }
  | { kind: "scatter"; symbol?: string; points: ChartPoint[]; groups?: number[]; labels?: string[]; unit?: string }
  | { kind: "gauge" | "donut"; symbol?: string; value: number; max: number; unit?: string }
  | { kind: "compare"; title?: string; series: { label: string; values: number[] }[]; domain?: [number, number]; times?: string[]; unit?: string }
  | { kind: "depth"; symbol?: string; bids: ChartLevel[]; asks: ChartLevel[]; depth?: number; unit?: string }

/**
 * Mức thay đổi trong kỳ của một biểu đồ, tính bằng %: từ giá đóng cửa đầu tiên đến giá đóng cửa cuối cùng, cùng gốc cho
 * tóm tắt nến, tiêu đề nến và chart_compare. Undefined khi gốc bằng 0.
 */
export function periodChange(from: number, to: number): number | undefined {
  return from === 0 ? undefined : ((to - from) / Math.abs(from)) * 100
}
