/**
 * Wordmark OpenTrading: chữ dựng bằng khối góc phần tư bo tròn, cao 3 dòng.
 * "Open" được render bằng màu chữ, "Trading" bằng màu xanh lá của thương hiệu.
 */
const GLYPHS: Record<string, [string, string, string]> = {
  O: ["▟▀▀▙", "█  █", "▜▄▄▛"],
  P: ["█▀▀▙", "█▄▄▛", "█   "],
  E: ["█▀▀▀", "█▀▀ ", "█▄▄▄"],
  N: ["█▀▀▙", "█  █", "█  █"],
  T: ["▀█▀", " █ ", " █ "],
  R: ["█▀▀▙", "█▄▄▛", "█ ▝▙"],
  A: ["▟▀▀▙", "█▄▄█", "█  █"],
  D: ["█▀▀▙", "█  █", "█▄▄▛"],
  I: ["▀", "█", "█"],
  G: ["▟▀▀▀", "█ ▀█", "▜▄▄█"],
}

function word(text: string): string[] {
  const rows = ["", "", ""]
  for (const ch of text) {
    const g = GLYPHS[ch]!
    for (let r = 0; r < 3; r++) rows[r] += g[r] + " "
  }
  return rows.map((r) => r.trimEnd())
}

export const logo = { left: word("OPEN"), right: word("TRADING") }
