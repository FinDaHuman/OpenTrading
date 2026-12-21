import { connectedProviders, getKey } from "./auth"
import { setOpenRouterMessages } from "./providers"
import { loadConfig } from "./config"
import { loadCatalog, type CatalogProvider } from "./catalog"
import { routingFor, type OpenRouterRouting } from "./openrouter-routing"
import { gapsLine } from "./loop/failures"
import { classifyFailure, describeFailure } from "./retry"
import { shortLabel } from "./tools/label"
import { SOURCE_FAILED_PREFIX } from "./tools/outcome"

export class ChatSetupError extends Error {}

/** `routing`: ghim provider của OpenRouter cho model này (config `openrouter.routing`), khi có đặt. */
export type Target = { provider: CatalogProvider; model: string; apiKey: string; routing?: OpenRouterRouting }

/**
 * Provider, model và key mà một request được gửi tới: những cái đã cấu hình, hoặc `override` (model
 * riêng của một subagent). Một override chỉ nêu model thì giữ provider đã cấu hình.
 */
export async function resolveTarget(override?: { provider?: string; model?: string }): Promise<Target> {
  const [config, catalog] = await Promise.all([loadConfig(), loadCatalog()])
  // Dùng API nào để nói chuyện với Claude trên OpenRouter (providers.ts wireOf), theo config vừa đọc.
  setOpenRouterMessages(config.openrouter?.messagesApi !== false)
  const id = override?.provider ?? config.provider ?? (await connectedProviders())[0]
  if (!id) throw new ChatSetupError("Chưa kết nối provider. Gõ /connect để nhập API key.")
  const provider = catalog[id]
  if (!provider) throw new ChatSetupError(`Không tìm thấy provider "${id}" trong danh mục. Gõ /connect.`)
  const apiKey = await getKey(id)
  if (!apiKey) throw new ChatSetupError(`Chưa có API key cho ${provider.name}. Gõ /connect.`)
  const model = override?.provider ? override.model : (override?.model ?? config.model)
  if (!model) throw new ChatSetupError("Chưa chọn model. Gõ /model.")
  // Tính cho model được chọn cuối cùng, sau override của subagent.
  const routing = provider.id === "openrouter" ? routingFor(config, model) : undefined
  return { provider, model, apiKey, ...(routing ? { routing } : {}) }
}

/** Biến lỗi SDK/mạng thành một dòng dễ đọc. */
export function describeError(error: unknown): string {
  if (error instanceof ChatSetupError) return error.message
  const e = error as { statusCode?: number; message?: string; name?: string; lastError?: unknown }
  // Khi hết lượt retry, SDK bọc lỗi thật lại ("Failed after 3 attempts…").
  if (e?.name === "AI_RetryError" && e.lastError) return describeError(e.lastError)
  if (e?.name === "AbortError") return "Đã huỷ."
  // AbortSignal.timeout đã kích hoạt (giới hạn riêng của một tool hoặc một request phụ): câu tiếng Anh của nó không nói lên gì.
  if (e?.name === "TimeoutError") return "Hết thời gian chờ phản hồi."
  const status = e?.statusCode
  // OpenRouter: model chỉ được cung cấp cho các ứng dụng mà nó nhận ra, không phải lỗi key.
  if (status === 403 && /agentic harness/i.test(e?.message ?? ""))
    return `Model này chỉ dùng được qua các app OpenRouter công nhận, OpenTrading chưa nằm trong danh sách đó (403): ${providerText(e?.message)}. Gõ /model để chọn model khác.`
  // OpenRouter không tìm được provider nào cho request: thường do ghim (openrouter.routing) mà không ai phục vụ.
  // So khớp theo nội dung chữ, không theo status: provider bị ghim mà đang sập có thể trả về 502/503.
  if (/no (allowed )?(endpoints|providers) (found|are available)/i.test(e?.message ?? "")) {
    const funnel = routingFunnel(e?.message ?? "")
    const said = funnel ? funnel.text : providerText(e?.message)
    const account = funnel?.account ? " Provider bị loại theo cài đặt tài khoản OpenRouter: xem openrouter.ai/settings/privacy." : ""
    return `OpenRouter không có provider nào phục vụ được request này${status ? ` (${status})` : ""}: ${said}.${account} Nếu đang ghim provider (openrouter.routing trong config.json), kiểm tra lại ghim hoặc cho phép fallback.`
  }
  if (status === 401 || status === 403)
    return `API key không hợp lệ hoặc không có quyền (${status}). Gõ /connect để nhập lại.`
  if (status === 404) {
    // Provider nói lý do (Google: "no longer available to new users… use models/gemini-3.8-flash").
    const said = providerText(e?.message)
    return `Model không dùng được với provider này (404)${said ? `: ${said}` : ""}. Gõ /model để chọn model khác.`
  }
  if (status === 429) return describeFailure(error) ?? "Hết quota hoặc bị giới hạn tốc độ (429). Thử lại sau hoặc đổi model."
  if (status === 400 && /tool/i.test(e?.message ?? "") && /support/i.test(e?.message ?? ""))
    return "Model này không hỗ trợ gọi tool (400). Gõ /model để chọn model khác."
  // Một stream bị đứt sau khi đã nhận 200, vẫn đứt sau các lần gửi lại (agent.ts STREAM_RESUMES).
  if (status !== undefined && status >= 200 && status < 300 && classifyFailure(error).kind === "network")
    return "Kết nối tới model bị ngắt giữa chừng, gửi lại vẫn không được. Thử lại sau hoặc đổi model (/model)."
  const message = e?.message ?? String(error)
  return status ? `Lỗi ${status}: ${message}` : message
}

/** Độ dài tối đa của nội dung lỗi từ provider mà một dòng lỗi giữ lại (opencode cũng giữ nó, trừ trang HTML). */
const PROVIDER_TEXT_MAX = 300

