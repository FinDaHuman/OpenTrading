import { isOpenRouter, isOpenRouterHost, sdkOf } from "./providers"
import type { CatalogModel, CatalogProvider } from "./catalog"

/**
 * Reasoning effort, đặt tên theo cách Claude Code gọi. Mỗi provider viết nó theo cách riêng
 * (Gemini thinkingLevel/thinkingBudget, Anthropic effort, OpenAI và Groq reasoningEffort,
 * OpenRouter reasoning.effort);
 * effortOptions() làm việc chuyển đổi. Một mức mà model không có sẽ hạ xuống mức cao nhất mà nó có
 * (Claude Code: "xhigh runs as high on Opus 4.6"; codex kiểm tra hợp lệ theo các mức của model).
 * `off` tắt reasoning ở những model cho phép; ở model khác nó chạy như mức thấp nhất.
 */
export const EFFORT_LEVELS = ["off", "low", "medium", "high", "xhigh", "max"] as const
export type Effort = (typeof EFFORT_LEVELS)[number]

export const isEffort = (value: unknown): value is Effort => typeof value === "string" && (EFFORT_LEVELS as readonly string[]).includes(value)

type Json = string | number | boolean | null | Json[] | { [key: string]: Json | undefined }
type JsonObject = { [key: string]: Json | undefined }
type ProviderOptions = Record<string, JsonObject>
type EffortTarget = { provider: CatalogProvider; model: string }

const ALL: Effort[] = ["low", "medium", "high", "xhigh", "max"]
const UP_TO_HIGH: Effort[] = ["low", "medium", "high"]

/** Ngân sách thinking của Gemini 2.5 (token) theo từng mức; Pro cho phép tối đa 32k, Flash tối đa 24k; 0 tắt thinking của Flash. */
const GEMINI_BUDGET: Record<Effort, number> = { off: 0, low: 1024, medium: 4096, high: 8192, xhigh: 16384, max: 32768 }

interface Scheme {
  /** Thấp nhất trước; `off` chỉ có ở model có thể ngừng reasoning. */
  levels: Effort[]
  /** undefined: không có gì để gửi cho mức đó (off trên một Claude mà harness không bao giờ bật thinking). */
  options: (level: Effort) => ProviderOptions | undefined
  /** Những gì provider nhận được cho `level`, dùng cho bước effort của /model. */
  detail: (level: Effort) => string
}

