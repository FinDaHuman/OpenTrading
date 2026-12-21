import { expect, test } from "bun:test"
import type { ModelMessage } from "ai"
import { claimsFetch, ESTIMATE_RULE, figureSources, isDraft, isEmptyAnswer, isFragment, judgeStop, MAX_RECOVERIES, RESCUE_ANSWER_NOW, RESCUE_DRAFT, RESCUE_EMPTY_FINAL, RESCUE_DRAFT_FETCH, RESCUE_TEXT_CALL, ranDataTool, stripEchoes, ungroundedInTurn, unfetchedFigures, type LastStep } from "../src/core/loop/stop-gate"
import { DERIVED } from "../src/core/loop/figures"
import { DRAFT } from "./fixtures/draft-answer"

const step = (over: Partial<LastStep>): LastStep => ({ text: "", toolNames: [], finish: "stop", ...over })

test("a final answer that repeats the user's question is recovered once", () => {
  const userText = "Đọc trang https://vi.wikipedia.org/wiki/VN-Index bằng web_fetch và cho biết VN-Index bắt đầu được tính từ ngày nào, với giá trị gốc bao nhiêu điểm."
  const text = "Trang Wikipedia này ghi rằng VN-Index được tính từ ngày nào và với giá trị gốc bao nhiêu điểm?\nVN-Index bắt đầu được tính từ ngày nào, với giá trị gốc bao nhiêu điểm?"
  const echoed = step({ text, userText, fetchedData: true })
  expect(judgeStop(echoed, [])).toMatchObject({ action: "continue", kind: "question-echo", toolChoice: "none" })
  expect(judgeStop(echoed, ["question-echo"])).toEqual({ action: "give-up", kind: "question-echo" })
  for (const marker of [(n: number) => `${n}. `, (n: number) => `${n}) `, () => "- ", () => "* "]) {
    for (const eol of ["\n", "\r\n\r\n"]) {
      const listed = text.split("\n").map((line, index) => marker(index + 1) + line).join(eol)
      expect(judgeStop({ ...echoed, text: listed }, [])).toMatchObject({ action: "continue", kind: "question-echo" })
    }
  }
  expect(judgeStop(step({ ...echoed, text: `${text}\nVN-Index bắt đầu ngày 28/07/2000 với 100 điểm.` }), [])).toEqual({ action: "accept" })
  expect(judgeStop(step({ ...echoed, text: "Bạn muốn tôi so sánh giai đoạn nào?" }), [])).toEqual({ action: "accept" })
  expect(judgeStop(step({ ...echoed, fetchedData: false }), [])).toEqual({ action: "accept" })
})

test("a clarifying question close to the user's words is not an echo", () => {
  const userText = "So sánh FPT và CMG giai đoạn nào tốt hơn về lợi nhuận và biên gộp trong 5 năm?"
  for (const text of [
    "Bạn muốn so sánh FPT và CMG giai đoạn nào trong 5 năm?",
    "So sánh FPT và CMG về lợi nhuận hay biên gộp?",
    "So sánh lợi nhuận FPT và CMG theo quý hay theo năm?",
    "Anh đang hỏi về lợi nhuận và biên gộp của FPT và CMG giai đoạn nào?",
    "Bạn có muốn so sánh FPT và CMG trong 5 năm không?",
    "Giai đoạn 2021 2025 FPT và CMG lợi nhuận giai đoạn nào tốt hơn?",
    "So sánh lợi nhuận FPT và CMG trong 5 năm hoặc 10 năm?",
    // Các lựa chọn đánh số, và một năm chỉ trông giống dấu đầu dòng của danh sách.
    "Chọn một phương án:\n1. So sánh FPT và CMG về lợi nhuận\n2. So sánh FPT và CMG về biên gộp?",
    "Phương án nào:\n1) So sánh FPT và CMG về lợi nhuận?\n2) So sánh FPT và CMG về biên gộp?",
    "1. So sánh FPT và CMG về lợi nhuận\n2. So sánh FPT và CMG về biên gộp\nGiai đoạn nào tốt hơn trong 5 năm?",
    "Bạn muốn:\n1. So sánh FPT và CMG về lợi nhuận?\n2. So sánh FPT và CMG về biên gộp?",
    "2025. FPT và CMG giai đoạn nào tốt hơn về lợi nhuận và biên gộp?",
    "So sánh FPT và CMG về lợi nhuận và biên gộp đến\n2025. Giai đoạn nào tốt hơn về lợi nhuận?",
    "1. FPT và CMG giai đoạn nào tốt hơn về lợi nhuận trong 10 năm?",
  ]) expect(judgeStop(step({ text, userText, fetchedData: true }), [])).toEqual({ action: "accept" })
  expect(judgeStop(step({ text: "FPT và CMG giai đoạn nào tốt hơn về lợi nhuận và biên gộp?", userText, fetchedData: true }), [])).toMatchObject({ kind: "question-echo" })
})

test("a real answer is accepted, with or without a todo_write beside it", () => {
  expect(judgeStop(step({ text: "VCB: LNST quý 2 tăng 54%." }), [])).toEqual({ action: "accept" })
  expect(judgeStop(step({ text: "Xong.", toolNames: ["todo_write"] }), [])).toEqual({ action: "accept" })
})

test("an empty answer right after tool results: tools off first, then on, then give up", () => {
  const empty = step({ afterTools: true })
  expect(judgeStop(empty, [])).toMatchObject({ action: "continue", kind: "empty", toolChoice: "none" })
  expect(judgeStop(empty, ["empty"])).toMatchObject({ action: "continue", kind: "empty", toolChoice: "auto" })
  expect(judgeStop(empty, ["empty", "empty"])).toEqual({ action: "give-up", kind: "empty" })
})

test("an empty answer with no tool result before it may still call a tool first", () => {
  expect(judgeStop(step({ reasoned: true }), [])).toMatchObject({ action: "continue", kind: "empty", toolChoice: "auto" })
  expect(judgeStop(step({}), ["empty"])).toMatchObject({ toolChoice: "none" })
})

