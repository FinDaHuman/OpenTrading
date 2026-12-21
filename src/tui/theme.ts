import { RGBA, SyntaxStyle, type NativeResourceOwner } from "@opentui/core"

/** Bảng màu từ HarnessPlan.html — các màu của bảng giá chứng khoán Việt Nam. */
export const color = {
  bg: "#070C12",
  bg2: "#0C131C",
  panel: "#101923",
  panel2: "#0A1017",
  rule: "#1D2937",
  ruleSoft: "#16202B",
  tx: "#D8E1EB",
  tx2: "#8C9BAD",
  tx3: "#5C6C7E",
  /** trần — giá trần, màu tím */
  tran: "#C87BF0",
  /** tăng — giá tăng, màu xanh lá (màu nhấn thương hiệu) */
  tang: "#35D07F",
  /** tham chiếu — giá tham chiếu, màu vàng */
  tham: "#EFC442",
  /** giảm — giá giảm, màu đỏ (lỗi) */
  giam: "#F26464",
  /** sàn — giá sàn, màu xanh lơ */
  san: "#3FD0DE",
} as const

export const rgba = (hex: string) => RGBA.fromHex(hex)

// Một cho mỗi renderer: từ OpenTUI 0.6, một SyntaxStyle nằm trong native scene của renderer.
const markdown = new WeakMap<NativeResourceOwner, SyntaxStyle>()

/**
 * Style cho các scope `markup.*` của renderer markdown (cùng tên scope mà theme của opencode dùng).
 * `owner` là `nativeScene` của renderer (`useRenderer().nativeScene`).
 */
export function markdownStyle(owner: NativeResourceOwner): SyntaxStyle {
  const cached = markdown.get(owner)
  if (cached) return cached
  const style = SyntaxStyle.fromStyles(
    {
      default: { fg: color.tx },
      "markup.heading": { fg: color.tang, bold: true },
      "markup.heading.1": { fg: color.tang, bold: true, underline: true },
      "markup.bold": { fg: color.tx, bold: true },
      "markup.strong": { fg: color.tx, bold: true },
      "markup.italic": { fg: color.tx2, italic: true },
      "markup.list": { fg: color.tham },
      "markup.quote": { fg: color.tx2, italic: true },
      "markup.raw": { fg: color.san },
      "markup.raw.block": { fg: color.san },
      "markup.raw.inline": { fg: color.san },
      "markup.link": { fg: color.san, underline: true },
      "markup.link.label": { fg: color.san, underline: true },
      "markup.link.url": { fg: color.tx3, underline: true },
      conceal: { fg: color.tx3 },
    },
    owner,
  )
  markdown.set(owner, style)
  return style
}

const prompt = new WeakMap<NativeResourceOwner, SyntaxStyle>()

/** Các pill của prompt (`[Pasted text #1 +49 lines]`, `[Image #2]`): chip màu vàng, giống opencode; `@file` màu xanh lơ. */
export function promptStyle(owner: NativeResourceOwner): SyntaxStyle {
  const cached = prompt.get(owner)
  if (cached) return cached
  const style = SyntaxStyle.fromStyles(
    {
      default: { fg: color.tx },
      "extmark.paste": { fg: color.bg, bg: color.tham, bold: true },
      // Pill `@file`: màu xanh lơ, để một file trông khác với một đoạn dán.
      "extmark.file": { fg: color.san, bold: true },
      // Từ khoá ultradesk (Claude Code tô màu ultracode).
      "extmark.desk": { fg: color.tham, bold: true },
    },
    owner,
  )
  prompt.set(owner, style)
  return style
}

/** Trộn tuyến tính hai màu hex, `t` trong khoảng 0..1. */
export function mix(a: string, b: string, t: number): RGBA {
  const x = RGBA.fromHex(a)
  const y = RGBA.fromHex(b)
  return RGBA.fromValues(x.r + (y.r - x.r) * t, x.g + (y.g - x.g) * t, x.b + (y.b - x.b) * t, 1)
}