/** Cách một model nhận effort, hoặc undefined khi nó không có núm chỉnh (hoặc không phải reasoning model). */
function schemeFor(target: EffortTarget): Scheme | undefined {
  const info = target.provider.models[target.model]
  if (info?.reasoning === false) return undefined
  const { npm, baseURL } = sdkOf(target.provider, target.model)
  const id = target.model.toLowerCase()
  if (npm === "@ai-sdk/google") {
    if (/gemini-3/.test(id)) {
      // Gemini 3 Pro nhận low/high; Flash và Flash-Lite nhận thêm medium.
      const levels: Effort[] = /pro/.test(id) ? ["low", "high"] : UP_TO_HIGH
      return { levels, options: (level) => ({ google: { thinkingConfig: { thinkingLevel: level } } }), detail: (level) => `thinkingLevel ${level}` }
    }
    if (/gemini-2\.5/.test(id)) {
      // Flash và Flash-Lite tắt thinking bằng ngân sách bằng 0; Pro thì không thể (ít nhất 128).
      const levels: Effort[] = /pro/.test(id) ? ALL : ["off", "low", "medium", "high", "xhigh"]
      return {
        levels,
        options: (level) => ({ google: { thinkingConfig: { thinkingBudget: GEMINI_BUDGET[level] } } }),
        detail: (level) => `thinkingBudget ${GEMINI_BUDGET[level]}`,
      }
    }
    return undefined
  }
  // Claude trên Messages API của OpenRouter (providers.ts wireOf): các mức mà entry catalog của nó liệt kê, như mọi
  // model OpenRouter khác, gửi theo cách của Anthropic (output_config.effort); off tắt thinking.
  if (npm === "@ai-sdk/anthropic" && isOpenRouterHost(baseURL)) {
    const listed = catalogEfforts(info)
    const off = canStopOnOpenRouter(target, listed)
    const levels: Effort[] = [...(off ? ["off" as const] : []), ...listed.filter(isEffort).filter((l) => l !== "off")]
    if (levels.length === 0) return undefined
    return {
      levels,
      options: (level) => ({ anthropic: level === "off" ? THINKING_OFF : { effort: level } }),
      detail: (level) => (level === "off" ? "thinking disabled" : `effort ${level}`),
    }
  }
  if (npm === "@ai-sdk/anthropic") {
    // Trên mức high chỉ ở nơi thinking luôn bật: request của harness không bao giờ bật thinking,
    // và Claude Code gửi high thay thế cho các model (Opus 5) từ chối tổ hợp này.
    if (/claude-(opus-5-5|sonnet-5-5|haiku-5-5|fable)/.test(id)) return anthropic(ALL)
    // Thinking tắt trên các model này trừ khi request bật nó lên, việc mà harness không bao giờ làm:
    // off không gửi effort nào cả.
    if (/claude-(opus-4-[5-8]|sonnet-4-6|opus-5|sonnet-5)/.test(id)) return anthropic(["off", ...UP_TO_HIGH])
    return undefined
  }
  // Chỉ endpoint chính thức của OpenAI: một bên thứ ba đứng sau @ai-sdk/openai có thể từ chối trường này.
  if (npm === "@ai-sdk/openai" && !baseURL) {
    // "none" tắt reasoning từ gpt-5.1 trở đi (opencode: các model trước 2025-11-13 từ chối nó);
    // các model -pro bắt buộc phải reasoning (OpenRouter liệt kê gpt-5.5-pro là bắt buộc).
    if (/^gpt-5\.([2-9]|\d{2,})|^gpt-([6-9]|\d{2,})/.test(id)) return openai([...(/-pro\b/.test(id) ? [] : ["off" as const]), "low", "medium", "high", "xhigh"])
    if (/^(gpt-5|o\d)/.test(id)) return openai(UP_TO_HIGH)
    return undefined
  }
  if (npm === "@ai-sdk/groq" && /gpt-oss/.test(id)) {
    return { levels: UP_TO_HIGH, options: (level) => ({ groq: { reasoningEffort: level } }), detail: (level) => `reasoningEffort ${level}` }
  }
  // Chính OpenRouter (không phải một gateway dùng lại SDK của nó): các mức mà mỗi model liệt kê trong
  // catalog. Một id ở đó là nhiều nhà cung cấp, nên không mẫu id nào có thể biết được; một model
  // không liệt kê mức nào (một công tắc bật/tắt, một ngân sách token, không gì cả) thì không có núm chỉnh, như chính
  // models API của OpenRouter nói ("When omitted, the model does not expose effort selection").
  // `off`: effort "none" ở nơi được liệt kê (Claude từ chối nó: enabled:false), hoặc công tắc bật/tắt.
  if (npm === "@openrouter/ai-sdk-provider" && isOpenRouter(baseURL)) {
    const listed = catalogEfforts(info)
    const off = offOnOpenRouter(target, listed)
    const levels: Effort[] = [...(off ? ["off" as const] : []), ...listed.filter(isEffort).filter((l) => l !== "off")]
    if (levels.length === 0) return undefined
    const offText = off && "effort" in off ? "reasoning.effort none" : "reasoning.enabled false"
    return {
      levels,
      options: (level) => ({ openrouter: { reasoning: level === "off" ? off! : { effort: level } } }),
      detail: (level) => (level === "off" ? offText : `reasoning.effort ${level}`),
    }
  }
  return undefined
}

