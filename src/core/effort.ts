import { isOpenRouter, isOpenRouterHost, sdkOf } from "./providers"
import type { CatalogModel, CatalogProvider } from "./catalog"

/**
 * Reasoning effort, named as Claude Code names it. Each provider spells it its own way
 * (Gemini thinkingLevel/thinkingBudget, Anthropic effort, OpenAI and Groq reasoningEffort,
 * OpenRouter reasoning.effort);
 * effortOptions() translates. A level a model lacks steps down to the highest one it has
 * (Claude Code: "xhigh runs as high on Opus 4.6"; codex validates against the model's levels).
 * `off` turns reasoning off where the model allows it; elsewhere it runs as the lowest level.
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

/** Gemini 2.5 thinking budgets (tokens) per level; Pro allows up to 32k, Flash up to 24k; 0 turns Flash's off. */
const GEMINI_BUDGET: Record<Effort, number> = { off: 0, low: 1024, medium: 4096, high: 8192, xhigh: 16384, max: 32768 }

interface Scheme {
  /** Lowest first; `off` only where the model can stop reasoning. */
  levels: Effort[]
  /** undefined: nothing to send for that level (off on a Claude the harness never turns thinking on for). */
  options: (level: Effort) => ProviderOptions | undefined
  /** What the provider receives for `level`, for the effort step of /model. */
  detail: (level: Effort) => string
}

/** How a model takes effort, or undefined when it has no knob (or is not a reasoning model). */
function schemeFor(target: EffortTarget): Scheme | undefined {
  const info = target.provider.models[target.model]
  if (info?.reasoning === false) return undefined
  const { npm, baseURL } = sdkOf(target.provider, target.model)
  const id = target.model.toLowerCase()
  if (npm === "@ai-sdk/google") {
    if (/gemini-3/.test(id)) {
      // Gemini 3 Pro takes low/high; Flash and Flash-Lite also take medium.
      const levels: Effort[] = /pro/.test(id) ? ["low", "high"] : UP_TO_HIGH
      return { levels, options: (level) => ({ google: { thinkingConfig: { thinkingLevel: level } } }), detail: (level) => `thinkingLevel ${level}` }
    }
    if (/gemini-2\.5/.test(id)) {
      // Flash and Flash-Lite turn thinking off with a zero budget; Pro cannot (128 at least).
      const levels: Effort[] = /pro/.test(id) ? ALL : ["off", "low", "medium", "high", "xhigh"]
      return {
        levels,
        options: (level) => ({ google: { thinkingConfig: { thinkingBudget: GEMINI_BUDGET[level] } } }),
        detail: (level) => `thinkingBudget ${GEMINI_BUDGET[level]}`,
      }
    }
    return undefined
  }
  // Claude on OpenRouter's Messages API (providers.ts wireOf): the levels its catalog entry lists, as for any
  // OpenRouter model, sent the Anthropic way (output_config.effort); off turns thinking off.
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
    // Above high only where thinking is always on: harness requests never turn thinking on,
    // and Claude Code sends high instead to models (Opus 5) that reject the combination.
    if (/claude-(opus-5-5|sonnet-5-5|haiku-5-5|fable)/.test(id)) return anthropic(ALL)
    // Thinking is off on these unless a request turns it on, which the harness never does:
    // off sends no effort at all.
    if (/claude-(opus-4-[5-8]|sonnet-4-6|opus-5|sonnet-5)/.test(id)) return anthropic(["off", ...UP_TO_HIGH])
    return undefined
  }
  // The official OpenAI endpoint only: a third party behind @ai-sdk/openai may reject the field.
  if (npm === "@ai-sdk/openai" && !baseURL) {
    // "none" turns reasoning off from gpt-5.1 on (opencode: models before 2025-11-13 reject it);
    // the -pro models must reason (OpenRouter lists gpt-5.5-pro as mandatory).
    if (/^gpt-5\.([2-9]|\d{2,})|^gpt-([6-9]|\d{2,})/.test(id)) return openai([...(/-pro\b/.test(id) ? [] : ["off" as const]), "low", "medium", "high", "xhigh"])
    if (/^(gpt-5|o\d)/.test(id)) return openai(UP_TO_HIGH)
    return undefined
  }
  if (npm === "@ai-sdk/groq" && /gpt-oss/.test(id)) {
    return { levels: UP_TO_HIGH, options: (level) => ({ groq: { reasoningEffort: level } }), detail: (level) => `reasoningEffort ${level}` }
  }
  // OpenRouter itself (not a gateway that reuses its SDK): the levels each model lists in the
  // catalog. One id there is many vendors, so no id pattern could know them; a model that
  // lists none (an on/off toggle, a token budget, nothing) gets no knob, as OpenRouter's own
  // models API says ("When omitted, the model does not expose effort selection").
  // `off`: effort "none" where listed (Claude rejects it: enabled:false), or the on/off toggle.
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
 * How an OpenRouter model stops reasoning, or undefined when it cannot: effort "none" where its
 * catalog entry lists it (enabled:false for Claude, which rejects "none"), else enabled:false
 * where it has an on/off toggle. A model with mandatory reasoning has neither.
 */