test("Gemini's malformed call is retried once with tools on; filters give up at once", () => {
  expect(judgeStop(step({ rawFinish: "MALFORMED_FUNCTION_CALL" }), [])).toMatchObject({ action: "continue", kind: "malformed", toolChoice: "auto" })
  expect(judgeStop(step({ rawFinish: "MALFORMED_FUNCTION_CALL" }), ["malformed"])).toEqual({ action: "give-up", kind: "malformed" })
  expect(judgeStop(step({ rawFinish: "UNEXPECTED_TOOL_CALL" }), [])).toMatchObject({ kind: "malformed" })
  expect(judgeStop(step({ rawFinish: "SAFETY" }), [])).toEqual({ action: "give-up", kind: "blocked" })
  expect(judgeStop(step({ rawFinish: "RECITATION", finish: "content-filter" }), [])).toEqual({ action: "give-up", kind: "blocked" })
})

test("a step that is only a tool call written as text is asked for the real call once, tools on", () => {
  const dsml = step({ text: '<｜DSML｜ calls>\n<｜DSML｜ invoke name="shell">\n<｜DSML｜ parameter name="command">awk</｜DSML｜ parameter>\n', afterTools: true })
  expect(judgeStop(dsml, [])).toEqual({ action: "continue", kind: "text-call", nudge: RESCUE_TEXT_CALL, toolChoice: "auto" })
  // Lại nữa: một câu trả lời rỗng như mọi câu khác (sau "text-call", lần thử thứ hai của bước cứu câu trả lời rỗng).
  expect(judgeStop(dsml, ["text-call"])).toMatchObject({ action: "continue", kind: "empty" })
  // Sau một lần cứu với tools tắt, là bước dễ viết tool call dưới dạng chữ nhất: vẫn được hỏi, tools bật.
  expect(judgeStop(dsml, ["empty"])).toMatchObject({ action: "continue", kind: "text-call", toolChoice: "auto" })
  expect(judgeStop(dsml, ["empty", "empty"])).toEqual({ action: "give-up", kind: "empty" })
  // Một todo_write giả được đánh giá như trước (tools tắt trước, ngay sau tool result).
  expect(judgeStop(step({ text: '<todo_write>{"todos":[]}</todo_write>', afterTools: true }), [])).toMatchObject({ kind: "empty", toolChoice: "none" })
  expect(judgeStop(dsml, [], new Set(["gate-text-call"]))).toMatchObject({ kind: "empty" })
  expect(judgeStop(step({ text: '<tool_call>vn_quote_history<param_key>limit</param_key></tool_call>' }), [])).toMatchObject({ kind: "text-call" })
  // Một tag harness bị chép lại hoặc một ghi chú làm việc không phải là tool call; một tool call nằm cạnh câu trả lời thật thì chỉ bị xóa đi.
  expect(judgeStop(step({ text: "<nhac_nho>\nx\n</nhac_nho>" }), [])).toMatchObject({ kind: "empty" })
  expect(judgeStop(step({ text: "<thought>x</thought>" }), [])).toMatchObject({ kind: "empty" })
  expect(judgeStop(step({ text: 'VCB: LNST quý 2 tăng 54%.\n<｜DSML｜ invoke name="x">1</｜DSML｜ invoke>' }), [])).toEqual({ action: "accept" })
})

test("a cut answer is continued while the budget lasts, then kept as it is", () => {
  const cut = step({ text: "Phần đầu", finish: "length" })
  expect(judgeStop(cut, [])).toMatchObject({ action: "continue", kind: "length" })
  expect(judgeStop(cut, ["length", "length"])).toEqual({ action: "accept" })
})

test("the budget is shared: never more than MAX_RECOVERIES extra requests", () => {
  const used = Array.from({ length: MAX_RECOVERIES }, () => "length" as const)
  expect(judgeStop(step({}), used)).toEqual({ action: "give-up", kind: "empty" })
})

test("a step still calling data tools is not judged (the step cap ended the run)", () => {
  expect(judgeStop(step({ toolNames: ["mcp__opentrading__vn_quote"] }), [])).toEqual({ action: "accept" })
})

test("stripEchoes drops the echoed status lines and the item list under them", () => {
  expect(stripEchoes("\n*(Đã hoàn thành các việc cần làm)*")).toBe("")
  expect(stripEchoes("Kết luận: tích cực.\n\n*(Đã cập nhật việc cần làm: 1/3 xong)*\n\n")).toBe("Kết luận: tích cực.")
  expect(stripEchoes("Đã cập nhật việc cần làm: 2/3 xong.\n[x] Lấy BCTC\n[>] Phân tích\nVCB tốt.")).toBe("VCB tốt.")
  expect(stripEchoes("_Cập nhật việc cần làm (3/3 xong)_")).toBe("")
})

test("stripEchoes leaves an answer alone when nothing is echoed (checklists included)", () => {
  const answer = "Các bước:\n[x] Lấy dữ liệu xong\n- [ ] Theo dõi Q3\nViệc cần làm tiếp: chờ BCTC."
  expect(stripEchoes(answer)).toBe(answer)
})

test("isEmptyAnswer: invisible characters and HTML comments are no answer", () => {
  expect(isEmptyAnswer("\u200B <!-- x --> \n")).toBe(true)
  expect(isEmptyAnswer("**(Đã hoàn thành tất cả các việc cần làm)**")).toBe(true)
  expect(isEmptyAnswer("Có.")).toBe(false)
})