const anthropic = (levels: Effort[]): Scheme => ({
  levels,
  options: (level) => (level === "off" ? undefined : { anthropic: { effort: level } }),
  detail: (level) => (level === "off" ? "không bật thinking" : `effort ${level}`),
})
const openai = (levels: Effort[]): Scheme => ({
  levels,
  options: (level) => ({ openai: { reasoningEffort: level === "off" ? "none" : level } }),
  detail: (level) => `reasoningEffort ${level === "off" ? "none" : level}`,
})

/**
 * Cách một model OpenRouter ngừng reasoning, hoặc undefined khi không thể: effort "none" khi
 * entry catalog của nó liệt kê (enabled:false cho Claude, vốn từ chối "none"), nếu không thì enabled:false
 * khi nó có công tắc bật/tắt. Model có reasoning bắt buộc thì không có cái nào.
 */
/** "Không thinking" của Claude qua Anthropic SDK. */
const THINKING_OFF = { thinking: { type: "disabled" } }

/** Một model OpenRouter có thể ngừng reasoning hay không: có liệt kê "none", hoặc có công tắc bật/tắt. */
const canStopOnOpenRouter = (target: EffortTarget, listed: string[]) =>
  listed.includes("none") || (target.provider.models[target.model]?.reasoning_options ?? []).some((o) => o.type === "toggle")

function offOnOpenRouter(target: EffortTarget, listed: string[]): JsonObject | undefined {
  if (listed.includes("none")) return CLAUDE_ID.test(target.model) ? { enabled: false } : { effort: "none" }
  const toggle = (target.provider.models[target.model]?.reasoning_options ?? []).some((o) => o.type === "toggle")
  return toggle ? { enabled: false } : undefined
}

/** Các mức mà model chấp nhận, thấp nhất trước; rỗng khi nó không có núm chỉnh effort. */
export function supportedEfforts(target: EffortTarget): Effort[] {
  return schemeFor(target)?.levels ?? []
}

/** Thiết lập riêng của provider cho `level` ("thinkingLevel high", "thinkingBudget 8192"…). */
export function effortDetail(target: EffortTarget, level: Effort): string | undefined {
  const scheme = schemeFor(target)
  return scheme?.levels.includes(level) ? scheme.detail(level) : undefined
}

/**
 * Mức thực sự được gửi. `off` chỉ bao giờ là khớp chính xác: muốn off trên một model không thể
 * ngừng reasoning thì chạy như mức thấp nhất của nó, và không mức reasoning nào hạ xuống off (low trên
 * deepseek-v4-pro, vốn liệt kê none/high/xhigh, chạy như high; high trên một model chỉ có
 * công tắc bật/tắt thì không gửi gì). Mọi mức khác: mức cao nhất mà model có, bằng hoặc thấp hơn nó,
 * nếu không thì mức thấp nhất của model.
 */
export function effectiveEffort(target: EffortTarget, wanted: Effort | undefined): Effort | undefined {
  if (!wanted) return undefined
  const levels = schemeFor(target)?.levels
  if (!levels?.length) return undefined
  if (wanted === "off" && levels.includes("off")) return "off"
  const reasoning = levels.filter((l) => l !== "off")
  const rank = EFFORT_LEVELS.indexOf(wanted)
  return reasoning.filter((l) => EFFORT_LEVELS.indexOf(l) <= rank).at(-1) ?? reasoning[0]
}

/** Provider options cho `wanted`, hoặc undefined (không yêu cầu mức nào, hoặc model không có núm chỉnh). */
export function effortOptions(target: EffortTarget, wanted: Effort | undefined): ProviderOptions | undefined {
  const level = effectiveEffort(target, wanted)
  return level ? schemeFor(target)!.options(level) : undefined
}

/** Các ký hiệu effort của Claude Code (○ ◐ ● ◉), hiển thị cạnh mức; ⊘ cho off. */
export const EFFORT_SYMBOL: Record<Effort, string> = { off: "⊘", low: "○", medium: "◐", high: "●", xhigh: "◉", max: "◉" }

/**
 * Một bước qua `choices` (undefined = mặc định của provider, "auto"), quay vòng:
 * ←/→ trong /effort, ctrl+t trong prompt. Một giá trị không nằm trong `choices` sẽ chuyển sang giá trị kề nó.
 */
