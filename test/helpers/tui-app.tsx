import { afterAll, afterEach, beforeAll, expect } from "bun:test"
import { mkdtemp, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { testRender } from "@opentui/solid"
import { realClock } from "./clock"
import { until } from "./tui"

/**
 * Toàn bộ app cho các file tui-*.test.tsx (#348, tách từ tui.test.tsx): một thư mục home và thư mục làm việc
 * mới, một model giả đứng sau fetch, bản demo MCP đi kèm, và App được render một lần trong beforeAll.
 * Mỗi file gọi `tuiApp()` một lần ở đầu: hàm này đăng ký beforeAll/afterEach/afterAll riêng, nên một file
 * chạy độc lập và không để lại gì cho file kế tiếp (session, transcript, fetch, OPENTRADING_HOME).
 * Các test trong một file vẫn dùng chung app đó, theo thứ tự, như trước khi tách.
 */
export type TuiSetup = Awaited<ReturnType<typeof testRender>>

export async function tuiApp(opts: { connected?: boolean } = {}) {
  // Cô lập state khỏi ~/.opentrading thật trước khi bất kỳ module core nào được nạp.
  const home = await mkdtemp(path.join(os.tmpdir(), "opentrading-test-"))
  const savedHome = process.env.OPENTRADING_HOME
  process.env.OPENTRADING_HOME = home
  // Retry không sleep trong test (retry.ts co giãn mọi lần chờ).
  process.env.OPENTRADING_RETRY_SCALE = "0"
  for (const env of ["GROQ_API_KEY", "GOOGLE_GENERATIVE_AI_API_KEY", "GEMINI_API_KEY", "GOOGLE_API_KEY", "NVIDIA_API_KEY"])
    delete process.env[env]

  // Một catalog nhỏ theo dạng models.dev: hai provider được hỗ trợ và một provider phải luôn bị ẩn.
  /**
   * Thời gian một lần chờ frame hoặc state tiếp tục thử. 5 s là quá ngắn trên runner Windows bận rộn
   * (#341: một luồng phê duyệt đúng vẫn thất bại ở 5.5 s); dưới mức timeout 20 s của test, nên một lần chờ
   * không bao giờ thành công vẫn thất bại theo điều kiện của chính nó chứ không phải do timeout của test.
   */
  const PATIENCE_MS = 15_000
  const text = { input: ["text"], output: ["text"] }
  const CATALOG = {
    groq: {
      id: "groq",
      name: "Groq",
      env: ["GROQ_API_KEY"],
      npm: "@ai-sdk/groq",
      models: {
        "test-model": { id: "test-model", name: "Test Model", modalities: text, limit: { context: 131072 } },
        "whisper-x": { id: "whisper-x", name: "Whisper X", modalities: { input: ["audio"], output: ["text"] } },
        "vision-model": { id: "vision-model", name: "Vision Model", modalities: { input: ["text", "image"], output: ["text"] }, limit: { context: 131072 } },
      },
    },
    nvidia: {
      id: "nvidia",
      name: "Nvidia",
      env: ["NVIDIA_API_KEY"],
      npm: "@ai-sdk/openai-compatible",
      api: "https://integrate.api.nvidia.com/v1",
      models: { "nv/model": { id: "nv/model", name: "NV Chat Model", modalities: text } },
    },
    azure: {
      id: "azure",
      name: "Azure Hidden",
      env: ["AZURE_RESOURCE_NAME", "AZURE_API_KEY"],
      npm: "@ai-sdk/azure",
      models: {},
    },
  }

  // Endpoint giả để không test nào chạm tới mạng.
  const LONG =
    "Dòng này rất dài để kiểm tra việc xuống dòng: " + "thanh khoản ".repeat(14) + "điểm-cuối-dòng-dài"
  const REPLY = ["Xin chào! ", "T+2.5 là chu kỳ thanh toán.\n\n", LONG, "\n\nHẾT-CÂU-TRẢ-LỜI"]
  const realFetch = globalThis.fetch
  const chatCalls: string[] = []
  /** Body của các request chat dạng stream, mới nhất ở cuối. */
  const chatBodies: { messages: { role: string; content?: unknown }[] }[] = []
  const ASK_ONE = {
    questions: [
      {
        header: "Khung TG",
        question: "Bạn đầu tư trong bao lâu?",
        options: [
          { label: "Dưới 1 năm", description: "Lướt sóng, ưu tiên thanh khoản" },
          { label: "1–3 năm" },
          { label: "Trên 3 năm", description: "Tích sản dài hạn" },
        ],
      },
    ],
  }
  const ASK_MANY = {
    questions: [
      ASK_ONE.questions[0],
      {
        header: "Ngành",
        question: "Bạn quan tâm ngành nào?",
        multiSelect: true,
        options: [{ label: "Ngân hàng" }, { label: "Thép" }, { label: "Bất động sản" }],
      },
    ],
  }
  /** Một model sao chép các tag của harness (13/11, loop/markup.ts): không phần nào được phép hiện lên màn hình. */
  const MARKUP_REPLY =
    'Mở đầu.\n<nhac_nho>\nBÍ-MẬT-NHẮC-VIỆC\n</nhac_nho>\n<todo_write>{"todos":[]}</todo_write>\nHPG-ĐÃ-XONG, xem `<bat_bien>` trong code.'

  /**
   * Các công tắc của model giả, do test đặt. Gom vào một object để file test có thể đặt chúng (một
   * binding được import thì không thể gán lại).
   */
  const mock = {
    /** Giữ câu trả lời của lượt "ĐẾM-TOKEN" (sau bước tool của nó) khi được đặt. */
    usageGate: undefined as Promise<void> | undefined,
    /** Giữ request tóm tắt (không stream) mở khi được đặt. */
    summaryGate: undefined as Promise<void> | undefined,
    /** Do test esc-trong-lúc-streaming đặt: "CHẬM" khiến model giả gọi tool chậm. */
    callSlowTool: false,
    /** Các request "QUÁ-TẢI" thất bại với 503 bấy nhiêu lần trước khi trả lời. */
    overloaded: 0,
    /** Các request "TRÀN-NGỮ-CẢNH" thất bại vì quá dài đối với model bấy nhiêu lần. */
    overflowing: 0,
    /** Các request của lượt "DẠO-ĐẦU" sau tool result của nó (request đầu tiên không viết gì). */
    preambleAfterTool: 0,
    /** Các request của lượt "ĐỨT-GIỮA" sau tool result của nó (request đầu tiên mất kết nối giữa chừng câu trả lời). */
    droppedAfterTool: 0,
    /** Các request của lượt "ĐỨT-ĐẦU" (request đầu tiên mất kết nối giữa chừng câu trả lời). */
    droppedFirst: 0,
    /** Request của subagent chờ cái này trước khi trả lời (các dòng của chúng vẫn ở trạng thái "running"). */
    childGate: undefined as Promise<void> | undefined,
    /** Subagent "CON-DOC" chờ cái này sau tool đầu tiên của nó (giữa hai bước model). */
    childAfterTool: undefined as Promise<void> | undefined,
    /** Số lần app yêu cầu thoát (lệnh thoát thật được thay thế trong test). */
    exits: 0,
  }
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input instanceof Request ? input.url : input)
    const auth = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined)).get("authorization")
    // Các server test trong tiến trình (MCP qua HTTP) là thật.
    if (url.startsWith("http://127.0.0.1:")) return realFetch(input, init)
    if (url.endsWith("/api.json")) return Response.json(CATALOG)
    if (auth?.includes("bad")) return Response.json({ error: { message: "Invalid API Key" } }, { status: 401 })
    if (url.endsWith("/chat/completions")) {
      chatCalls.push(url)
      const chunk = (delta: object, finish: string | null = null) =>
        `data: ${JSON.stringify({ id: "c1", object: "chat.completion.chunk", created: 1, model: "m", choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`
      const request = JSON.parse(String(init?.body)) as { messages: { role: string; content?: unknown }[]; stream?: boolean }
      // generateText (bản tóm tắt của /compact) không stream.
      if (!request.stream) {
        await mock.summaryGate
        return Response.json({
          id: "c1",
          object: "chat.completion",
          created: 1,
          model: "m",
          choices: [{ index: 0, message: { role: "assistant", content: "## Yêu cầu của người dùng\nTÓM-TẮT-GIẢ" }, finish_reason: "stop" }],
          usage: { prompt_tokens: 1, completion_tokens: 1 },
        })
      }
      chatBodies.push(request)
      const last = JSON.stringify(request.messages.at(-1)?.content ?? "")
      const sseOf = (text: string) => new Response(text, { headers: { "content-type": "text/event-stream" } })
      // Request của một subagent: system prompt của nó chứa <subagent>.
      if (String(request.messages[0]?.content ?? "").includes("<subagent>")) {
        // Các request đang bị giữ vẫn kết thúc khi subagent bị dừng.
        await Promise.race([
          mock.childGate,
          new Promise<void>((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")))),
        ])
        const childHasResult = request.messages.some((m) => m.role === "tool")
        if (JSON.stringify(request.messages).includes("CON-DOC")) {
          if (!childHasResult) {
            const call = { index: 0, id: "call_child_read", type: "function", function: { name: "current_time", arguments: "{}" } }
            return sseOf(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
          }
          await mock.childAfterTool
        }
        if (JSON.stringify(request.messages).includes("CON-GHI") && !childHasResult) {
          const call = { index: 0, id: "call_child_write", type: "function", function: { name: "ghi_tam", arguments: '{"ma":"FPT"}' } }
          return sseOf(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
        }
        return sseOf(chunk({ role: "assistant", content: "BÁO-CÁO-CON: FPT ổn." }) + chunk({}, "stop") + "data: [DONE]\n\n")
      }
      // "MẤY-GIỜ" yêu cầu một tool call cho đến khi có tool result trong cuộc hội thoại.
      // Chỉ tính tool result của lượt hiện tại (các lượt trước để lại tool result của chúng trong lịch sử).
      const lastUser = request.messages.map((m) => m.role).lastIndexOf("user")
      const answeredThisTurn = request.messages.slice(lastUser).some((m) => m.role === "tool")
      if (mock.callSlowTool && last.includes("CHẬM") && !answeredThisTurn) {
        const call = { index: 0, id: "call_slow", type: "function", function: { name: "cho_lau", arguments: "{}" } }
        return new Response(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n", {
          headers: { "content-type": "text/event-stream" },
        })
      }
      const ask = last.includes("HỎI-NHIỀU") ? ASK_MANY : last.includes("HỎI-TÔI") ? ASK_ONE : undefined
      if (ask && !answeredThisTurn) {
        const call = { index: 0, id: "call_ask", type: "function", function: { name: "ask_user", arguments: JSON.stringify(ask) } }
        return new Response(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n", {
          headers: { "content-type": "text/event-stream" },
        })
      }
      // Test todo giữ lượt của nó chạy (tool chậm) ngay sau khi danh sách được lưu.
      if (mock.callSlowTool && last.includes("[todo_write] Saved")) {
        const call = { index: 0, id: "call_slow", type: "function", function: { name: "cho_lau", arguments: "{}" } }
        return new Response(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n", {
          headers: { "content-type": "text/event-stream" },
        })
      }
      if (last.includes("VIỆC-CẦN-LÀM") && !answeredThisTurn) {
        const todos = [
          { content: "Lấy giá 30 phiên FPT", status: "completed" },
          { content: "Lấy BCTC 4 quý", status: "in_progress" },
          { content: "So sánh với ngành", status: "pending" },
        ]
        const call = { index: 0, id: "call_todo", type: "function", function: { name: "todo_write", arguments: JSON.stringify({ todos }) } }
        return new Response(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n", {
          headers: { "content-type": "text/event-stream" },
        })
      }
      if (last.includes("GHI-CHÚ") && !answeredThisTurn) {
        const call = { index: 0, id: "call_note", type: "function", function: { name: "mcp__demo__ghi_chu", arguments: '{"noi_dung":"mua VCB khi về 85"}' } }
        return new Response(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n", {
          headers: { "content-type": "text/event-stream" },
        })
      }
      if (last.includes("SUBAGENT-") && !answeredThisTurn) {
        const background = last.includes("SUBAGENT-NEN")
        const tasks = last.includes("SUBAGENT-GHI") ? [["Ghi FPT", "CON-GHI"]] : last.includes("SUBAGENT-DOC") ? [["Đọc FPT", "CON-DOC"]] : background ? [["Nền FPT", "FPT"]] : [["Định giá FPT", "FPT"], ["Định giá CMG", "CMG"]]
        const calls = tasks.map(([description, prompt], index) => ({
          index,
          id: `call_sub_${index}_${chatBodies.length}`,
          type: "function",
          function: { name: "spawn_subagent", arguments: JSON.stringify({ description, task: prompt, purpose: "trả lời", questions: [prompt], output: "ngắn", ...(background ? { run_in_background: true } : {}) }) },
        }))
        return sseOf(chunk({ role: "assistant", tool_calls: calls }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
      }
      // "LẶP-LẠI" lặp lại cùng một lệnh gọi current_time cho đến khi có 3 kết quả (loop guard hỏi ở lần thứ 3).
      const loopAt = request.messages.findLastIndex((m) => m.role === "user" && JSON.stringify(m.content ?? "").includes("LẶP-LẠI"))
      if (loopAt >= 0 && request.messages.slice(loopAt).filter((m) => m.role === "tool").length < 3) {
        const call = { index: 0, id: `call_loop_${chatBodies.length}`, type: "function", function: { name: "current_time", arguments: "{}" } }
        return sseOf(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
      }
      // "TRÀN-SAU-TOOL": gọi current_time, sau đó request mang kết quả của nó quá dài.
      if (last.includes("TRÀN-SAU-TOOL") && !answeredThisTurn) {
        const call = { index: 0, id: "call_before_overflow", type: "function", function: { name: "current_time", arguments: "{}" } }
        return sseOf(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
      }
      if (JSON.stringify(request.messages.slice(lastUser)).includes("TRÀN-SAU-TOOL") && mock.overflowing > 0) {
        mock.overflowing--
        return Response.json({ error: { message: "prompt is too long: 210000 tokens > 200000 maximum" } }, { status: 400 })
      }
      if (last.includes("TRÀN-NGỮ-CẢNH") && mock.overflowing > 0) {
        mock.overflowing--
        return Response.json({ error: { message: "prompt is too long: 210000 tokens > 200000 maximum" } }, { status: 400 })
      }
      if (last.includes("QUÁ-TẢI") && mock.overloaded > 0) {
        mock.overloaded--
        return Response.json({ error: { message: "overloaded" } }, { status: 503 })
      }
      // "ĐẾM-TOKEN": một bước tool có báo cáo usage, sau đó câu trả lời chờ mock.usageGate.
      if (JSON.stringify(request.messages.slice(lastUser)).includes("ĐẾM-TOKEN")) {
        if (!answeredThisTurn) {
          const call = { index: 0, id: "call_count", type: "function", function: { name: "current_time", arguments: "{}" } }
          const usage = `data: ${JSON.stringify({ id: "c1", object: "chat.completion.chunk", created: 1, model: "m", choices: [], usage: { prompt_tokens: 50_000, completion_tokens: 10 } })}\n\n`
          return sseOf(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + usage + "data: [DONE]\n\n")
        }
        await mock.usageGate
      }
      // "HỨA-GIỜ": một lời hứa suông; sau lời nhắc của stop gate (nối vào cùng tin nhắn người dùng), là đồng hồ.
      if (last.includes("HỨA-GIỜ") && !answeredThisTurn) {
        if (!last.includes("without any tool call")) return sseOf(chunk({ role: "assistant", content: "Mình sẽ lấy giờ hiện tại:" }) + chunk({}, "stop") + "data: [DONE]\n\n")
        const call = { index: 0, id: "call_promised", type: "function", function: { name: "current_time", arguments: "{}" } }
        return sseOf(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
      }
      // "ĐỨT-ĐẦU": request đầu tiên của lượt mất kết nối giữa chừng câu trả lời, sau đó là câu trả lời.
      const firstDropAt = request.messages.findLastIndex((m) => m.role === "user" && JSON.stringify(m.content ?? "").includes("ĐỨT-ĐẦU"))
      if (firstDropAt >= 0 && request.messages.slice(firstDropAt + 1).every((m) => m.role !== "user" || JSON.stringify(m.content ?? "").includes("<nhac_nho>"))) {
        if (mock.droppedFirst++ === 0) {
          const enc = new TextEncoder()
          const body = new ReadableStream({
            start(c) {
              c.enqueue(enc.encode(chunk({ role: "assistant", content: "ĐẦU-BỊ-CẮT đang " })))
              setTimeout(() => c.error(new TypeError("terminated")), 5)
            },
          })
          return new Response(body, { headers: { "content-type": "text/event-stream" } })
        }
        return sseOf(chunk({ role: "assistant", content: "Trả lời lại. HẾT-CÂU-TRẢ-LỜI" }) + chunk({}, "stop") + "data: [DONE]\n\n")
      }
      // "ĐỨT-GIỮA": đồng hồ, sau đó một câu trả lời bị rớt kết nối giữa chừng (status 200), rồi đến câu trả lời.
      const dropAt = request.messages.findLastIndex((m) => m.role === "user" && JSON.stringify(m.content ?? "").includes("ĐỨT-GIỮA"))
      if (dropAt >= 0 && request.messages.slice(dropAt + 1).every((m) => m.role !== "user" || JSON.stringify(m.content ?? "").includes("<nhac_nho>"))) {
        if (!request.messages.slice(dropAt).some((m) => m.role === "tool")) {
          mock.droppedAfterTool = 0
          const call = { index: 0, id: "call_dropped", type: "function", function: { name: "current_time", arguments: "{}" } }
          return sseOf(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
        }
        if (mock.droppedAfterTool++ === 0) {
          const enc = new TextEncoder()
          const body = new ReadableStream({
            start(c) {
              c.enqueue(enc.encode(chunk({ role: "assistant", content: "CÂU-BỊ-CẮT đang " })))
              setTimeout(() => c.error(new TypeError("terminated")), 5)
            },
          })
          return new Response(body, { headers: { "content-type": "text/event-stream" } })
        }
        return sseOf(chunk({ role: "assistant", content: "Bây giờ là 10:00. CÂU-ĐẦY-ĐỦ HẾT-CÂU-TRẢ-LỜI" }) + chunk({}, "stop") + "data: [DONE]\n\n")
      }
      // "DẠO-ĐẦU": một đoạn mở đầu cạnh lệnh gọi đồng hồ, sau đó một bước không viết gì; được nhắc rồi thì trả lời.
      const preambleAt = request.messages.findLastIndex((m) => m.role === "user" && JSON.stringify(m.content ?? "").includes("DẠO-ĐẦU"))
      const preambleTurn = preambleAt >= 0 && request.messages.slice(preambleAt + 1).every((m) => m.role !== "user" || JSON.stringify(m.content ?? "").includes("<nhac_nho>"))
      // Đếm theo request, không theo câu chữ của lời nhắc: request đầu tiên sau tool không viết gì.
      if (preambleTurn) {
        if (!request.messages.slice(preambleAt).some((m) => m.role === "tool")) {
          mock.preambleAfterTool = 0
          const call = { index: 0, id: "call_preamble", type: "function", function: { name: "current_time", arguments: "{}" } }
          return sseOf(chunk({ role: "assistant", content: "Mình sẽ xem giờ trước, LỜI-DẠO-ĐẦU." }) + chunk({ tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
        }
        if (mock.preambleAfterTool++ === 0) return sseOf(chunk({ role: "assistant", content: "" }) + chunk({}, "stop") + "data: [DONE]\n\n")
        return sseOf(chunk({ role: "assistant", content: "Bây giờ là 10:00. HẾT-CÂU-TRẢ-LỜI" }) + chunk({}, "stop") + "data: [DONE]\n\n")
      }
      // "NHÁP-TODO": đồng hồ, sau đó một bản nháp cạnh một todo_write kết thúc (08/11), rồi, khi được nhắc, là câu trả lời.
      const draftAt = request.messages.findLastIndex((m) => m.role === "user" && JSON.stringify(m.content ?? "").includes("NHÁP-TODO"))
      const draftTurn = draftAt >= 0 && request.messages.slice(draftAt + 1).every((m) => m.role !== "user" || JSON.stringify(m.content ?? "").includes("<nhac_nho>"))
      if (draftTurn && !last.includes("have not written the answer")) {
        const sent = JSON.stringify(request.messages.slice(draftAt))
        if (!sent.includes("call_draft_clock")) {
          const call = { index: 0, id: "call_draft_clock", type: "function", function: { name: "current_time", arguments: "{}" } }
          return sseOf(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
        }
        if (!sent.includes("call_draft_todo")) {
          const { DRAFT } = await import("../fixtures/draft-answer")
          const todos = [{ content: "Lấy dữ liệu", status: "completed" }]
          const call = { index: 0, id: "call_draft_todo", type: "function", function: { name: "todo_write", arguments: JSON.stringify({ todos }) } }
          return sseOf(chunk({ role: "assistant", content: DRAFT }) + chunk({ tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n")
        }
      }
      if (last.includes("MẤY-GIỜ") && !request.messages.some((m) => m.role === "tool")) {
        const call = { index: 0, id: "call_1", type: "function", function: { name: "current_time", arguments: "{}" } }
        return new Response(chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls") + "data: [DONE]\n\n", {
          headers: { "content-type": "text/event-stream" },
        })
      }
      // "NHIỀU-MẨU": một câu trả lời gồm 60 delta rất nhỏ. "MARKUP-GIẢ": markup của harness bao quanh câu trả lời, 3 ký tự mỗi delta.
      const parts = last.includes("NHIỀU-MẨU")
        ? Array.from({ length: 60 }, (_, i) => `m${i} `).concat("HẾT-CÂU-TRẢ-LỜI")
        : last.includes("MARKUP-GIẢ")
          ? (MARKUP_REPLY.match(/[\s\S]{1,3}/g) ?? [])
          : REPLY
      const body =
        chunk({ role: "assistant", content: "" }) +
        parts.map((content) => chunk({ content })).join("") +
        chunk({}, "stop") +
        "data: [DONE]\n\n"
      return new Response(body, { headers: { "content-type": "text/event-stream" } })
    }
    throw new Error(`unexpected fetch in test: ${url}`)
  }) as typeof fetch

  // Một MCP server toàn cục (bản demo đi kèm) và một thư mục làm việc rỗng cho config của project.
  const cwd = await mkdtemp(path.join(os.tmpdir(), "opentrading-cwd-"))
  const DEMO = path.resolve(import.meta.dir, "../../examples/mcp-demo/server.ts")
  await writeFile(path.join(home, "mcp.json"), JSON.stringify({ mcpServers: { demo: { command: process.execPath, args: [DEMO] } } }))

  const { App, idleTimerForTests } = await import("../../src/tui/app")
  const { state, setState } = await import("../../src/tui/state")
  const { LOADED_PREFIX } = await import("../../src/core/tools/search")
  const { SOURCE_FAILED_PREFIX } = await import("../../src/core/tools/outcome")
  const { resetNotifications, say } = await import("../../src/tui/notify")
  const { reconcile, unwrap } = await import("solid-js/store")
  const { readJson } = await import("../../src/core/store")
  const { setKey } = await import("../../src/core/auth")
  const { loadConfig, saveConfig } = await import("../../src/core/config")
  const { initRuntime } = await import("../../src/core/runtime")
  const { NoopMemory } = await import("../../src/core/memory/types")

  const memory = new NoopMemory()
  /** Những gì copy-on-select đã gửi qua OSC52 (phương thức của renderer được thay thế trong beforeAll). */
  const osc52: string[] = []
  /** Những gì nó đã chuyển cho lệnh clipboard của hệ điều hành (được stub; CI không bao giờ chạy powershell). */
  const copied: string[] = []
  const { setClipboardSpawn } = await import("../../src/tui/clipboard")
  const { currentSession, startSession } = await import("../../src/tui/session")
  setClipboardSpawn(async (_command, text) => {
    copied.push(text)
    return true
  })
  const runtime = initRuntime({ cwd, home, skills: () => state.skills, memory })
  let setup: Awaited<ReturnType<typeof testRender>>

  beforeAll(async () => {
    // Các file test dùng chung một tiến trình và một store: bắt đầu từ transcript rỗng bất kể trước đó đã chạy gì.
    setState({ lines: [], approval: undefined, approvals: [], dialog: undefined })
    // Và trên một session mới: session hiện tại là state của module, và có thể thuộc về một file (hoặc một lần
    // chạy trước của chính file này) có thư mục home đã không còn ("Không tìm thấy phiên" khi /save).
    await startSession(runtime, "startup")
    // Hầu hết các file bắt đầu tại điểm mà tui-start.test.tsx đạt được bằng /connect và /model: cả hai provider đã kết nối,
    // chat model của nvidia là model hiện tại. Được ghi trước khi app khởi động, vì app đọc chúng.
    if (opts.connected) {
      await setKey("groq", "gsk_test_1234567890abcd") // gitleaks:allow (fake key)
      await setKey("nvidia", "nvapi-test-0987654321") // gitleaks:allow (fake key)
      await saveConfig({ provider: "nvidia", model: "nv/model" })
    }
    // Tắt exitOnCtrlC, như trong main.tsx: app tự xử lý Ctrl+C (nhấn hai lần).
    setup = await testRender(() => <App runtime={runtime} onExit={() => mock.exits++} />, { width: 100, height: 32, exitOnCtrlC: false })
    // waitFor/waitForFrame đếm frame và bỏ cuộc khi renderer rảnh. App vẽ theo
    // nhu cầu trong một cuộc chat (nền đứng yên ở đó), nên giữ cho đồng hồ frame tiếp tục chạy.
    setup.renderer.requestLive()
    // waitFor/waitForFrame của OpenTUI bỏ cuộc sau 20 frame (~0.33 s), bất kể timeout của test là bao nhiêu.
    // Khi mọi CPU đều bận, app vẫn đúng nhưng chậm: một câu trả lời dạng stream hiện lên màn hình sau hơn
    // 20 frame. Trong file này cả hai giữ nguyên hành vi của chúng nhưng thử lại cho đến khi hết PATIENCE_MS.
    const patient = <A extends unknown[], R>(wait: (...args: A) => Promise<R>) =>
      async (...args: A): Promise<R> => {
        const end = Date.now() + PATIENCE_MS
        for (;;) {
          try {
            return await wait(...args)
          } catch (error) {
            if (Date.now() > end || !String(error).includes("Timed out waiting")) throw error
          }
        }
      }
    setup.waitForFrame = patient(setup.waitForFrame)
    setup.waitFor = patient(setup.waitFor)
    // App đặt catalog provider ở cuối các lần đọc lúc khởi động (skill trước): khoảng 0.1 s
    // khi chạy riêng, vài giây khi mọi CPU đều bận. /connect và /model không liệt kê gì trước đó.
    await until(() => Object.keys(state.catalog).length > 0, 15_000, "the app's startup reads")
    // OSC52 luôn mang nội dung sao chép (lệnh của hệ điều hành có thể không tồn tại, ví dụ trên CI không có xclip).
    setup.renderer.copyToClipboardOSC52 = (text: string) => {
      osc52.push(text)
      return true
    }
  })

  // Các test dùng chung một app. Nếu một test thất bại khi đang mở một hộp thoại, đóng nó lại để lỗi không
  // lan sang mọi test sau đó đang gõ vào hộp thoại ấy.
  afterEach(() => {
    realClock()
    if (state.dialog) setState("dialog", undefined)
    // Một hộp thoại opt-in hoặc trust bị bỏ ngỏ sẽ chặn mọi prompt về sau.
    if (state.autoOptIn) setState("autoOptIn", undefined)
    if (state.folderTrust) setState("folderTrust", undefined)
    // Một thông báo do test này để lại không được che mất gợi ý ở footer mà test kế tiếp đang chờ.
    resetNotifications()
  })

  /**
   * Chạy một lệnh slash. Resolve thành dòng transcript mà nó thêm vào, hoặc — với các xác nhận và
   * lỗi lệnh, vốn hiện ở footer — `{ kind: "notice", level, text }`.
   */
  async function command(cmd: string): Promise<{ kind: string; text: string; level?: string }> {
    resetNotifications()
    const before = state.lines.length
    await setup.mockInput.typeText(cmd)
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.lines.length > before || state.notification !== undefined)
    if (state.lines.length > before) return state.lines.at(-1) as { kind: string; text: string }
    return { kind: "notice", level: state.notification!.level, text: state.notification!.text }
  }

  afterAll(async () => {
    // File test kế tiếp (bun test không có --parallel) không được bắt đầu trên session của file này.
    await startSession(runtime, "clear")
    await runtime.mcp.stop()
    setup.renderer.destroy()
    await rm(cwd, { recursive: true, force: true })
    globalThis.fetch = realFetch
    await rm(home, { recursive: true, force: true })
    if (savedHome === undefined) delete process.env.OPENTRADING_HOME
    else process.env.OPENTRADING_HOME = savedHome
  })

  const show = (frame: string) => process.env.SHOW_FRAME && console.log(frame)

  async function connect(filter: string, key: string) {
    await setup.mockInput.typeText("/connect")
    setup.mockInput.pressEnter()
    await setup.waitForFrame((f) => f.includes("Kết nối provider"))
    await setup.mockInput.typeText(filter)
    setup.mockInput.pressEnter()
    await setup.waitForFrame((f) => f.includes("API key ·"))
    await setup.mockInput.pasteBracketedText(key)
    await setup.waitForFrame((f) => f.includes(`${key.length} ký tự`))
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.dialog === "model")
  }

  /**
   * Kết thúc ngay khoảng thời gian "nhấn Ctrl+C/Ctrl+D lần nữa để thoát", để phím tiếp theo bắt đầu lại từ đầu. Chỉ
   * test của chính khoảng thời gian đó mới chờ hết (800 ms, EXIT_WINDOW_MS); năm lần sleep 900 ms nữa từng nằm trong
   * file chậm nhất của bộ test.
   */
  const disarmExit = () => setState("exitArmed", undefined)

  const waitMcp = async (pred: () => boolean, what = pred.toString()) => {
    // Khởi tạo hoặc dừng server tốn thời gian thật, nên poll theo đồng hồ thay vì theo các lượt render.
    for (let i = 0; i < 200 && !pred(); i++) await new Promise((r) => setTimeout(r, 100))
    expect({ what, ok: pred(), mcp: pred() ? undefined : state.mcp.map((s) => `${s.name}:${s.state}:${s.error ?? ""}`) }).toEqual({ what, ok: true, mcp: undefined })
  }

  /** Các đoạn văn bản assistant của lượt cuối: trên màn hình (từ dòng người dùng của nó) và trong lịch sử (từ tin nhắn người dùng của nó). */
  function lastTurnAnswers(prompt: string) {
    const from = state.lines.findLastIndex((l) => l.kind === "user" && l.text === prompt)
    const shown = state.lines.slice(from).flatMap((l) => (l.kind === "assistant" && l.text.trim() ? [l.text.trim()] : []))
    const at = state.history.findLastIndex((m) => m.role === "user")
    const stored = state.history.slice(at).flatMap((m) => {
      if (m.role !== "assistant") return []
      const text = typeof m.content === "string" ? m.content : m.content.flatMap((p) => (p.type === "text" ? [p.text] : [])).join("")
      return text.trim() ? [text.trim()] : []
    })
    return { shown, stored }
  }

  /** Chờ cho đến khi lượt của `prompt` kết thúc với câu trả lời của mock trên màn hình, và trả về frame đó. */
  async function turnEnded(prompt: string) {
    await setup.waitFor(() => {
      const from = state.lines.findLastIndex((l) => l.kind === "user" && l.text === prompt)
      return from >= 0 && !state.streaming && state.lines.slice(from).some((l) => l.kind === "assistant" && l.text.includes("HẾT-CÂU-TRẢ-LỜI"))
    })
    // Câu trả lời bên dưới prompt của lượt này (một câu trả lời trước đó ở phía trên không tính), streaming đã xong.
    return setup.waitForFrame((f) => {
      const at = f.lastIndexOf(`❯ ${prompt}`)
      return at >= 0 && f.slice(at).includes("HẾT-CÂU-TRẢ-LỜI") && !f.includes("đang trả lời")
    })
  }

  /**
   * Một câu hỏi đang mở, rồi được vẽ ra. State trước: ngay sau lượt trước một frame vẫn có thể
   * hiển thị câu hỏi cuối (giống hệt), và một phím gửi lúc đó không tới được ai (chập chờn khi tải nặng).
   */
  async function questionShown(text = "Câu hỏi cho bạn") {
    await setup.waitFor(() => state.question !== undefined)
    return setup.waitForFrame((f) => f.includes(text))
  }

  /** Một test ask thất bại không được để câu hỏi của nó mở cho các test sau. */
  function closeQuestions() {
    if (state.question) runtime.questions.cancelAll()
  }

  /** Các dòng văn bản của prompt: dòng "› " và các dòng xuống dòng bên dưới nó, cho tới viền dưới. */
  function promptRows(frame: string) {
    const rows = frame.split("\n")
    const start = rows.findLastIndex((r) => r.includes("› "))
    if (start < 0) return []
    const out: string[] = []
    for (let i = start; i < rows.length && !rows[i]!.includes("──"); i++) out.push(rows[i]!.slice(0, 96).slice(rows[start]!.indexOf("› ") + 2).trimEnd())
    return out
  }

  /** Văn bản của prompt khi việc render đã ổn định (một lần chèn thứ hai muộn sẽ hiện ra lúc đó). */
  async function settledPrompt() {
    await new Promise((r) => setTimeout(r, 60))
    await setup.renderOnce()
    return promptRows(setup.captureCharFrame()).join("").trim()
  }

  /** Nhấn Esc hai lần để xoá prompt (lần nhấn đầu chỉ cảnh báo). */
  async function clearPrompt() {
    resetNotifications() // một cảnh báo do test trước để lại không được tính
    setup.mockInput.pressEscape()
    await setup.waitForFrame((f) => f.includes("Esc lần nữa để xoá ô nhập"))
    setup.mockInput.pressEscape()
    await setup.waitForFrame((f) => f.includes("Hỏi về thị trường"))
  }

  /** Tin nhắn người dùng của request chat mới nhất, dạng JSON. */
  const lastUserContent = () => {
    const messages = chatBodies.at(-1)?.messages ?? []
    return JSON.stringify(messages.filter((m) => m.role === "user").at(-1)?.content ?? "")
  }

  /** Gửi nội dung trong prompt với groq/<model> và chờ câu trả lời kết thúc. */
  async function sendWith(model: string, expectUser: string) {
    await setKey("groq", "gsk-good-key")
    // Lượt đọc model từ file config; thanh trạng thái thì đọc từ store.
    await saveConfig({ provider: "groq", model })
    setState({ provider: "groq", model })
    const before = chatBodies.length
    setup.mockInput.pressEnter()
    await waitMcp(() => chatBodies.length > before && !state.streaming && state.lines.some((l) => l.kind === "user" && l.text.includes(expectUser)))
  }

  /** Một tool chờ cho đến khi được thả ra sẽ giữ lượt ở trạng thái streaming. */
  async function slowTool() {
    const { z } = await import("zod")
    const gate = { release: () => {} }
    runtime.registry.register({
      name: "cho_lau",
      description: "Đợi (tool thử)",
      input: z.object({}),
      readOnly: true,
      execute: (_input, ctx) =>
        new Promise((resolve, reject) => {
          gate.release = () => resolve("xong")
          ctx.signal.addEventListener("abort", () => reject(new Error("aborted")), { once: true })
        }),
    })
    mock.callSlowTool = true
    return gate
  }

  /** Poll các frame theo đồng hồ (một editor là một tiến trình thật). */
  async function waitFrameMs(pred: (frame: string) => boolean) {
    let frame = ""
    for (let i = 0; i < 100; i++) {
      await setup.renderOnce()
      frame = setup.captureCharFrame()
      if (pred(frame)) return frame
      await new Promise((r) => setTimeout(r, 100))
    }
    throw new Error(`frame never matched ${pred}:\n${frame}`)
  }

  return {
    home,
    cwd,
    runtime,
    memory,
    mock,
    chatCalls,
    chatBodies,
    osc52,
    copied,
    DEMO,
    LONG,
    REPLY,
    MARKUP_REPLY,
    ASK_ONE,
    ASK_MANY,
    CATALOG,
    PATIENCE_MS,
    App,
    idleTimerForTests,
    state,
    setState,
    LOADED_PREFIX,
    SOURCE_FAILED_PREFIX,
    resetNotifications,
    say,
    reconcile,
    unwrap,
    readJson,
    setKey,
    loadConfig,
    saveConfig,
    initRuntime,
    NoopMemory,
    setClipboardSpawn,
    currentSession,
    startSession,
    command,
    show,
    connect,
    disarmExit,
    waitMcp,
    lastTurnAnswers,
    turnEnded,
    questionShown,
    closeQuestions,
    promptRows,
    settledPrompt,
    clearPrompt,
    lastUserContent,
    sendWith,
    slowTool,
    waitFrameMs,
    /** App đã render, được đặt trong beforeAll. */
    get setup() {
      return setup
    },
  }
}