test("a bare promise to act is sent back once, tools on; offers, questions and real answers are not", async () => {
  const { isPromise } = await import("../src/core/loop/stop-gate")
  for (const text of [
    "Mình sẽ lấy BCTC 4 quý gần nhất của VCB:",
    "Để mình kiểm tra lại giá đóng cửa.",
    "Đang lấy dữ liệu VIX và S&P 500",
    "Snapshot giá không trả về trường chi tiết. Thử các nguồn dữ liệu khác.",
    "Các tool đã nạp, giờ gọi chúng để lấy dữ liệu.",
    "Let me fetch the quarterly report.",
  ])
    expect([text, isPromise(text)]).toEqual([text, true])
  for (const text of [
    "Bạn có muốn mình phân tích sâu hơn về VCB không?",
    "Nếu bạn muốn, mình sẽ lấy thêm dữ liệu dòng tiền khối ngoại.",
    "VCB đóng cửa 57.200đ (-0,5%). Mình sẽ cập nhật khi có BCTC quý 3.",
    "Thử đặt lệnh mua khi giá điều chỉnh về vùng hỗ trợ.",
    "Tiếp tục nghiên cứu thêm ngành ngân hàng.",
    "Thử đặt lệnh mua quanh 55.000đ.",
    "| Mã | Giá |\n|---|---|\n| VCB | 57.200 |\nTiếp theo mình sẽ lấy dữ liệu FPT:",
    "Kết luận: VCB tích cực, rủi ro chính là trích lập dự phòng.",
  ])
    expect([text, isPromise(text)]).toEqual([text, false])
  const promise = step({ text: "Mình sẽ lấy BCTC 4 quý gần nhất của VCB:" })
  expect(judgeStop(promise, [])).toMatchObject({ action: "continue", kind: "promise", toolChoice: "auto" })
  expect(judgeStop(promise, ["promise"])).toEqual({ action: "accept" })
  expect(judgeStop({ ...promise, finish: "length" }, ["length", "length"])).toEqual({ action: "accept" })
})

test("13/11 m3: an offer that waits on the user or on the source is no promise; waiting on the model still is", async () => {
  const { isPromise } = await import("../src/core/loop/stop-gate")
  // Hai câu trả lời của eval m3 (nguồn dữ liệu bị sập), nguyên văn.
  const m3 =
    "Hiện tại hệ thống dữ liệu về giá cổ phiếu (HPG) đang tạm thời gián đoạn (do quá tải hệ thống nguồn). Mình chưa thể lấy được giá đóng cửa gần nhất để tính toán chính xác tổng tiền và % lãi/lỗ cho bạn tại thời điểm này.\n\nBạn vui lòng thử lại sau vài phút hoặc cung cấp giá đóng cửa gần nhất mà bạn đang theo dõi, mình sẽ tính toán ngay giúp bạn."
  const m3Again =
    "Hiện tại mình chưa thể lấy được dữ liệu giá cổ phiếu HPG mới nhất do sự cố kết nối tạm thời từ phía nguồn dữ liệu. \n\nVì lý do này, mình không có giá đóng cửa gần nhất để tính toán chính xác tổng số tiền đầu tư và phần trăm lãi/lỗ theo yêu cầu của bạn. \n\nKhi nguồn dữ liệu hoạt động trở lại, bạn có thể cho mình biết lại hoặc mình sẽ hỗ trợ bạn ngay khi kiểm tra lại được dữ liệu."
  for (const text of [
    m3,
    m3Again,
    "Bạn vui lòng thử lại sau vài phút hoặc cung cấp giá đóng cửa gần nhất mà bạn đang theo dõi, mình sẽ tính toán ngay giúp bạn.",
    "Bạn cứ nhập giá, mình sẽ tính.",
    "Nếu bạn gửi giá, mình sẽ tính tổng tiền.",
    "Khi nguồn hoạt động lại, mình sẽ lấy giá.",
    "Mình sẽ tính ngay khi bạn gửi giá.",
    "Nguồn giá đang lỗi, mình sẽ kiểm tra ngay khi hệ thống ổn định lại.",
    // Lời đề nghị bắt đầu câu cuối cùng, không phải dòng.
    "Mình chưa lấy được giá. Nếu bạn gửi giá, mình sẽ tính.",
    "Bạn có thể cho mình biết giá mua, mình sẽ tính lãi/lỗ.",
  ])
    expect([text, isPromise(text)]).toEqual([text, false])
  for (const text of [
    "Bạn chờ chút, mình sẽ lấy giá HPG.",
    "Đợi mình kiểm tra lại nhé, mình sẽ gọi tool.",
    "Mình chưa lấy được giá. Để mình thử nguồn khác.",
    "Sau khi nạp tool, mình sẽ lấy giá.",
    "Khi có dữ liệu, mình sẽ phân tích.",
    "Mình sẽ tính sau khi lấy được giá.",
    "Bạn vui lòng chờ, mình sẽ lấy giá HPG.",
    // Chỉ câu cuối cùng được tính: một lời đề nghị trước đó không bao hàm một lời hứa đứng sau nó.
    "Khi nguồn hoạt động lại bạn thử lại nhé. Để mình thử nguồn khác.",
    // Thứ người dùng đã cung cấp thì không phải là điều kiện.
    "Dựa trên thông tin bạn cung cấp, mình sẽ phân tích.",
    "Với 3 mã bạn gửi, mình sẽ lấy giá.",
    "Theo mã bạn chọn, mình sẽ lấy BCTC.",
    "Mình sẽ phân tích dữ liệu bạn cung cấp.",
  ])
    expect([text, isPromise(text)]).toEqual([text, true])
  // Gate chấp nhận m3 nguyên dạng: không tốn request nào để gửi lại.
  const failed = step({ text: m3, afterTools: true, toolsInTurn: true, dataInTurn: true, gaps: ["vn_equity_quote_batch"], usableData: true, fetchedData: false })
  expect(judgeStop(failed, [])).toEqual({ action: "accept" })
})

test("a fragment continuing an old sentence (30/10) is sent back once, only in a turn without tools", () => {
  for (const text of [
    " hay FPT sẽ mang lại góc nhìn rõ hơn về định giá hoặc kỹ thuật nếu bạn quan tâm.",
    " hoặc FPT không, hoặc bạn muốn mình phản biện lại các số liệu này để tìm rủi ro tiềm ẩn?",
    ", bạn có thể phân tích thêm cho mình về nợ xấu, khả năng trích lập dự phòng và câu chuyện thoái vốn.",
    "… và đó là lý do biên lãi giảm.",
  ])
    expect([text, isFragment(text)]).toEqual([text, true])
  for (const text of [
    "VCB đóng cửa 57.200đ (-0,5%).",
    "Đã ghi nhớ anh sống ở Việt Nam.",
    "57.200đ là giá đóng cửa phiên gần nhất.",
    "**VCB** tăng 0,5%.",
    "- VCB: tích cực",
    "Vâng, mình sẽ ghi nhớ.",
    "Bạn muốn phân tích mã nào?",
    "\n\nDưới đây là phân tích.",
    // Chữ thường không có dấu cách đầu dòng là một cách mở đầu thật (dù lạ): mã chứng khoán, id, dữ liệu test.
    "m0 m1 m2 HẾT",
    "iPhone 17 bán chạy.",
  ])
    expect([text, isFragment(text)]).toEqual([text, false])
  // Một văn bản dài là một câu trả lời độc lập, bất kể chữ cái đầu tiên của nó.
  expect(isFragment(`và ${"x".repeat(400)}`)).toBe(false)
  const fragment = step({ text: " hoặc FPT không?" })
  expect(judgeStop(fragment, [])).toMatchObject({ action: "continue", kind: "fragment", toolChoice: "auto" })
  expect(judgeStop(fragment, ["fragment"])).toEqual({ action: "accept" })
  expect(judgeStop({ ...fragment, toolsInTurn: true }, [])).toEqual({ action: "accept" })
  expect(judgeStop(fragment, ["empty", "empty"])).toEqual({ action: "accept" })
  // Phần tiếp nối của một câu trả lời bị cắt cố ý bắt đầu giữa câu.
  expect(judgeStop(fragment, ["length"])).toEqual({ action: "accept" })
})