export function stepEffort(current: Effort | undefined, choices: (Effort | undefined)[], dir: 1 | -1): Effort | undefined {
  if (choices.length === 0) return current
  let at = choices.indexOf(current)
  if (at < 0) {
    // Một mức mà model không có: bắt đầu từ vị trí nó sẽ nằm trong các lựa chọn.
    const rank = current ? EFFORT_LEVELS.indexOf(current) : -1
    at = choices.findLastIndex((c) => (c ? EFFORT_LEVELS.indexOf(c) : -1) <= rank)
    if (dir < 0) at += 1
  }
  return choices[(at + dir + choices.length) % choices.length]
}

/** Những gì config lưu cho mỗi model: provider id, rồi model id (id của OpenRouter chứa `/`), rồi mức; "auto" = không có. */
export type SavedEfforts = Record<string, Record<string, Effort | "auto">>
type EffortSettings = { effort?: unknown; efforts?: SavedEfforts }

/** Các lựa chọn của một picker cho `target`: auto, rồi các mức mà nó nhận. */
export const effortChoices = (target: EffortTarget): (Effort | undefined)[] => [undefined, ...supportedEfforts(target)]

/**
 * Mức được ghi nhớ cho model này, không bao giờ là mức nó không có: entry riêng của nó ("auto" = không có), nếu không thì
 * thiết lập `effort` đơn cũ hơn khi model có đúng mức đó, nếu không thì auto. Một model
 * không bao giờ kế thừa mức của model khác bằng cách hạ nó xuống (02/12: "xhigh that runs as high").
 */
export function savedEffort(config: EffortSettings, target: EffortTarget): Effort | undefined {
  const own = config.efforts?.[target.provider.id]?.[target.model]
  if (own === "auto") return undefined
  const levels = supportedEfforts(target)
  if (isEffort(own)) return levels.includes(own) ? own : undefined
  return isEffort(config.effort) && levels.includes(config.effort) ? config.effort : undefined
}

/** Ném ra cho một mức mà model không nhận; thông điệp liệt kê các mức nó nhận. */
export class UnsupportedEffort extends Error {}

/**
 * Bản vá `efforts` ghi nhớ `level` (undefined = auto) cho model này, giữ nguyên entry của mọi
 * model khác. Hãy dựng nó từ config được đọc bên trong lock của saveConfig: lần lưu thay thế
 * toàn bộ `efforts`.
 */
export function withEffort(config: EffortSettings, target: EffortTarget, level: Effort | undefined): { efforts: SavedEfforts } {
  const levels = supportedEfforts(target)
  if (level && !levels.includes(level)) {
    throw new UnsupportedEffort(levels.length ? `${target.model} nhận: ${levels.join(", ")} (hoặc auto).` : `${target.model} không có mức effort.`)
  }
  const id = target.provider.id
  return { efforts: { ...config.efforts, [id]: { ...config.efforts?.[id], [target.model]: level ?? "auto" } } }
}

/** Deep-merge các provider option (hai cấp: provider, rồi các key của nó; thinkingConfig cũng được merge). */
export function mergeProviderOptions(...parts: (ProviderOptions | undefined)[]): ProviderOptions | undefined {
  let out: ProviderOptions | undefined
  for (const part of parts) {
    if (!part) continue
    out ??= {}
    for (const [provider, opts] of Object.entries(part)) {
      const prev = out[provider] ?? {}
      const merged: JsonObject = { ...prev, ...opts }
      for (const [key, value] of Object.entries(opts)) {
        const before = prev[key]
        if (isPlain(before) && isPlain(value)) merged[key] = { ...before, ...value }
      }
      out[provider] = merged
    }
  }
  return out
}

const isPlain = (v: unknown): v is JsonObject => typeof v === "object" && v !== null && !Array.isArray(v)

