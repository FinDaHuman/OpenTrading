import { z } from "zod"
import type { DeskContext, DeskSize } from "../types"

/** Mã cổ phiếu VN như người dùng gõ ("fpt", " HPG "): đã trim, viết hoa, 3–5 chữ cái hoặc chữ số. */
export const Ticker = z
  .string()
  .trim()
  .transform((s) => s.toUpperCase())
  .pipe(z.string().regex(/^[A-Z0-9]{3,5}$/, "a 3–5 character ticker, e.g. FPT"))

/**
 * Dùng cho AgentOpts.accept trên một scorecard: thẻ phải nói về đúng mã đã được hỏi
 * (bỏ qua hoa thường và khoảng trắng). Thẻ cho mã khác bị từ chối, không bao giờ bị gắn nhãn lại.
 */
export function cardFor(ticker: string) {
  return (card: { ticker?: unknown } | null | undefined): string | undefined => {
    const got = typeof card?.ticker === "string" ? Ticker.safeParse(card.ticker) : undefined
    return got?.success && got.data === ticker ? undefined : `a scorecard for ${String(card?.ticker ?? "(empty)")}, not ${ticker}`
  }
}

/** Các playbook có kiểu coi "unrestricted" là mức (tier) lớn nhất của chúng. */
export const tierOf = (size: DeskSize): "small" | "medium" | "large" => (size === "unrestricted" ? "large" : size)

/** Giữ `max` item đầu tiên và nói rõ những gì bị bỏ ra (không cắt ngầm). */
export function capList<T>(ctx: Pick<DeskContext, "log">, items: readonly T[], max: number, what: string, name: (item: T) => string = String): T[] {
  if (items.length <= max) return [...items]
  const dropped = items.slice(max)
  ctx.log(`Quy mô ${what}: chỉ xét ${max}, bỏ ${dropped.length}: ${dropped.map(name).join(", ")}`)
  return items.slice(0, max)
}

/** "8 mã: FPT, MWG, HPG, … (+5)". */
export function listSummary(items: readonly string[], unit: string, shown = 3) {
  const head = items.slice(0, shown).join(", ")
  return `${items.length} ${unit}: ${head}${items.length > shown ? `, … (+${items.length - shown})` : ""}`
}

/** Một bảng markdown; các ô được làm phẳng thành một dòng và ký tự pipe được escape. */
export function table(header: string[], rows: (string | number | null | undefined)[][]): string {
  const cell = (v: string | number | null | undefined) => (v === null || v === undefined || v === "" ? "—" : String(v).replace(/\s+/g, " ").replace(/\|/g, "\\|"))
  return [`| ${header.join(" | ")} |`, `| ${header.map(() => "---").join(" | ")} |`, ...rows.map((r) => `| ${r.map(cell).join(" | ")} |`)].join("\n")
}

/** Một số cho bảng: tối đa 2 chữ số thập phân, dấu phẩy làm dấu thập phân (kiểu Việt Nam). */
export const num = (v: number | null | undefined, digits = 2) =>
  typeof v === "number" && Number.isFinite(v) ? Number(v.toFixed(digits)).toString().replace(".", ",") : undefined