/** Claude's "no thinking" through the Anthropic SDK. */
const THINKING_OFF = { thinking: { type: "disabled" } }

/** Whether an OpenRouter model can stop reasoning: "none" listed, or an on/off toggle. */
const canStopOnOpenRouter = (target: EffortTarget, listed: string[]) =>
  listed.includes("none") || (target.provider.models[target.model]?.reasoning_options ?? []).some((o) => o.type === "toggle")

function offOnOpenRouter(target: EffortTarget, listed: string[]): JsonObject | undefined {
  if (listed.includes("none")) return CLAUDE_ID.test(target.model) ? { enabled: false } : { effort: "none" }
  const toggle = (target.provider.models[target.model]?.reasoning_options ?? []).some((o) => o.type === "toggle")
  return toggle ? { enabled: false } : undefined
}

/** Levels the model accepts, lowest first; empty when it has no effort knob. */
export function supportedEfforts(target: EffortTarget): Effort[] {
  return schemeFor(target)?.levels ?? []
}

/** The provider's own setting for `level` ("thinkingLevel high", "thinkingBudget 8192"…). */
export function effortDetail(target: EffortTarget, level: Effort): string | undefined {
  const scheme = schemeFor(target)
  return scheme?.levels.includes(level) ? scheme.detail(level) : undefined
}

/**
 * The level actually sent. `off` is only ever an exact match: wanted off on a model that cannot
 * stop reasoning runs as its lowest level, and no reasoning level steps down to off (low on
 * deepseek-v4-pro, which lists none/high/xhigh, runs as high; high on a model with only an
 * on/off switch sends nothing). Any other level: the highest the model has at or below it,
 * else its lowest.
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

/** Provider options for `wanted`, or undefined (no level asked, or the model has no knob). */
export function effortOptions(target: EffortTarget, wanted: Effort | undefined): ProviderOptions | undefined {
  const level = effectiveEffort(target, wanted)
  return level ? schemeFor(target)!.options(level) : undefined
}

/** Claude Code's effort glyphs (○ ◐ ● ◉), shown next to the level; ⊘ for off. */
export const EFFORT_SYMBOL: Record<Effort, string> = { off: "⊘", low: "○", medium: "◐", high: "●", xhigh: "◉", max: "◉" }

/**
 * One step through `choices` (undefined = the provider's default, "auto"), wrapping around:
 * ←/→ in /effort, ctrl+t in the prompt. A value not in `choices` moves to its neighbour.
 */