/** Danh sách bị loại dài hơn mức này thì chỉ đếm, không liệt kê tên (bộ lọc fallback có thể nêu ~50 tên). */
const FUNNEL_NAMES_MAX = 3

/**
 * Bản rút gọn của câu "Every candidate endpoint was removed during routing: Filter by X removed a, b
 * (why); …" của OpenRouter: mỗi bộ lọc kèm những gì nó đã loại, để lý do một provider bị ghim
 * bị loại (ví dụ chính sách dữ liệu của tài khoản) còn giữ được sau giới hạn độ dài. Undefined với nội dung khác.
 * `account`: một bộ lọc dẫn tới cài đặt riêng của tài khoản.
 */
function routingFunnel(message: string): { text: string; account: boolean } | undefined {
  const flat = message.replace(/\s+/g, " ").trim()
  const at = flat.indexOf("removed during routing:")
  if (at < 0) return undefined
  // Không cắt tới dấu "." đầu tiên: model id có chứa dấu chấm (deepseek-v4.1-flash).
  const head = flat.slice(0, at).replace(/\s*Every candidate endpoint was\s*$/i, "").replace(/\.$/, "")
  const steps: string[] = []
  let account = false
  for (const segment of flat.slice(at + "removed during routing:".length).replace(/\.$/, "").split(";")) {
    const m = /^\s*Filter by (.+?) removed (.+?)(?: \((.+)\))?\s*$/.exec(segment)
    if (!m) continue
    const names = m[2]!.split(",").map((s) => s.trim()).filter(Boolean)
    const list = names.length > FUNNEL_NAMES_MAX ? `${names.length} provider` : names.join(", ")
    if (m[3] && /account settings/i.test(m[3])) account = true
    steps.push(`${m[1]} loại ${list}${m[3] ? ` (${m[3]})` : ""}`)
  }
  if (steps.length === 0) return undefined
  // Không giới hạn như providerText: danh sách vốn đã ngắn, và lý do mới là điều quan trọng.
  return { text: `${head}. ${steps.join("; ")}`, account }
}

/** Nguyên văn lời của provider, một dòng và có giới hạn độ dài; không có gì với trang lỗi HTML. */
function providerText(message: string | undefined): string {
  // Nơi gọi tự kết thúc câu.
  const text = (message ?? "").replace(/\s+/g, " ").trim().replace(/\.+$/, "")
  if (!text || /^<(!doctype|html|head|body)\b/i.test(text)) return ""
  return text.length > PROVIDER_TEXT_MAX ? `${text.slice(0, PROVIDER_TEXT_MAX)}…` : text
}

// Kiểm tra thủ công nhanh không cần TUI: `bun src/core/chat.ts "mấy giờ rồi?"`.
// Prompt MCP chạy như trong TUI: `/server:prompt args` (hoặc `/prompt args` khi tên là duy nhất).
// Các tool ghi bị từ chối ở đây: không có UI để phê duyệt chúng.
if (import.meta.main) {
  const { runAgent } = await import("./agent")
  const { initRuntime } = await import("./runtime")
  const { loadSkills } = await import("./skills/loader")
  const { parseCommand, parsePromptArgs } = await import("../tui/commands")
  const { skills } = await loadSkills()
  const { loadAgents } = await import("./agents/loader")
  const { setAgents } = await import("./runtime")
  const runtime = initRuntime({ skills: () => skills })
  setAgents(runtime, (await loadAgents()).agents)
  const { registry } = runtime
  const fail = async (message: string) => {
    console.error(message)
    await runtime.mcp.stop()
    process.exit(1)
  }
  await runtime.mcp.start()
  let input = process.argv.slice(2).join(" ") || "Xin chào"
  const cmd = input.startsWith("/") ? parseCommand(input) : undefined
  if (cmd) {
    const prompts = runtime.mcp.allPrompts()
    const exact = prompts.filter((p) => `${p.server}:${p.name}`.toLowerCase() === cmd.name)
    const bare = prompts.filter((p) => p.name.toLowerCase() === cmd.name)
    const prompt = exact[0] ?? (bare.length === 1 ? bare[0] : undefined)
    if (!prompt) {
      await fail(bare.length > 1 ? `/${cmd.name} có ở nhiều server; gõ /server:${cmd.name}.` : `Không có prompt /${cmd.name}.`)
    } else {
      const parsed = parsePromptArgs(prompt.arguments, cmd.args)
      if ("error" in parsed) await fail(`/${cmd.name}: ${parsed.error}`)
      else input = await runtime.mcp.getPrompt(prompt.server, prompt.name, parsed.values)
    }
  }
  try {
    // Không có UI để chọn "chạy mà không có": một nguồn đọc thất bại sẽ dừng tại đây qua fail(), mã thoát 1.
    const constraints = runtime.constraints
    for await (const event of runAgent({ history: [], input, skills, registry, constraints, serverInstructions: () => runtime.mcp.instructions() })) {
      if (event.type === "text-delta") process.stdout.write(event.text)
      else if (event.type === "tool-start") process.stdout.write(`\n⚙ ${shortLabel(event.label)}\n`)
      else if (event.type === "tool-end") process.stdout.write(`${!event.ok ? "✕" : event.output.startsWith(SOURCE_FAILED_PREFIX) ? "!" : "✓"} ${event.output.slice(0, 200)}\n`)
      else if (event.type === "notice") console.error(event.text)
      else if (event.type === "done" && event.dataGaps) console.error(gapsLine(event.dataGaps))
      else if (event.type === "error") console.error(event.message)
    }
    process.stdout.write("\n")
  } catch (error) {
    await fail(describeError(error))
  }
  await runtime.mcp.stop()
}