/** Câu trả lời của gemini-3.1-flash-lite ngày 05/11: không có tool nào trong lượt, mọi con số đều bịa. */
const INVENTED = [
  "Tôi đã lấy dữ liệu tài chính của FPT. Dưới đây là các chỉ số chính và nhận xét theo yêu cầu của bạn.",
  "",
  "Nguồn: `default_api:mcp__opentrading__financial_ratios` · 05/11/2026.",
  "",
  "| Chỉ tiêu | Giá trị |",
  "| --- | --- |",
  "| P/E (số năm hoàn vốn nếu lợi nhuận không đổi) | 19,5 |",
  "| ROE (lợi nhuận trên vốn chủ sở hữu) | 27,2% |",
  "| Doanh thu quý gần nhất (tỷ đồng) | 16.800 |",
].join("\n")

test("the invented answer of 05/11 has three figures nothing backs", () => {
  expect(unfetchedFigures(INVENTED, "Phân tích FPT")).toEqual(["19,5", "27,2%", "16.800"])
})

test("figures no tool fetched are sent back once with tools on, then the answer stands", () => {
  const invented = step({ text: INVENTED, unfetched: 3 })
  expect(judgeStop(invented, [])).toMatchObject({ action: "continue", kind: "unfetched", toolChoice: "auto" })
  // Đóng một todo list bên cạnh câu trả lời không lấy được dữ liệu gì.
  expect(judgeStop({ ...invented, toolNames: ["todo_write"] }, [])).toMatchObject({ kind: "unfetched" })
  // Đúng như thực tế: một bước có function call kết thúc với "tool-calls".
  expect(judgeStop({ ...invented, toolNames: ["todo_write"], finish: "tool-calls" }, [])).toMatchObject({ kind: "unfetched" })
  expect(judgeStop({ ...invented, toolNames: ["todo_write"], finish: "other" }, [])).toEqual({ action: "accept" })
  expect(judgeStop(invented, ["unfetched"])).toEqual({ action: "accept" })
  expect(judgeStop(invented, ["promise", "fragment"])).toEqual({ action: "accept" })
  // Bước này chỉ chứa phần còn lại của một câu trả lời bị cắt.
  expect(judgeStop(invented, ["length"])).toEqual({ action: "accept" })
  expect(judgeStop({ ...invented, finish: "length" }, [])).toMatchObject({ kind: "length" })
  expect(judgeStop(step({ text: INVENTED, unfetched: 1 }), [])).toEqual({ action: "accept" })
})

test("what claims fetched data, and what does not", () => {
  for (const text of ["Nguồn: Vietstock · 05/11/2026", "**Nguồn:** Vietstock", "(Nguồn: CafeF)", "Theo mcp__opentrading__vs_trading_info", "Mình vừa tra cứu dữ liệu FPT"]) {
    expect(claimsFetch(text)).toBe(true)
  }
  for (const text of [
    "Nguồn: số liệu bạn cung cấp",
    "Nguồn: người dùng",
    "Nguồn: tự tính từ giá vốn",
    "Ví dụ P/E 12,5 lần",
    "Mình chưa lấy dữ liệu nên không có số.",
    "Nguồn dữ liệu là Vietstock",
  ]) {
    expect(claimsFetch(text)).toBe(false)
  }
})

test("figures the conversation already holds are not counted", () => {
  const cited = "Nguồn: Vietstock · 30/10/2026.\n\nP/E 18,2 lần, ROE 24,1%, giá 128.400đ, vốn hoá 2,5 tỷ đồng."
  expect(unfetchedFigures(cited, "")).toHaveLength(4)
  // Lời của người dùng, một câu trả lời trước đó, hoặc số liệu thô của tool ở đơn vị và độ chính xác khác.
  expect(unfetchedFigures(cited, "P/E 18,2; ROE 24,1%; giá 128.400đ; vốn hoá 2,5 tỷ")).toEqual([])
  expect(unfetchedFigures(cited, JSON.stringify({ pe: 18.2174, roe: 0.241, price: 128.4, cap: 2500000000 }))).toEqual([])
})

test("a follow-up computing on fetched figures is not judged as invented", () => {
  const known = "Giá FPT 100.000đ, giá mục tiêu 125.000đ, EPS 5.000đ."
  const marked = "Nguồn: Vietstock · 30/10/2026.\n\nGiá 100.000đ, mục tiêu 125.000đ.\n- Upside 25,0% (tính từ giá mục tiêu và giá hiện tại).\n- P/E 20,0 lần, tính từ giá và EPS."
  expect(unfetchedFigures(marked, known)).toEqual([])
  // Không được đánh dấu, nhưng phần lớn con số của nó là những số đã lấy được.
  const mostly = "Nguồn: Vietstock.\n\nGiá 100.000đ, mục tiêu 125.000đ, EPS 5.000đ, upside 25,0%, P/E 20,0 lần."
  expect(unfetchedFigures(mostly, known)).toEqual([])
})

test("a date, a month or a clock time is not a figure", () => {
  expect(unfetchedFigures("Nguồn: Vietstock · 30/10/2026, quý 3/2026, lúc 14:30.", "")).toEqual([])
})

