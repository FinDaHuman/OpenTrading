import { expect, test } from "bun:test"
import { readFileSync, readdirSync } from "node:fs"
import path from "node:path"
import { CALL_TAGS, HARNESS_TAGS, isCallTag, markupStreamFilter, NOTE_TAGS, stripMarkup } from "../src/core/loop/markup"
import { isEmptyAnswer, stripEchoes } from "../src/core/loop/stop-gate"
import { REMINDER_TAG } from "../src/core/reminder-tag"
import { COMPACT_TAG } from "../src/core/compact-marker"
import { DESK_TAG } from "../src/core/desk/notification"
import { NOTICE_TAG } from "../src/core/subagents/notification"
import { META_TAG } from "../src/core/subagents/result"
import { MENTION_TAG } from "../src/core/mentions"

/** Mọi cách cắt `text` thành hai hoặc ba mẩu đều cho ra kết quả giống như toàn bộ văn bản. */
function streamed(text: string, cuts: number[]) {
  const f = markupStreamFilter()
  let out = ""
  let at = 0
  for (const cut of [...cuts, text.length]) {
    out += f.push(text.slice(at, cut))
    at = cut
  }
  return out + f.end()
}

function expectStreamAgrees(text: string) {
  const f = markupStreamFilter()
  const whole = f.push(text) + f.end()
  for (let i = 0; i <= text.length; i++) {
    expect(streamed(text, [i])).toBe(whole)
    for (let j = i; j <= text.length; j += 7) expect(streamed(text, [i, j])).toBe(whole)
  }
}

// --- Mẫu thật (eval m6 13/11, 40a 08/11, các session đã lưu) ---

const M6 =
  "<nhac_nho>\nViệc cần làm: Lấy giá đóng cửa HPG ngày 31/10/2026 và 30/09/2026. Sau đó trả lời câu hỏi của người dùng.\n</nhac_nho>\n<nhac_nho>\nDanh sách việc của bạn:\n- [in_progress] Lấy giá đóng cửa HPG ngày 31/10/2026 và 30/09/2026\n- [pending] Tính % thay đổi và tổng tiền mua 1.500 cổ phiếu\n</nhac_nho>"

test("13/11 m6: an answer made only of self-made <nhac_nho> blocks is empty", () => {
  expect(stripMarkup(M6)).toEqual({ text: "", tags: ["nhac_nho"] })
  expect(isEmptyAnswer(M6)).toBe(true)
  expectStreamAgrees(M6)
})

test("40a: a todo_write call written as text around the answer goes, the answer stays", () => {
  const text =
    '<todo_write>{ "todos": [{ "content": "Lấy giá FPT", "status": "in_progress" }] }</todo_write>\n\nFPT đóng cửa 96.500 đồng ngày 07/11/2026.\n\n<todo_write>\n{ "todos": [{ "content": "Lấy giá FPT", "status": "completed" }] }\n</todo_write>'
  expect(stripMarkup(text)).toEqual({ text: "FPT đóng cửa 96.500 đồng ngày 07/11/2026.", tags: ["todo_write"] })
  expectStreamAgrees(text)
})

test("fake tool calls in Hermes/Qwen/GLM form go, stray closing tags too", () => {
  expect(stripMarkup("Tôi sẽ gọi các tool cùng lúc.<tool_call>vn_quote_history<param_key>limit</param_key><param_value>60</param_value></tool_call>").text).toBe(
    "Tôi sẽ gọi các tool cùng lúc.",
  )
  expect(stripMarkup("<function=mcp__opentrading__vn_quote_history>\n<parameter=symbol>\nHPG\n</parameter>\n</function>\nGiá HPG?").text).toBe("Giá HPG?")
  expect(stripMarkup("T the the réforme\n</parameter>\n>\n</function>\n").text).toBe("T the the réforme\n>")
})

// --- DeepSeek DSML (issue #268 bug 2, issue #278 R2): thanh dọc là U+FF5C, có thể có dấu cách theo sau ---

const DSML_268 =
  'Kết quả:\n<｜DSML｜function_calls>\n<｜DSML｜invoke name="calculate">\n<｜DSML｜parameter name="expression" string="true">1+2</｜DSML｜parameter>\n</｜DSML｜invoke>\n</｜DSML｜function_calls>'
/** Văn bản cuối của lần thử c1-chg-402, bị cắt tại chỗ benchmark đã cắt. */
const DSML_278 =
  '<｜DSML｜ calls>\n<｜DSML｜ invoke name="calculate">\n<｜DSML｜ parameter name="expression" string="true">(52.7 - 58.2) * 1000</｜DSML｜ parameter>\n'

test("a DeepSeek DSML tool call goes, closed or cut, with or without the space", () => {
  expect(stripMarkup(DSML_268)).toEqual({ text: "Kết quả:", tags: ["dsml"] })
  expect(stripMarkup(DSML_278)).toEqual({ text: "", tags: ["dsml"] })
  expect(isEmptyAnswer(DSML_278)).toBe(true)
  // Mở ra giữa câu và không bao giờ đóng lại: vẫn là một lệnh gọi, không có văn xuôi nào gọi tên một tag như thế.
  expect(stripMarkup('Để tính: <｜DSML｜ invoke name="shell"> python3 -c "print(1)"').text).toBe("Để tính:")
  // Phần còn lại của một lệnh gọi: chỉ các tag đóng, và thanh dọc ASCII.
  expect(stripMarkup("Xong.\n</｜DSML｜ parameter>\n</｜DSML｜ invoke>").text).toBe("Xong.")
  expect(stripMarkup('<|DSML|invoke name="shell">x</|DSML|invoke>FPT tăng.').text).toBe("FPT tăng.")
  expect(stripMarkup("Thẻ `<｜DSML｜ invoke>` là cú pháp của DeepSeek.").tags).toEqual([])
  for (const text of [DSML_268, DSML_278, "a <｜ b < ｜DSML｜ c <｜DSMX｜ d", 'Số <｜DSML｜ invoke name="x">1</｜DSML｜ invoke> hết.']) expectStreamAgrees(text)
  expect(stripMarkup("a <｜ b < ｜DSML｜ c <｜DSMX｜ d").tags).toEqual([])
})