/** Các thiết lập giữ cho một thinking model không tiêu hết ngân sách trước khi trả lời. */
export function lowThinking(target: EffortTarget): Record<string, Record<string, unknown>> | undefined {
  const { npm } = sdkOf(target.provider, target.model)
  const id = target.model.toLowerCase()
  if (npm === "@ai-sdk/google") {
    if (/gemini-2\.5-pro/.test(id)) return { google: { thinkingConfig: { thinkingBudget: 128, includeThoughts: false } } }
    if (/gemini-2\.5/.test(id)) return { google: { thinkingConfig: { thinkingBudget: 0, includeThoughts: false } } }
    if (/gemini-3/.test(id)) return { google: { thinkingConfig: { thinkingLevel: "low", includeThoughts: false } } }
    return undefined
  }
  if (npm === "@ai-sdk/openai" && /^(gpt-5|o\d)/.test(id)) return { openai: { reasoningEffort: "low" } }
  if (npm === "@ai-sdk/groq" && /gpt-oss/.test(id)) return { groq: { reasoningEffort: "low" } }
  return undefined
}

/** Khoảng output thêm cho một reasoning model không thể bảo nó nghĩ ít đi. */
export const THINKING_HEADROOM = 2_048
const REASONING_ID = /gpt-oss|deepseek-r1|\br1\b|qwq|qwen3|nemotron|thinking|reason/i

/** Model suy nghĩ trước khi trả lời (flag trong catalog, nếu không thì theo id của nó). */
const isReasoning = (target: EffortTarget) => target.provider.models[target.model]?.reasoning ?? REASONING_ID.test(target.model)

/** Model suy nghĩ trước khi trả lời và lowThinking không có thiết lập nào cho nó. */
export function needsHeadroom(target: EffortTarget) {
  if (lowThinking(target)) return false
  return isReasoning(target)
}

/** Tên các mức effort từ thấp nhất đến cao nhất, theo cách models.dev và OpenRouter viết. */
const EFFORT_ORDER = ["none", "minimal", "low", "medium", "high", "xhigh", "max"]

const lowest = (values: string[]) =>
  [...values].sort((a, b) => (EFFORT_ORDER.indexOf(a) + 1 || 99) - (EFFORT_ORDER.indexOf(b) + 1 || 99))[0]

/**
 * Các tên effort mà một model liệt kê trong catalog (`reasoning_options`), thấp nhất trước và không
 * lặp lại. Được sắp xếp vì thứ tự không được đảm bảo: chính API của OpenRouter liệt kê cao nhất
 * trước, và effectiveEffort hạ dần theo thứ tự này. Các tên ngoài EFFORT_ORDER và
 * các giá trị không phải chuỗi (schema của opencode cho phép null) bị loại bỏ.
 */
function catalogEfforts(info: CatalogModel | undefined): string[] {
  const values = (info?.reasoning_options ?? []).flatMap((o) => (o.type === "effort" && Array.isArray(o.values) ? o.values : []))
  const known = values.filter((v): v is string => typeof v === "string" && EFFORT_ORDER.includes(v))
  return [...new Set(known)].sort((a, b) => EFFORT_ORDER.indexOf(a) - EFFORT_ORDER.indexOf(b))
}

/**
 * Mức reasoning ít nhất mà một model nhận, từ `reasoning_options` trong catalog của nó: off khi có thể tắt,
 * nếu không thì mức effort thấp nhất của nó. undefined: không biết thiết lập nào (không gửi gì).
 */