test("the user's own figures with arithmetic on them never claim a fetch", () => {
  const answer = "Nguồn: số liệu bạn cung cấp.\n\nLãi 5.000.000đ, tức 20%, trên giá vốn 25.000đ."
  expect(unfetchedFigures(answer, "mua 1.000 cp giá 25.000đ, giờ 30.000đ")).toEqual([])
})

test("a list of tools names them but states no figure", () => {
  expect(unfetchedFigures("1. **`mcp__demo__add`**: Cộng hai số.\n2. **`mcp__demo__echo`**: Kiểm tra kết nối.", "")).toEqual([])
})

test("an image or a file in the conversation leaves the figures uncheckable", () => {
  expect(figureSources([{ role: "user", content: "giá FPT" }])).toContain("giá FPT")
  expect(figureSources([{ role: "user", content: [{ type: "file", data: "AAAA", mediaType: "image/png" }] }])).toBeUndefined()
})

test("only a tool other than the todo list counts as fetching", () => {
  const result = (toolName: string) => ({
    role: "tool" as const,
    content: [{ type: "tool-result" as const, toolCallId: "c", toolName, output: { type: "text" as const, value: "ok" } }],
  })
  expect(ranDataTool([result("todo_write")])).toBe(false)
  expect(ranDataTool([result("todo_write"), result("mcp__opentrading__financial_ratios")])).toBe(true)
})

test("a figure in a compact JSON array is known, and 'tính từ đầu năm' is no arithmetic", () => {
  const known = JSON.stringify({ c: [64.27, 64.5, 65.1] })
  expect(unfetchedFigures("Đã lấy dữ liệu: giá 64,27 và 65,1.", known)).toEqual([])
  expect(unfetchedFigures("Đã lấy dữ liệu: tăng 99,9% tính từ đầu năm, 88,8% trong quý.", "")).toEqual(["99,9%", "88,8%"])
})

test("'nghìn tỷ' and '…T' figures trace at the rounding they were written with", () => {
  // Bộ chấm điểm đã học điều này ở #251; gate đọc chúng với sai số ±0.05 tỷ và gửi trả lại
  // những câu trả lời đúng mà nguồn chứa con số chính xác đến từng đồng.
  const answer = "Nguồn: Vietstock.\n\nDoanh thu 95,8 nghìn tỷ, LNST 2,49T."
  const known = JSON.stringify({ revenue: 95812345678901, profit: 2493000000000 })
  expect(unfetchedFigures(answer, known)).toEqual([])
  expect(unfetchedFigures(answer, "")).toEqual(["95,8 nghìn tỷ", "2,49T"])
})

test("a fall written in words matches a negative source", () => {
  expect(unfetchedFigures("Đã lấy dữ liệu: giá giảm 3,2%, khối lượng giảm 12,5%.", JSON.stringify({ change: -0.032, volume: -0.125 }))).toEqual([])
})

test("a figure written twice counts once", () => {
  expect(unfetchedFigures("Đã lấy dữ liệu: P/E 19,5; nhắc lại P/E 19,5 và ROE 27,2%.", "")).toEqual(["19,5", "27,2%"])
})

const toolTurn = (answer: string, output: string): ModelMessage[] => [
  { role: "assistant", content: [{ type: "tool-call", toolCallId: "c", toolName: "q", input: {} }] },
  { role: "tool", content: [{ type: "tool-result", toolCallId: "c", toolName: "q", output: { type: "text", value: output } }] },
  { role: "assistant", content: answer },
]

test("a tool turn reports the figure next to the real ones, however few", () => {
  const user: ModelMessage = { role: "user", content: "Giá FPT?" }
  const turn = toolTurn("Giá 64,27 đ, 64,5 đ, 65,1 đ, P/E 12,3 lần.", '[ref r1] {"c":[64.27,64.5,65.1]}')
  expect(ungroundedInTurn([user], turn)).toEqual(["12,3 lần"])
})

test("a figure from an earlier turn or from the profile is grounded", () => {
  const earlier: ModelMessage[] = [{ role: "user", content: "x" }, { role: "assistant", content: "P/E 12,3 lần" }]
  expect(ungroundedInTurn(earlier, toolTurn("P/E 12,3 lần, mục tiêu 15,5%.", "{}"), "mục tiêu lợi nhuận 15,5%")).toEqual([])
})

test("no tool in the turn, or an image: nothing to judge", () => {
  const user: ModelMessage = { role: "user", content: "x" }
  expect(ungroundedInTurn([user], [{ role: "assistant", content: "P/E 12,3 lần" }])).toBeUndefined()
  const image: ModelMessage = { role: "user", content: [{ type: "image", image: "data:x" }] }
  expect(ungroundedInTurn([image], toolTurn("12,3 lần", "{}"))).toBeUndefined()
})

test("an ablated rule never sends the model back, and the rules after it still run", () => {
  const promise = { text: "Để tôi tra cứu giá FPT:", toolNames: [], finish: "stop" as const }
  expect(judgeStop(promise, [])).toMatchObject({ action: "continue", kind: "promise" })
  expect(judgeStop(promise, [], new Set(["gate-promise"]))).toEqual({ action: "accept" })
  const invented = { text: "Giá 10.", toolNames: [], finish: "stop" as const, unfetched: 2 }
  expect(judgeStop(invented, [], new Set(["gate-promise"]))).toMatchObject({ action: "continue", kind: "unfetched" })
  expect(judgeStop({ text: "", toolNames: [], finish: "stop" }, [], new Set(["gate-empty"]))).toEqual({ action: "give-up", kind: "empty" })
})