test("the stream never shows a piece of a DSML call, at any chunk boundary", () => {
  for (let i = 0; i <= DSML_268.length; i++) {
    const f = markupStreamFilter()
    const shown = f.push(DSML_268.slice(0, i))
    expect(shown).not.toContain("DSML")
    expect(shown).not.toContain("<")
  }
})

test("isCallTag: a call written as text, not a harness tag or a working note", () => {
  expect(["dsml", "tool_call", "invoke", "todo_write"].map(isCallTag)).toEqual([true, true, true, true])
  expect(["nhac_nho", "thought", "bat_bien"].map(isCallTag)).toEqual([false, false, false])
})

test("working notes go; a note that never closes takes the rest of the step with it", () => {
  expect(stripMarkup("\n\n<thought>\nDữ liệu đã có: P/E = 4.77\n</thought>\nVCB: P/E 4,77 lần.").text).toBe("VCB: P/E 4,77 lần.")
  expect(stripMarkup("\n\n<phan_tich_tool>\n- `stock_overview`: P/E ~8.36\n- OCF/LNST: Tôi cần OCF.").text).toBe("")
})

test("a tag named in prose or code is left alone (stored answers 21/10, 03/11)", () => {
  for (const text of [
    "Kịch bản Bull và Bear, không khuyến nghị mua/bán (theo `<bat_bien>`).",
    "Kết quả sẽ tự động gửi đến trong thông báo `<thong_bao_desk>` khi quá trình hoàn tất.",
    "Không khuyến nghị (theo <bat_bien> của hệ thống) — VIC tăng 6,99%.",
    "```xml\n<nhac_nho>\nví dụ\n</nhac_nho>\n```",
    "Giá < 20.000 đồng, P/E <10 lần, <b>đậm</b>, a<br>b, <data> rồi chữ.",
    "| Mã | Ghi chú |\n|---|---|\n| HPG | <br> |",
  ]) {
    expect(stripMarkup(text)).toEqual({ text, tags: [] })
    expectStreamAgrees(text)
  }
})

test("an unknown tag is a tool call only when JSON follows it", () => {
  expect(stripMarkup('<watchlist_add>{"symbol":"FPT"}</watchlist_add>Đã xong.').text).toBe("Đã xong.")
  expect(stripMarkup("<ghi_chu>FPT tốt</ghi_chu>").tags).toEqual([])
})

test("stripEchoes keeps its line rules and adds the markup; markup: false keeps markup", () => {
  expect(stripEchoes("<nhac_nho>\nx\n</nhac_nho>\n*(Đã hoàn thành các việc cần làm)*\nVCB tốt.")).toBe("VCB tốt.")
  expect(stripEchoes("<nhac_nho>x</nhac_nho>", { markup: false })).toBe("<nhac_nho>x</nhac_nho>")
})

test("the stream never shows a piece of a block, at any chunk boundary", () => {
  const text = "Mở đầu.\n<nhac_nho>\nbí mật\n</nhac_nho>\nKết luận `<x>` và ```\n<thought>giữ</thought>\n```\nHết."
  expectStreamAgrees(text)
  for (let i = 0; i <= text.length; i++) {
    const f = markupStreamFilter()
    const shown = f.push(text.slice(0, i))
    expect(shown).not.toContain("bí mật")
    expect(shown).not.toMatch(/<n(h(a(c(_(n(ho?)?)?)?)?)?)?$/)
  }
})

test("a memory card block is left for the card filter, whatever its body looks like", () => {
  for (const text of [
    'Kết luận.\n<the_goi_y loai="bai_hoc">\ntieu_de: Chờ BCTC\ntom_tat: x\n</the_goi_y>',
    'Kết luận.\n<the_goi_y>{"a":1}</the_goi_y>',
  ]) {
    expect(stripMarkup(text)).toEqual({ text, tags: [] })
    expectStreamAgrees(text)
  }
})

// --- Danh sách tag luôn khớp với những gì harness gửi ---

test("HARNESS_TAGS holds every tag the harness emits and every tag in prompts/", () => {
  const listed = new Set<string>(HARNESS_TAGS)
  for (const tag of [REMINDER_TAG, COMPACT_TAG, DESK_TAG, NOTICE_TAG, META_TAG, MENTION_TAG, "viec_can_lam_luu", "memory_lien_quan", "ket_qua", "quyen_tep", "tool_hoan"])
    expect(listed.has(tag)).toBe(true)
  const dir = path.join(import.meta.dir, "..", "prompts")
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".md"))) {
    for (const m of readFileSync(path.join(dir, file), "utf8").matchAll(/<([a-z][a-z_]{2,30})>/g)) expect(listed.has(m[1]!)).toBe(true)
  }
  // Thẻ memory là một phần của câu trả lời (cards/stream.ts), không bao giờ là markup.
  expect([...HARNESS_TAGS, ...CALL_TAGS, ...NOTE_TAGS]).not.toContain("the_goi_y")
})