function leastReasoning(target: EffortTarget): ProviderOptions | undefined {
  const options = target.provider.models[target.model]?.reasoning_options ?? []
  const efforts = catalogEfforts(target.provider.models[target.model])
  const { npm } = sdkOf(target.provider, target.model)
  if (npm === "@ai-sdk/google") {
    // Các mức effort nghĩa là thinkingLevel (Gemini 3 trở đi, các alias *-latest): mức thấp nhất của flash-lite
    // là minimal, của 3.8-flash là low. Gemini 2.5 liệt kê một ngân sách token: lowThinking.
    const level = lowest(efforts)
    return level ? { google: { thinkingConfig: { thinkingLevel: level, includeThoughts: false } } } : (lowThinking(target) as ProviderOptions | undefined)
  }
  if (npm === "@ai-sdk/anthropic" && isOpenRouterHost(sdkOf(target.provider, target.model).baseURL)) {
    // Claude trên Messages API của OpenRouter: tắt thinking khi catalog nói là có thể, nếu không thì dùng effort thấp nhất.
    if (canStopOnOpenRouter(target, efforts)) return { anthropic: THINKING_OFF } as ProviderOptions
    const level = lowest(efforts)
    return level ? ({ anthropic: { effort: level } } as ProviderOptions) : undefined
  }
  if (npm === "@openrouter/ai-sdk-provider") {
    // OpenRouter: effort "none" hoặc enabled:false tắt reasoning; `exclude` chỉ ẩn nó
    // khỏi response (vẫn bị tiêu). Model có reasoning bắt buộc không liệt kê "none".
    // Claude từ chối "none" (tài liệu reasoning của OpenRouter) kể cả khi catalog liệt kê nó.
    if (efforts.includes("none")) return { openrouter: { reasoning: CLAUDE_ID.test(target.model) ? { enabled: false } : { effort: "none" } } }
    if (options.some((o) => o.type === "toggle")) return { openrouter: { reasoning: { enabled: false } } }
    const level = lowest(efforts)
    return level ? { openrouter: { reasoning: { effort: level } } } : undefined
  }
  return lowThinking(target) as ProviderOptions | undefined
}

/** Một model Anthropic trên OpenRouter (`anthropic/…`, hoặc một alias `~anthropic/…-latest`). */
const CLAUDE_ID = /^~?anthropic\//

/**
 * Thiết lập của classifier auto mode: thinking ít nhất mà model cho phép, và có
 * thêm THINKING_HEADROOM hay không. OpenRouter lấy mức reasoning ít nhất trong catalog của nó (lowThinking không có
 * nhánh OpenRouter, nên classifier đã chạy ở mặc định của model: high trên deepseek và grok),
 * với headroom mỗi khi model có reasoning, vì một số model phớt lờ công tắc tắt. Mọi provider
 * khác giữ lowThinking, thiết lập mà recall của classifier đã được đo với nó.
 */
export function classifierThinking(target: EffortTarget): { providerOptions?: ProviderOptions; headroom: boolean } {
  const wire = sdkOf(target.provider, target.model)
  if (wire.npm === "@openrouter/ai-sdk-provider" || (wire.npm === "@ai-sdk/anthropic" && isOpenRouterHost(wire.baseURL))) {
    const reasoning = isReasoning(target)
    const providerOptions = reasoning ? leastReasoning(target) : undefined
    return { ...(providerOptions ? { providerOptions } : {}), headroom: reasoning }
  }
  const providerOptions = lowThinking(target) as ProviderOptions | undefined
  return { ...(providerOptions ? { providerOptions } : {}), headroom: needsHeadroom(target) }
}

/**
 * Thiết lập của một request phụ (tiêu đề session, trình đọc trang của web_fetch): mức reasoning ít nhất mà
 * model nhận, và chỗ cho reasoning bên trên ngân sách riêng của câu trả lời. Ngày 30/10, tiêu đề từ
 * openrouter nvidia/nemotron-3.5-lightning:free trả về rỗng: reasoning của nó đã dùng hết 256
 * token (finish "length"). maxOutputTokens là giới hạn, không phải khoản phí, nên reasoning model luôn
 * nhận được headroom: một số model phớt lờ công tắc "off", và mức minimal của Gemini vẫn có thể suy nghĩ.
 */
export function sideRequest(target: EffortTarget, maxOutputTokens: number): { providerOptions?: ProviderOptions; maxOutputTokens: number } {
  const providerOptions = isReasoning(target) ? leastReasoning(target) : undefined
  return { ...(providerOptions ? { providerOptions } : {}), maxOutputTokens: maxOutputTokens + (isReasoning(target) ? THINKING_HEADROOM : 0) }
}