test("the draft of 08/11 is no answer: sent back once with tools off, the data is already there", () => {
  expect(isDraft(DRAFT)).toBe(true)
  const draft = step({ text: DRAFT, toolNames: ["todo_write"], finish: "tool-calls", afterTools: true, toolsInTurn: true, dataInTurn: true })
  expect(judgeStop(draft, [])).toMatchObject({ action: "continue", kind: "draft", toolChoice: "none", nudge: RESCUE_DRAFT })
  // Nudge tự đứng độc lập: bản nháp bị bỏ không bao giờ được nhắc tới với model.
  expect(RESCUE_DRAFT).not.toContain("nháp")
  // Một kế hoạch viết trước khi có dữ liệu được phép đi lấy dữ liệu trước (kết quả của chính todo_write không phải là dữ liệu).
  expect(judgeStop({ ...draft, dataInTurn: false }, [])).toMatchObject({ kind: "draft", toolChoice: "auto", nudge: RESCUE_DRAFT_FETCH })
  expect(judgeStop({ ...draft, toolNames: [] }, [])).toMatchObject({ kind: "draft" })
  // Một lần: bản nháp thứ hai được giữ nguyên thay vì tiêu hết ngân sách.
  expect(judgeStop(draft, ["draft"])).toEqual({ action: "accept" })
  expect(judgeStop(draft, ["empty", "empty"])).toEqual({ action: "accept" })
  expect(judgeStop(draft, [], new Set(["gate-draft"]))).toEqual({ action: "accept" })
  // Vẫn đang gọi một tool dữ liệu, hoặc là phần còn lại của một câu trả lời bị cắt: không đánh giá.
  expect(judgeStop({ ...draft, toolNames: ["todo_write", "vn_company"] }, [])).toEqual({ action: "accept" })
  expect(judgeStop(draft, ["length"])).toEqual({ action: "accept" })
})

test("one draft signal alone is a real answer (stored answers it would have hit)", () => {
  for (const text of [
    // Trả lời câu "bạn có những tool nào" thì nêu tên chúng.
    "Mình có các công cụ sau:\n1. **`current_time`**: Lấy giờ Việt Nam.\n2. **`load_skill`**: Nạp hướng dẫn phân tích.",
    // Một lời hứa có nêu tên tool (bộ kiểm tra lời hứa đánh giá nó, không phải bộ này).
    "Sau khi xác định mã, mình sẽ:\n1. Tạo **todo list** 3 việc.\n2. Gọi **spawn_subagent** cho 3 mã song song.",
    // Kế hoạch của một công ty không phải là kế hoạch của model.
    "*   **Kế hoạch:** Công ty đặt mục tiêu DT 58.580 tỷ đồng và LNTT 11.629 tỷ.",
    "Kỹ thuật: chưa có dữ liệu trong lượt này, sẽ cập nhật khi bạn yêu cầu.",
    "Kết quả đã lấy: P/E 8,44x, P/B 1,98x. FPT đang rẻ hơn trung bình ngành.",
  ])
    expect([text, isDraft(text)]).toEqual([text, false])
})

// Pilot or15 (2026-11-11): cả hai lần cứu câu trả lời rỗng đều trả về chỉ có reasoning sau một vòng lặp tool.
test("after both empty rescues, one answer-only rescue when the turn has data, then give up", () => {
  const empty: LastStep = { text: "", toolNames: [], finish: "stop", afterTools: true, dataInTurn: true, reasoned: true }
  const done = Array(MAX_RECOVERIES).fill("empty")
  expect(judgeStop(empty, done)).toEqual({ action: "continue", kind: "empty", nudge: RESCUE_ANSWER_NOW, toolChoice: "none" })
  expect(judgeStop(empty, [...done, "empty"])).toEqual({ action: "give-up", kind: "empty" })
  expect(judgeStop({ ...empty, dataInTurn: false }, done)).toEqual({ action: "give-up", kind: "empty" })
})

test("empty after every source failed: the gap rescue, tools off then on; then give-up, never the answer-only rescue", async () => {
  const { rescueGaps } = await import("../src/core/loop/stop-gate")
  const failed = step({ afterTools: true, dataInTurn: true, gaps: ["vn_quote_history"], usableData: false, fetchedData: false })
  expect(judgeStop(failed, [])).toEqual({ action: "continue", kind: "empty", nudge: rescueGaps(["vn_quote_history"]), toolChoice: "none" })
  expect(judgeStop(failed, ["empty"])).toEqual({ action: "continue", kind: "empty", nudge: rescueGaps(["vn_quote_history"]), toolChoice: "auto" })
  expect(judgeStop(failed, ["empty", "empty"])).toEqual({ action: "give-up", kind: "empty" })
  // Có một ít dữ liệu trả về: các bước cứu thông thường, và bước chỉ-trả-lời ở cuối.
  const some = step({ afterTools: true, dataInTurn: true, gaps: ["vn_quote_history"], usableData: true, fetchedData: true })
  expect(judgeStop(some, []).action === "continue" && (judgeStop(some, []) as { nudge: string }).nudge).not.toContain("chưa trả dữ liệu")
  expect(judgeStop(some, ["empty", "empty"])).toMatchObject({ action: "continue", nudge: RESCUE_ANSWER_NOW, toolChoice: "none" })
  expect(rescueGaps(["a", "b"])).toContain("a, b")
  // 13/11 m6: không khẳng định rằng có ai đó đang sửa hay kết nối lại nguồn dữ liệu.
  expect(rescueGaps(["a"])).toContain("Do not say you are fixing or reconnecting the source.")
  expect(rescueGaps(["a"]).match(/\n/g)).toHaveLength(2)
  // Tool đồng hồ hoặc file chạy được nhưng không nguồn dữ liệu nào chạy: vẫn là bước cứu khoảng trống, và không có bước cứu chỉ-trả-lời.
  const clock = step({ afterTools: true, dataInTurn: true, gaps: ["vn_quote_history"], usableData: true, fetchedData: false })
  expect(judgeStop(clock, [])).toMatchObject({ nudge: rescueGaps(["vn_quote_history"]) })
  expect(judgeStop(clock, ["empty", "empty"])).toEqual({ action: "give-up", kind: "empty" })
})

test("the tools-off rescues ask for every input and an estimate label the figure checks read (#327)", () => {
  for (const nudge of [RESCUE_EMPTY_FINAL, RESCUE_ANSWER_NOW]) {
    expect(nudge).toContain(ESTIMATE_RULE)
    expect(nudge).not.toMatch(/yourself/)
  }
  expect(ESTIMATE_RULE).toContain("every input number")
  const label = ESTIMATE_RULE.match(/"([^"]+)"/)?.[1] ?? ""
  expect(label).toBe("tự tính, ước tính")
  // Nhãn mà bước cứu yêu cầu chính là thứ figures.ts và bộ kiểm tra nguồn coi là phép tính của riêng model.
  expect(DERIVED.test(`Biên lãi gộp 21,4% (${label}: 1.284 / 6.000)`)).toBe(true)
  expect(claimsFetch(`Nguồn: ${label} từ số liệu ở trên`)).toBe(false)
})

