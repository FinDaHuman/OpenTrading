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

/** `routing`: OpenRouter provider pinning for this model (config `openrouter.routing`), when set. */
export type Target = { provider: CatalogProvider; model: string; apiKey: string; routing?: OpenRouterRouting }

/**
 * The provider, model and key a request goes to: the configured ones, or `override` (a
 * subagent's own model). An override naming only a model keeps the configured provider.
 */
export async function resolveTarget(override?: { provider?: string; model?: string }): Promise<Target> {
  const [config, catalog] = await Promise.all([loadConfig(), loadCatalog()])
  // Which API Claude on OpenRouter is spoken to with (providers.ts wireOf), from the config just read.
  setOpenRouterMessages(config.openrouter?.messagesApi !== false)
  const id = override?.provider ?? config.provider ?? (await connectedProviders())[0]
  if (!id) throw new ChatSetupError("Chưa kết nối provider. Gõ /connect để nhập API key.")
  const provider = catalog[id]
  if (!provider) throw new ChatSetupError(`Không tìm thấy provider "${id}" trong danh mục. Gõ /connect.`)
  const apiKey = await getKey(id)
  if (!apiKey) throw new ChatSetupError(`Chưa có API key cho ${provider.name}. Gõ /connect.`)
  const model = override?.provider ? override.model : (override?.model ?? config.model)
  if (!model) throw new ChatSetupError("Chưa chọn model. Gõ /model.")
  // Computed for the model finally chosen, after a subagent's override.
  const routing = provider.id === "openrouter" ? routingFor(config, model) : undefined
  return { provider, model, apiKey, ...(routing ? { routing } : {}) }
}

/** Turn SDK/network errors into one readable line. */
export function describeError(error: unknown): string {
  if (error instanceof ChatSetupError) return error.message
  const e = error as { statusCode?: number; message?: string; name?: string; lastError?: unknown }
  // When retries run out the SDK wraps the real error ("Failed after 3 attempts…").
  if (e?.name === "AI_RetryError" && e.lastError) return describeError(e.lastError)
  if (e?.name === "AbortError") return "Đã huỷ."
  // AbortSignal.timeout fired (a tool's or a side request's own limit): its English text says nothing.
  if (e?.name === "TimeoutError") return "Hết thời gian chờ phản hồi."
  const status = e?.statusCode
  // OpenRouter: a model offered only to apps it recognises, not a key problem.
  if (status === 403 && /agentic harness/i.test(e?.message ?? ""))
    return `Model này chỉ dùng được qua các app OpenRouter công nhận, OpenTrading chưa nằm trong danh sách đó (403): ${providerText(e?.message)}. Gõ /model để chọn model khác.`
  // OpenRouter found no provider for the request: often a pin (openrouter.routing) nobody serves.
  // Matched on the text, not the status: a pinned provider that is down can come back as 502/503.
  if (/no (allowed )?(endpoints|providers) (found|are available)/i.test(e?.message ?? "")) {
    const funnel = routingFunnel(e?.message ?? "")
    const said = funnel ? funnel.text : providerText(e?.message)
    const account = funnel?.account ? " Provider bị loại theo cài đặt tài khoản OpenRouter: xem openrouter.ai/settings/privacy." : ""
    return `OpenRouter không có provider nào phục vụ được request này${status ? ` (${status})` : ""}: ${said}.${account} Nếu đang ghim provider (openrouter.routing trong config.json), kiểm tra lại ghim hoặc cho phép fallback.`
  }
  if (status === 401 || status === 403)
    return `API key không hợp lệ hoặc không có quyền (${status}). Gõ /connect để nhập lại.`
  if (status === 404) {
    // The provider says why (Google: "no longer available to new users… use models/gemini-3.8-flash").
    const said = providerText(e?.message)
    return `Model không dùng được với provider này (404)${said ? `: ${said}` : ""}. Gõ /model để chọn model khác.`
  }
  if (status === 429) return describeFailure(error) ?? "Hết quota hoặc bị giới hạn tốc độ (429). Thử lại sau hoặc đổi model."
  if (status === 400 && /tool/i.test(e?.message ?? "") && /support/i.test(e?.message ?? ""))
    return "Model này không hỗ trợ gọi tool (400). Gõ /model để chọn model khác."
  // A stream that broke after a 200, still broken after the resends (agent.ts STREAM_RESUMES).
  if (status !== undefined && status >= 200 && status < 300 && classifyFailure(error).kind === "network")
    return "Kết nối tới model bị ngắt giữa chừng, gửi lại vẫn không được. Thử lại sau hoặc đổi model (/model)."
  const message = e?.message ?? String(error)
  return status ? `Lỗi ${status}: ${message}` : message
}

/** Most of a provider's error text an error line keeps (opencode keeps it too, minus HTML pages). */
const PROVIDER_TEXT_MAX = 300

/** A removal list longer than this is counted, not named (the fallback filter can name ~50). */
const FUNNEL_NAMES_MAX = 3

/**
 * OpenRouter's "Every candidate endpoint was removed during routing: Filter by X removed a, b
 * (why); …" in short: each filter with what it removed, so the reason a pinned provider was
 * dropped (e.g. the account's data policy) survives the length cap. Undefined for other texts.
 * `account`: a filter cites the account's own settings.
 */
function routingFunnel(message: string): { text: string; account: boolean } | undefined {
  const flat = message.replace(/\s+/g, " ").trim()
  const at = flat.indexOf("removed during routing:")
  if (at < 0) return undefined
  // Not up to the first ".": model ids hold dots (deepseek-v4.1-flash).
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
  // Not capped like providerText: lists are already short, and the reasons are the point.
  return { text: `${head}. ${steps.join("; ")}`, account }
}

/** The provider's own words, one line and capped; nothing for an HTML error page. */
function providerText(message: string | undefined): string {
  // The caller ends the sentence itself.
  const text = (message ?? "").replace(/\s+/g, " ").trim().replace(/\.+$/, "")
  if (!text || /^<(!doctype|html|head|body)\b/i.test(text)) return ""
  return text.length > PROVIDER_TEXT_MAX ? `${text.slice(0, PROVIDER_TEXT_MAX)}…` : text
}

// Quick manual check without the TUI: `bun src/core/chat.ts "mấy giờ rồi?"`.
// MCP prompts run as in the TUI: `/server:prompt args` (or `/prompt args` when the name is unique).
// Write tools are refused here: there is no UI to approve them.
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
    // No UI to choose "run without": a source that fails to read stops here through fail(), exit code 1.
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