export function stepEffort(current: Effort | undefined, choices: (Effort | undefined)[], dir: 1 | -1): Effort | undefined {
  if (choices.length === 0) return current
  let at = choices.indexOf(current)
  if (at < 0) {
    // A level the model lacks: start from where it would sit among the choices.
    const rank = current ? EFFORT_LEVELS.indexOf(current) : -1
    at = choices.findLastIndex((c) => (c ? EFFORT_LEVELS.indexOf(c) : -1) <= rank)
    if (dir < 0) at += 1
  }
  return choices[(at + dir + choices.length) % choices.length]
}

/** What config keeps per model: provider id, then model id (OpenRouter ids hold a `/`), then the level; "auto" = none. */
export type SavedEfforts = Record<string, Record<string, Effort | "auto">>
type EffortSettings = { effort?: unknown; efforts?: SavedEfforts }

/** The choices of a picker for `target`: auto, then the levels it takes. */
export const effortChoices = (target: EffortTarget): (Effort | undefined)[] => [undefined, ...supportedEfforts(target)]

/**
 * The level remembered for this model, never one it lacks: its own entry ("auto" = none), else
 * the older single `effort` setting when the model has exactly that level, else auto. A model
 * never inherits another model's level by stepping it down (02/12: "xhigh that runs as high").
 */
export function savedEffort(config: EffortSettings, target: EffortTarget): Effort | undefined {
  const own = config.efforts?.[target.provider.id]?.[target.model]
  if (own === "auto") return undefined
  const levels = supportedEfforts(target)
  if (isEffort(own)) return levels.includes(own) ? own : undefined
  return isEffort(config.effort) && levels.includes(config.effort) ? config.effort : undefined
}

/** Thrown for a level the model does not take; the message lists the ones it does. */
export class UnsupportedEffort extends Error {}

/**
 * The `efforts` patch that remembers `level` (undefined = auto) for this model, keeping every
 * other model's entry. Build it from the config read inside saveConfig's lock: the save replaces
 * `efforts` whole.
 */
export function withEffort(config: EffortSettings, target: EffortTarget, level: Effort | undefined): { efforts: SavedEfforts } {
  const levels = supportedEfforts(target)
  if (level && !levels.includes(level)) {
    throw new UnsupportedEffort(levels.length ? `${target.model} nhận: ${levels.join(", ")} (hoặc auto).` : `${target.model} không có mức effort.`)
  }
  const id = target.provider.id
  return { efforts: { ...config.efforts, [id]: { ...config.efforts?.[id], [target.model]: level ?? "auto" } } }
}

/** Deep-merges provider options (two levels: provider, then its keys; thinkingConfig merged too). */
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

/** Settings that keep a thinking model from spending the whole budget before answering. */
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

/** Output room added for a reasoning model that cannot be told to think less. */
export const THINKING_HEADROOM = 2_048
const REASONING_ID = /gpt-oss|deepseek-r1|\br1\b|qwq|qwen3|nemotron|thinking|reason/i

/** The model thinks before answering (catalog flag, else its id). */
const isReasoning = (target: EffortTarget) => target.provider.models[target.model]?.reasoning ?? REASONING_ID.test(target.model)

/** The model thinks before answering and lowThinking has no setting for it. */
export function needsHeadroom(target: EffortTarget) {
  if (lowThinking(target)) return false
  return isReasoning(target)
}

/** Effort names from lowest to highest, as models.dev and OpenRouter spell them. */
const EFFORT_ORDER = ["none", "minimal", "low", "medium", "high", "xhigh", "max"]

const lowest = (values: string[]) =>
  [...values].sort((a, b) => (EFFORT_ORDER.indexOf(a) + 1 || 99) - (EFFORT_ORDER.indexOf(b) + 1 || 99))[0]

/**
 * The effort names a model lists in the catalog (`reasoning_options`), lowest first and without
 * repeats. Sorted because the order is not promised: OpenRouter's own API lists them highest
 * first, and effectiveEffort steps down along this order. Names outside EFFORT_ORDER and
 * non-strings (opencode's schema allows null) are dropped.
 */