// #414: mọi lời gọi MCP của lượt đều trả về isError (replay bị trượt), model trả lời rỗng,
// rồi viết những câu này sau bước cứu. Cả hai đều được chấp nhận làm câu trả lời.
const ECHO_ISSUE = "If no data is available for any part, state clearly what is missing."
const ECHO_ISSUE_ABLATED = 'If the tools provided no data, state clearly: "Hiện tại, không có dữ liệu cập nhật về P/E và ROE cho VCB và BID trong hệ thống."'

test("#414: empty after every data call returned an error: the rescue names those tools, as for a failed source", async () => {
  const { rescueGaps } = await import("../src/core/loop/stop-gate")
  const errored = step({ afterTools: true, toolsInTurn: true, dataInTurn: true, gaps: [], errored: ["vn_ratios", "vn_quote"], usableData: false, fetchedData: false })
  expect(judgeStop(errored, [])).toEqual({ action: "continue", kind: "empty", nudge: rescueGaps([], ["vn_ratios", "vn_quote"]), toolChoice: "none" })
  // Tools bật: lỗi có thể đến từ chính đối số của lời gọi, nên được phép gọi lại đã sửa.
  expect(judgeStop(errored, ["empty"])).toEqual({ action: "continue", kind: "empty", nudge: rescueGaps([], ["vn_ratios", "vn_quote"], { retry: true }), toolChoice: "auto" })
  expect(judgeStop(errored, ["empty", "empty"])).toEqual({ action: "give-up", kind: "empty" })
  // Một nguồn thất bại và một tool báo lỗi được nêu tên cùng nhau, mỗi cái một lần.
  expect(judgeStop({ ...errored, gaps: ["vn_quote"] }, [])).toMatchObject({ nudge: rescueGaps(["vn_quote"], ["vn_ratios"]) })
  // Một tool dữ liệu đã trả về dữ liệu, hoặc một tool khác (file, skill) cho thứ gì đó để trả lời: bước cứu thông thường.
  expect(judgeStop({ ...errored, usableData: true, fetchedData: true }, [])).toMatchObject({ nudge: RESCUE_EMPTY_FINAL })
  expect(judgeStop({ ...errored, usableData: true }, [])).toMatchObject({ nudge: RESCUE_EMPTY_FINAL })
})

test("#414: the rescue for tools that returned errors never calls them an outage; a failed source keeps its words", async () => {
  const { rescueGaps } = await import("../src/core/loop/stop-gate")
  expect(rescueGaps(["a"])).toBe(rescueGaps(["a"], []))
  expect(rescueGaps(["a"])).toContain("(source error, timeout)")
  for (const nudge of [rescueGaps([], ["vn_ratios"]), rescueGaps([], ["vn_ratios"], { retry: true })]) {
    expect(nudge).toStartWith("<nhac_nho>\nThese sources returned no data this turn: vn_ratios.")
    expect(nudge).not.toContain("timeout")
    expect(nudge).not.toContain("trying again later")
    expect(nudge).toContain("in the user's language")
  }
  expect(rescueGaps([], ["vn_ratios"])).not.toContain("corrected arguments")
  expect(rescueGaps([], ["vn_ratios"], { retry: true })).toContain("corrected arguments")
})

test("#414: an answer that only restates a harness instruction is sent back once, tools off, then given up", async () => {
  const { rescueGaps, RESCUE_NUDGE_ECHO } = await import("../src/core/loop/stop-gate")
  const noData = { afterTools: true, toolsInTurn: true, dataInTurn: true, gaps: [], errored: ["vn_ratios"], usableData: false, fetchedData: false }
  for (const text of [ECHO_ISSUE, ECHO_ISSUE_ABLATED, RESCUE_EMPTY_FINAL, "Answer now from the data you have. Do not write a task-status line.", "1. State which data is missing.\n2. Do not write figures."]) {
    // Nudge không bao giờ được lưu: nudge sau một lần lặp lại (echo) lại nêu tên các tool thất bại.
    expect(judgeStop(step({ ...noData, text }), ["empty"])).toEqual({ action: "continue", kind: "nudge-echo", nudge: rescueGaps([], ["vn_ratios"]), toolChoice: "none" })
    expect(judgeStop(step({ ...noData, text }), ["empty", "nudge-echo"])).toEqual({ action: "give-up", kind: "nudge-echo" })
    expect(judgeStop(step({ ...noData, text }), ["empty", "empty"])).toEqual({ action: "give-up", kind: "nudge-echo" })
  }
  // Chỉ có đồng hồ hoặc file trả lời: không có gì nêu tên các tool thất bại, chỉ là bước cứu echo thông thường.
  const clock = step({ ...noData, text: ECHO_ISSUE, usableData: true })
  expect(judgeStop(clock, ["empty"])).toEqual({ action: "continue", kind: "nudge-echo", nudge: RESCUE_NUDGE_ECHO, toolChoice: "none" })
  // Có dữ liệu trong lượt: bản sao của bước cứu là một echo, một câu diễn đạt lại có thể là câu trả lời.
  const some = { ...noData, usableData: true, fetchedData: true }
  expect(judgeStop(step({ ...some, text: RESCUE_EMPTY_FINAL }), ["empty"])).toEqual({ action: "continue", kind: "nudge-echo", nudge: RESCUE_NUDGE_ECHO, toolChoice: "none" })
  expect(judgeStop(step({ ...some, text: ECHO_ISSUE }), ["empty"])).toEqual({ action: "accept" })
  expect(RESCUE_NUDGE_ECHO).toStartWith("<nhac_nho>\n")
  expect(judgeStop(step({ ...noData, text: ECHO_ISSUE }), ["empty"], new Set(["gate-nudge-echo"]))).toEqual({ action: "accept" })
})

