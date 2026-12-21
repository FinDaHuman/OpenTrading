/**
 * Các dòng có điều kiện trong prompts/*.md: một quy tắc chỉ có nghĩa khi có tool nào đó hoặc với nơi gọi nào đó
 * thì ghi rõ ngay chỗ nó được viết, và assemble bỏ nó ra khi lượt không thoả điều kiện.
 *
 * - Một dòng: kết thúc bằng `<!-- khi: shell -->`.
 * - Nhiều dòng: một dòng `<!-- khi: chart_render -->` mở một block, một dòng `<!-- /khi -->` đóng nó
 *   (block không lồng nhau).
 * - Một điều kiện là các phương án tách bằng `|`, mỗi phương án là một danh sách cách nhau bởi dấu phẩy, tất cả phải đúng. Một term là
 *   `terminal` hoặc `machine` (profile của prompt), `memory` (notebook đang bật), hoặc tên một tool;
 *   `!term` phủ định nó.
 *
 * Tool được tính khi lượt khai báo chúng, kể cả tool trì hoãn (deferred), nên việc load một tool deferred
 * không bao giờ làm thay đổi system prompt (phần tiền tố đã cache giữ nguyên từng byte).
 *
 * Một term nằm ngoài GATE_TERMS sẽ throw: nếu không, một lỗi gõ (`termnial`, `chart_redner`) sẽ âm thầm bỏ dòng của nó
 * mà không báo gì, đúng lỗi mà `MACHINE_DROPPED_TOOL_LINES` cũ (khớp theo tiền tố) từng gặp.
 */

/** Các term mà một điều kiện được dùng: các profile, notebook, và các tool có sẵn mà một dòng prompt phụ thuộc vào. */
export const GATE_TERMS: ReadonlySet<string> = new Set(["terminal", "machine", "memory", "shell", "chart_render", "memory_read"])

export interface GateContext {
  tools: ReadonlySet<string>
  profile: "terminal" | "machine"
  memory: boolean
}

const LINE = /\s*<!--\s*khi:\s*([^>]*?)\s*-->\s*$/
const OPEN = /^\s*<!--\s*khi:\s*([^>]*?)\s*-->\s*$/
const CLOSE = /^\s*<!--\s*\/khi\s*-->\s*$/

function terms(condition: string): string[][] {
  const alts = condition.split("|").map((alt) => alt.split(",").map((t) => t.trim()).filter(Boolean))
  for (const alt of alts) {
    if (!alt.length) throw new Error(`prompt gate: empty alternative in "khi: ${condition}"`)
    for (const t of alt) {
      const name = t.startsWith("!") ? t.slice(1).trim() : t
      if (!GATE_TERMS.has(name)) throw new Error(`prompt gate: unknown term "${name}" in "khi: ${condition}" (known: ${[...GATE_TERMS].join(", ")})`)
    }
  }
  return alts
}

function term(raw: string, ctx: GateContext): boolean {
  const negate = raw.startsWith("!")
  const name = negate ? raw.slice(1).trim() : raw
  const value =
    name === "terminal" || name === "machine" ? ctx.profile === name : name === "memory" ? ctx.memory : ctx.tools.has(name)
  return negate ? !value : value
}

/**
 * Một điều kiện `khi:` có đúng hay không; khi không có context thì mọi điều kiện đều đúng (prompt rộng nhất).
 * Throw khi gặp term ngoài GATE_TERMS, dù có hay không có context.
 */
export function holds(condition: string, ctx: GateContext | undefined): boolean {
  const alts = terms(condition)
  if (!ctx) return true
  return alts.some((alt) => alt.every((t) => term(t, ctx)))
}

/**
 * Văn bản prompt cho lượt này: các dòng có điều kiện sai bị bỏ, mọi marker bị xoá.
 * Không có context thì mọi dòng được giữ (dùng để ước kích thước prompt rộng nhất mà một role có thể nhận).
 */
export function gate(text: string, ctx: GateContext | undefined): string
export function gate(text: string | undefined, ctx: GateContext | undefined): string | undefined
export function gate(text: string | undefined, ctx: GateContext | undefined): string | undefined {
  if (text === undefined) return undefined
  const out: string[] = []
  let block: boolean | undefined
  for (const line of text.split("\n")) {
    const open = OPEN.exec(line)
    if (open) {
      if (block !== undefined) throw new Error("prompt gate: <!-- khi: … --> blocks do not nest")
      block = holds(open[1]!, ctx)
      continue
    }
    if (CLOSE.test(line)) {
      if (block === undefined) throw new Error("prompt gate: <!-- /khi --> without an open block")
      block = undefined
      continue
    }
    if (block === false) continue
    const inline = LINE.exec(line)
    if (inline) {
      if (holds(inline[1]!, ctx)) out.push(line.slice(0, inline.index))
      continue
    }
    out.push(line)
  }
  if (block !== undefined) throw new Error("prompt gate: <!-- khi: … --> block not closed")
  return out.join("\n")
}