function catalogEfforts(info: CatalogModel | undefined): string[] {
  const values = (info?.reasoning_options ?? []).flatMap((o) => (o.type === "effort" && Array.isArray(o.values) ? o.values : []))
  const known = values.filter((v): v is string => typeof v === "string" && EFFORT_ORDER.includes(v))
  return [...new Set(known)].sort((a, b) => EFFORT_ORDER.indexOf(a) - EFFORT_ORDER.indexOf(b))
}

/**
 * Least reasoning a model takes, from its catalog `reasoning_options`: off when it can be turned
 * off, else its lowest effort. undefined: no setting known (send nothing).
 */
function leastReasoning(target: EffortTarget): ProviderOptions | undefined {
  const options = target.provider.models[target.model]?.reasoning_options ?? []
  const efforts = catalogEfforts(target.provider.models[target.model])
  const { npm } = sdkOf(target.provider, target.model)
  if (npm === "@ai-sdk/google") {
    // Effort levels mean thinkingLevel (Gemini 3 and later, the *-latest aliases): flash-lite's
    // lowest is minimal, 3.8-flash's is low. Gemini 2.5 lists a token budget: lowThinking.
    const level = lowest(efforts)
    return level ? { google: { thinkingConfig: { thinkingLevel: level, includeThoughts: false } } } : (lowThinking(target) as ProviderOptions | undefined)
  }
  if (npm === "@ai-sdk/anthropic" && isOpenRouterHost(sdkOf(target.provider, target.model).baseURL)) {
    // Claude on OpenRouter's Messages API: thinking off where the catalog says it can be, else the lowest effort.
    if (canStopOnOpenRouter(target, efforts)) return { anthropic: THINKING_OFF } as ProviderOptions
    const level = lowest(efforts)
    return level ? ({ anthropic: { effort: level } } as ProviderOptions) : undefined
  }
  if (npm === "@openrouter/ai-sdk-provider") {
    // OpenRouter: effort "none" or enabled:false turn reasoning off; `exclude` only hides it
    // from the response (still spent). A model with mandatory reasoning lists no "none".
    // Claude rejects "none" (OpenRouter's reasoning docs) even where the catalog lists it.
    if (efforts.includes("none")) return { openrouter: { reasoning: CLAUDE_ID.test(target.model) ? { enabled: false } : { effort: "none" } } }
    if (options.some((o) => o.type === "toggle")) return { openrouter: { reasoning: { enabled: false } } }
    const level = lowest(efforts)
    return level ? { openrouter: { reasoning: { effort: level } } } : undefined
  }
  return lowThinking(target) as ProviderOptions | undefined
}

/** An Anthropic model on OpenRouter (`anthropic/…`, or a `~anthropic/…-latest` alias). */
const CLAUDE_ID = /^~?anthropic\//

/**
 * The auto-mode classifier's settings: thinking as little as the model allows, and whether to
 * add THINKING_HEADROOM. OpenRouter takes its catalog's least reasoning (lowThinking has no
 * OpenRouter branch, so the classifier ran at the model's default: high on deepseek and grok),
 * with headroom whenever the model reasons, since some ignore the off switch. Every other
 * provider keeps lowThinking, the setting the classifier's recall was measured with.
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
 * A side request's settings (session title, web_fetch's page reader): the least reasoning the
 * model takes, and room for reasoning on top of the answer's own budget. On 30/10 the title of
 * openrouter nvidia/nemotron-3.5-lightning:free came back empty: its reasoning took all 256
 * tokens (finish "length"). maxOutputTokens is a cap, not a charge, so a reasoning model always
 * gets the headroom: some models ignore the "off" switch, and Gemini's minimal still may think.
 */
export function sideRequest(target: EffortTarget, maxOutputTokens: number): { providerOptions?: ProviderOptions; maxOutputTokens: number } {
  const providerOptions = isReasoning(target) ? leastReasoning(target) : undefined
  return { ...(providerOptions ? { providerOptions } : {}), maxOutputTokens: maxOutputTokens + (isReasoning(target) ? THINKING_HEADROOM : 0) }
}