test("#414: real answers, advice to the user and turns without harness text are not instruction echoes", () => {
  const noData = { afterTools: true, toolsInTurn: true, dataInTurn: true, gaps: [], errored: ["vn_ratios"], usableData: false, fetchedData: false }
  for (const text of [
    "Hiện chưa lấy được P/E và ROE của VCB và BID: các tool dữ liệu đều báo lỗi trong lượt này. Bạn thử hỏi lại sau.",
    "VCB has a P/E of 15.2 and an ROE of 18%. BID trades at a P/E of 10.1.",
    "The data tools returned errors, so I could not get P/E or ROE for VCB and BID. Please try again later.",
    "Please try again later; the data tools returned errors.",
    "If you need the data, ask again in a few minutes.",
    "Note: data for BID is missing.",
    "Answer: VCB has a P/E of 15.2; BID data is missing.",
    `${ECHO_ISSUE}\nHiện chưa lấy được P/E và ROE của VCB và BID.`,
  ]) expect(judgeStop(step({ ...noData, text }), ["empty"])).toEqual({ action: "accept" })
  // Lượt này không đọc gì từ harness: không tool nào chạy, không bước cứu nào được gửi.
  expect(judgeStop(step({ text: ECHO_ISSUE }), [])).toEqual({ action: "accept" })
  // Một tool mang về dữ liệu và không bước cứu nào được gửi: lời khuyên bằng tiếng Anh cho câu hỏi tiếng Anh được giữ nguyên.
  const advice = "Use the P/E from the latest results. Never rely on a single figure."
  expect(judgeStop(step({ text: advice, afterTools: true, toolsInTurn: true, dataInTurn: true, usableData: true, fetchedData: true }), [])).toEqual({ action: "accept" })
})

test("#414 review: a failed source beside an erroring tool keeps the clause against 'reconnecting'", async () => {
  const { rescueGaps } = await import("../src/core/loop/stop-gate")
  for (const nudge of [rescueGaps(["vn_quote_history"], ["vn_ratios"]), rescueGaps([], ["vn_ratios"], { retry: true })])
    expect(nudge).toContain("Do not say you are fixing or reconnecting the source.")
})

test("#414 review: right after tool errors, with no rescue sent, an answer telling the user what to do stands", () => {
  const noData = { afterTools: true, toolsInTurn: true, dataInTurn: true, gaps: [], errored: ["vn_quote"], usableData: false, fetchedData: false }
  expect(judgeStop(step({ ...noData, text: "Provide a valid ticker symbol so I can fetch the data." }), [])).toEqual({ action: "accept" })
})

test("#414 review: a curly apostrophe is still an order", async () => {
  const { echoesInstruction } = await import("../src/core/loop/stop-gate")
  expect(echoesInstruction("Don’t fill in numbers for missing parts. State clearly what is missing.")).toBe(true)
})

test("#414 review: sentences that start with a verb-like word, and advice, are answers even after a rescue", async () => {
  const { echoesInstruction, copiesRescue } = await import("../src/core/loop/stop-gate")
  for (const text of [
    "State Bank of Vietnam data shows the rate at 4.5%.",
    "State Bank of Vietnam data is missing.",
    "Call options give the holder the right to buy; see the data.",
    "Report date is missing for BID.",
    "List prices are in the data table.",
    "Use cases include data pipelines.",
    "Provide a valid ticker symbol so I can fetch the data.",
    "Give me the ticker and I will fetch the missing data.",
    "Tell me the ticker of the company that is missing.",
    "Never rely on a single source of income.",
    "Use the P/E from the latest results. Never rely on a single figure.",
    "Work in progress inventory figures rose to 1,200 tỷ.",
    "Mark Mobius said the data was good.",
    "If you want the figures, provide the ticker.",
    "Use FiinTrade or Vietstock as data sources for the missing part.",
    "Give priority to companies with strong cash-flow numbers.",
    "Include only companies whose audited results are out.",
    "Keep position sizes small when the results are uncertain.",
    "When the results come out, report dates may move.",
    "Do not buy before the missing results are published.",
    "Use SUM(B2:B10) to add the numbers.",
    "Answer: BID data is missing.",
    "Note that BID data is missing.",
    "These sources returned no data this turn: vn_ratios.",
    "The data is missing.",
    "Data is missing.",
  ]) expect([text, echoesInstruction(text), copiesRescue(text)]).toEqual([text, false, false])
  // Một lượt không có lời gọi dữ liệu thất bại: một yêu cầu bằng tiếng Anh có thể đúng là thứ người dùng đã yêu cầu.
  for (const turn of [{}, { afterTools: true, toolsInTurn: true, dataInTurn: true, usableData: true, fetchedData: true }, { afterTools: true, toolsInTurn: true, dataInTurn: true, usableData: true, fetchedData: false, gaps: [], errored: [] }])
    expect(judgeStop(step({ ...turn, text: "Write the report in plain words. State clearly what is missing." }), ["empty"])).toEqual({ action: "accept" })
})

test("#414 review: other shapes of the echoed instruction are still caught", async () => {
  const { echoesInstruction, copiesRescue, rescueGaps } = await import("../src/core/loop/stop-gate")
  for (const text of [
    `"${ECHO_ISSUE}"`,
    `- ${ECHO_ISSUE}`,
    "Tell the user that no data is available. Do not invent numbers.",
    "If the data for Q3 2026 is missing, clearly state which parts could not be fetched.",
  ]) expect([text, echoesInstruction(text)]).toEqual([text, true])
  // Chính bước cứu, kèm tag hoặc tên tool, một phần hay toàn bộ.
  for (const text of [rescueGaps([], ["vn_ratios"]), rescueGaps(["vn_quote"]), rescueGaps([], ["vn_ratios"], { retry: true })])
    expect(copiesRescue(text.replace(/<\/?nhac_nho>/g, "").trim())).toBe(true)
  expect(copiesRescue("Answer now from the data you have, or call a tool if data is missing.")).toBe(true)
  expect(copiesRescue(`${RESCUE_EMPTY_FINAL} VCB: P/E 15,2.`)).toBe(false)
})

test("#414 review: a rescue copied in a turn where no tool ran leaves tools on", async () => {
  const { RESCUE_EMPTY } = await import("../src/core/loop/stop-gate")
  expect(judgeStop(step({ text: "Do not write a task-status line." }), ["empty"])).toEqual({ action: "continue", kind: "nudge-echo", nudge: RESCUE_EMPTY, toolChoice: "auto" })
})
