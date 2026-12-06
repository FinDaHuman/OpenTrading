import { expect, test } from "bun:test"
import { generateText } from "ai"
import type { CatalogProvider } from "../src/core/catalog"
import { effectiveEffort, effortChoices, effortDetail, effortOptions, mergeProviderOptions, savedEffort, stepEffort, supportedEfforts, UnsupportedEffort, withEffort, type Effort } from "../src/core/effort"
import { AgentFrontmatter } from "../src/core/agents/schema"
import { subagentEffort } from "../src/core/subagents/manager"
import { thoughtOptions } from "../src/core/agent"
import { languageModel, setOpenRouterMessages } from "../src/core/providers"

const target = (npm: string, model: string, extra: { reasoning?: boolean; api?: string } = {}) => ({
  provider: {
    id: npm.split("/")[1] ?? "p",
    name: "P",
    env: [],
    npm,
    ...(extra.api ? { api: extra.api } : {}),
    models: { [model]: { id: model, name: model, reasoning: extra.reasoning ?? true } },
  } as unknown as CatalogProvider,
  model,
})

test("gemini 3: thinkingLevel; Pro lacks medium so it steps down to low", () => {
  expect(effortOptions(target("@ai-sdk/google", "gemini-3.1-flash-lite"), "medium")).toEqual({ google: { thinkingConfig: { thinkingLevel: "medium" } } })
  expect(effectiveEffort(target("@ai-sdk/google", "gemini-3.1-flash-lite"), "max")).toBe("high")
  expect(effectiveEffort(target("@ai-sdk/google", "gemini-3-pro-preview"), "medium")).toBe("low")
  expect(effectiveEffort(target("@ai-sdk/google", "gemini-3-pro-preview"), "xhigh")).toBe("high")
})

test("gemini 2.5: a thinking budget; Flash tops out below Pro", () => {
  expect(effortOptions(target("@ai-sdk/google", "gemini-2.5-flash"), "high")).toEqual({ google: { thinkingConfig: { thinkingBudget: 8192 } } })
  expect(effectiveEffort(target("@ai-sdk/google", "gemini-2.5-flash"), "max")).toBe("xhigh")
  expect(effectiveEffort(target("@ai-sdk/google", "gemini-2.5-pro"), "max")).toBe("max")
})

test("anthropic: above high only on always-thinking models; older models have no knob", () => {
  expect(effortOptions(target("@ai-sdk/anthropic", "claude-opus-5-5"), "max")).toEqual({ anthropic: { effort: "max" } })
  expect(effectiveEffort(target("@ai-sdk/anthropic", "claude-fable-5-1"), "xhigh")).toBe("xhigh")
  // Thinking is not always on for these, and the harness never turns it on: capped at high.
  expect(effectiveEffort(target("@ai-sdk/anthropic", "claude-opus-5"), "max")).toBe("high")
  expect(effectiveEffort(target("@ai-sdk/anthropic", "claude-opus-4-6"), "xhigh")).toBe("high")
  expect(effectiveEffort(target("@ai-sdk/anthropic", "claude-opus-4-5"), "max")).toBe("high")
  expect(supportedEfforts(target("@ai-sdk/anthropic", "claude-sonnet-4-5"))).toEqual([])
})

test("effortDetail names what the provider receives, only for levels the model takes", () => {
  expect(effortDetail(target("@ai-sdk/google", "gemini-3.1-flash"), "high")).toBe("thinkingLevel high")
  expect(effortDetail(target("@ai-sdk/google", "gemini-3.1-pro"), "medium")).toBeUndefined()
  expect(effortDetail(target("@ai-sdk/google", "gemini-2.5-flash"), "high")).toBe("thinkingBudget 8192")
  expect(effortDetail(target("@ai-sdk/anthropic", "claude-opus-5-5"), "max")).toBe("effort max")
  expect(effortDetail(target("@ai-sdk/openai", "gpt-5-mini"), "low")).toBe("reasoningEffort low")
  expect(effortDetail(target("@ai-sdk/groq", "llama-4"), "low")).toBeUndefined()
})

test("openai: reasoningEffort on the official endpoint only", () => {
  expect(effortOptions(target("@ai-sdk/openai", "gpt-5-mini"), "xhigh")).toEqual({ openai: { reasoningEffort: "high" } })
  expect(effectiveEffort(target("@ai-sdk/openai", "gpt-5.2"), "max")).toBe("xhigh")
  expect(effortOptions(target("@ai-sdk/openai", "gpt-5-mini", { api: "https://gateway.example/v1" }), "high")).toBeUndefined()
  expect(effortOptions(target("@ai-sdk/openai", "gpt-4o"), "high")).toBeUndefined()
})

test("no level, a non-reasoning model or an unknown provider: nothing is sent", () => {
  expect(effortOptions(target("@ai-sdk/google", "gemini-3.1-flash-lite"), undefined)).toBeUndefined()
  expect(effortOptions(target("@ai-sdk/google", "gemini-3.1-flash-lite", { reasoning: false }), "high")).toBeUndefined()
  expect(effortOptions(target("@ai-sdk/openai-compatible", "qwen3"), "high")).toBeUndefined()
  expect(effortOptions(target("@ai-sdk/groq", "openai/gpt-oss-120b"), "max")).toEqual({ groq: { reasoningEffort: "high" } })
})

test("merging keeps Gemini's includeThoughts next to the level", () => {
  const t = target("@ai-sdk/google", "gemini-3.1-flash-lite")
  expect(mergeProviderOptions(thoughtOptions(t), effortOptions(t, "low"))).toEqual({ google: { thinkingConfig: { includeThoughts: true, thinkingLevel: "low" } } })
  expect(mergeProviderOptions(undefined, undefined)).toBeUndefined()
})

test("the subagent's effort: call or type, then subagents.effort, then the level saved for its own model; junk is ignored", () => {
  const gpt = target("@ai-sdk/openai", "gpt-5.5")
  expect(subagentEffort({ effort: "high" }, { effort: "low", subagents: { effort: "medium" } }, gpt)).toBe("high")
  expect(subagentEffort({}, { effort: "low", subagents: { effort: "medium" } }, gpt)).toBe("medium")
  expect(subagentEffort({}, { efforts: { openai: { "gpt-5.5": "xhigh" } } }, gpt)).toBe("xhigh")
  // The older single effort only where the model has exactly that level.
  expect(subagentEffort({}, { effort: "low" }, gpt)).toBe("low")
  expect(subagentEffort({}, { effort: "max" }, gpt)).toBeUndefined()
  expect(subagentEffort({}, { effort: "low" })).toBeUndefined()
  expect(subagentEffort({ effort: "ultra" }, { effort: "bogus" as Effort }, gpt)).toBeUndefined()
})

test("savedEffort: each model's own level, an explicit auto, the older effort only on an exact match", () => {
  const gpt = target("@ai-sdk/openai", "gpt-5.5")
  const or = orTarget("nvidia/nemotron-3-ultra-550b-a55b:free", [{ type: "effort", values: ["none", "medium", "high"] }])
  const efforts = { openai: { "gpt-5.5": "xhigh" as const }, openrouter: { "nvidia/nemotron-3-ultra-550b-a55b:free": "medium" as const } }
  expect(savedEffort({ efforts }, gpt)).toBe("xhigh")
  expect(savedEffort({ efforts }, or)).toBe("medium")
  // xhigh saved for gpt-5.5 never reaches nemotron as high.
  expect(savedEffort({ efforts: { openai: { "gpt-5.5": "xhigh" } } }, or)).toBeUndefined()
  expect(savedEffort({ effort: "xhigh" }, or)).toBeUndefined()
  expect(savedEffort({ effort: "high" }, or)).toBe("high")
  // An explicit auto wins over the older single effort.
  expect(savedEffort({ effort: "high", efforts: { openrouter: { "nvidia/nemotron-3-ultra-550b-a55b:free": "auto" } } }, or)).toBeUndefined()
  // A hand-edited level the model lacks is not used.
  expect(savedEffort({ efforts: { openrouter: { "nvidia/nemotron-3-ultra-550b-a55b:free": "max" } } }, or)).toBeUndefined()
})

test("withEffort keeps every other model's level and refuses one the model lacks", () => {
  const gpt = target("@ai-sdk/openai", "gpt-5.5")
  const or = orTarget("nvidia/nemotron-3-ultra-550b-a55b:free", [{ type: "effort", values: ["none", "medium", "high"] }])
  const before = { efforts: { openai: { "gpt-5.5": "xhigh" as const }, openrouter: { "x/y": "low" as const } } }
  expect(withEffort(before, or, "high")).toEqual({ efforts: { openai: { "gpt-5.5": "xhigh" }, openrouter: { "x/y": "low", "nvidia/nemotron-3-ultra-550b-a55b:free": "high" } } })
  expect(withEffort(before, gpt, undefined).efforts.openai).toEqual({ "gpt-5.5": "auto" })
  expect(() => withEffort(before, or, "xhigh")).toThrow(UnsupportedEffort)
  expect(() => withEffort(before, or, "xhigh")).toThrow("off, medium, high")
  expect(effortChoices(or)).toEqual([undefined, "off", "medium", "high"])
})

test("agent frontmatter takes effort and rejects unknown levels", () => {
  expect(AgentFrontmatter.safeParse({ name: "a", description: "d", effort: "xhigh" }).success).toBe(true)
  expect(AgentFrontmatter.safeParse({ name: "a", description: "d", effort: "ultra" }).success).toBe(false)
})

test("/effort and ctrl+t step through the choices, wrapping; a level the model lacks moves to its neighbour", () => {
  const choices: (Effort | undefined)[] = [undefined, "low", "medium", "high"]
  const seen: (Effort | undefined)[] = []
  let e: Effort | undefined
  for (let i = 0; i < 5; i++) seen.push((e = stepEffort(e, choices, 1)))
  expect(seen).toEqual(["low", "medium", "high", undefined, "low"])
  expect(stepEffort(undefined, choices, -1)).toBe("high")
  // xhigh on a model that stops at high: up wraps to auto, down lands on high.
  expect(stepEffort("xhigh", choices, 1)).toBeUndefined()
  expect(stepEffort("xhigh", choices, -1)).toBe("high")
  expect(stepEffort("medium", [], 1)).toBe("medium")
})

/** The options reach the wire in each SDK's own field (no network: the request is captured). */
async function wire(npm: string, model: string, level: Effort) {
  const realFetch = globalThis.fetch
  let sent: Record<string, unknown> = {}
  globalThis.fetch = (async (_url: unknown, init?: RequestInit) => {
    sent = JSON.parse(String(init?.body))
    throw new Error("captured")
  }) as unknown as typeof fetch
  try {
    const t = target(npm, model)
    await generateText({ model: languageModel(t.provider, model, "x"), prompt: "hi", maxRetries: 0, providerOptions: effortOptions(t, level) }).catch(() => {})
  } finally {
    globalThis.fetch = realFetch
  }
  return sent
}

test("wire: Gemini thinkingConfig, Anthropic effort, OpenAI and Groq reasoning effort", async () => {
  const gemini = (await wire("@ai-sdk/google", "gemini-3.1-flash-lite", "medium")) as { generationConfig: { thinkingConfig: unknown } }
  expect(gemini.generationConfig.thinkingConfig).toMatchObject({ thinkingLevel: "medium" })
  expect(JSON.stringify(await wire("@ai-sdk/anthropic", "claude-opus-5-5", "xhigh"))).toContain('"effort":"xhigh"')
  expect(JSON.stringify(await wire("@ai-sdk/openai", "gpt-5-mini", "low"))).toMatch(/"(reasoning_effort|effort)":"low"/)
  expect((await wire("@ai-sdk/groq", "openai/gpt-oss-120b", "medium")).reasoning_effort).toBe("medium")
})

// --- Side requests (title, web_fetch's page reader): least reasoning plus room for it ---

const withOptions = (npm: string, model: string, reasoning_options: unknown[] | undefined, reasoning = true) => {
  const t = target(npm, model, { reasoning })
  const info = t.provider.models[model] as unknown as Record<string, unknown>
  if (reasoning_options) info.reasoning_options = reasoning_options
  return t
}

test("sideRequest: OpenRouter reasoning is turned off when the model allows it, else its lowest effort", async () => {
  const { sideRequest, THINKING_HEADROOM } = await import("../src/core/effort")
  const or = "@openrouter/ai-sdk-provider"
  // nvidia/nemotron-3.5-lightning:free (30/10: reasoning took all 256 title tokens).
  expect(sideRequest(withOptions(or, "nvidia/nemotron-3.5-lightning:free", [{ type: "toggle" }]), 256)).toEqual({
    providerOptions: { openrouter: { reasoning: { enabled: false } } },
    maxOutputTokens: 256 + THINKING_HEADROOM,
  })
  // thinkingmachines/inkling-small:free lists "none".
  const inkling = [{ type: "effort", values: ["none", "minimal", "low", "medium", "high", "max"] }]
  expect(sideRequest(withOptions(or, "thinkingmachines/inkling-small:free", inkling), 256).providerOptions).toEqual({ openrouter: { reasoning: { effort: "none" } } })
  // Mandatory reasoning (no "none", no toggle): the lowest level it lists.
  const mandatory = [{ type: "effort", values: ["high", "medium"] }]
  expect(sideRequest(withOptions(or, "x/thinker", mandatory), 256).providerOptions).toEqual({ openrouter: { reasoning: { effort: "medium" } } })
  // openrouter/free lists nothing: no setting, but the headroom.
  expect(sideRequest(withOptions(or, "openrouter/free", []), 256)).toEqual({ maxOutputTokens: 256 + THINKING_HEADROOM })
})

test("sideRequest: Gemini 3 takes its lowest catalog level (flash-lite minimal), 2.5 keeps a zero budget", async () => {
  const { sideRequest, THINKING_HEADROOM } = await import("../src/core/effort")
  const g = "@ai-sdk/google"
  expect(sideRequest(withOptions(g, "gemini-3.1-flash-lite", [{ type: "effort", values: ["minimal", "low", "medium", "high"] }]), 2000)).toEqual({
    providerOptions: { google: { thinkingConfig: { thinkingLevel: "minimal", includeThoughts: false } } },
    maxOutputTokens: 2000 + THINKING_HEADROOM,
  })
  expect(sideRequest(withOptions(g, "gemini-3.8-flash", [{ type: "effort", values: ["low", "medium", "high"] }]), 256).providerOptions).toEqual({
    google: { thinkingConfig: { thinkingLevel: "low", includeThoughts: false } },
  })
  expect(sideRequest(withOptions(g, "gemini-2.5-flash-lite", [{ type: "toggle" }, { type: "budget_tokens", min: 512, max: 24576 }]), 256).providerOptions).toEqual({
    google: { thinkingConfig: { thinkingBudget: 0, includeThoughts: false } },
  })
})

test("sideRequest: a model that does not reason is sent as before", async () => {
  const { sideRequest } = await import("../src/core/effort")
  expect(sideRequest(withOptions("@ai-sdk/groq", "llama-x", undefined, false), 256)).toEqual({ maxOutputTokens: 256 })
})

test("needsHeadroom: an 'r1' id counts as reasoning (the regex once held backspace bytes, not \\b)", async () => {
  const { needsHeadroom } = await import("../src/core/effort")
  const plain = (model: string) => ({ provider: { id: "p", name: "P", env: [], npm: "@ai-sdk/openai-compatible", models: {} } as unknown as CatalogProvider, model })
  expect(needsHeadroom(plain("deepseek/r1"))).toBe(true)
  expect(needsHeadroom(plain("vendor/r1-distill"))).toBe(true)
  expect(needsHeadroom(plain("carrier1"))).toBe(false)
})

test("wire: OpenRouter sends the side request's reasoning setting in the body", async () => {
  const { sideRequest } = await import("../src/core/effort")
  const realFetch = globalThis.fetch
  let sent: Record<string, unknown> = {}
  globalThis.fetch = (async (_url: unknown, init?: RequestInit) => {
    sent = JSON.parse(String(init?.body))
    throw new Error("captured")
  }) as unknown as typeof fetch
  try {
    const t = withOptions("@openrouter/ai-sdk-provider", "nvidia/nemotron-3.5-lightning:free", [{ type: "toggle" }])
    const side = sideRequest(t, 256)
    await generateText({ model: languageModel(t.provider, t.model, "x"), prompt: "hi", maxRetries: 0, ...side } as never).catch(() => {})
  } finally {
    globalThis.fetch = realFetch
  }
  expect(sent.reasoning).toEqual({ enabled: false })
  expect(sent.max_tokens).toBe(256 + 2048)
})

test("sideRequest: any Google model with effort levels gets its lowest thinkingLevel (gemini-4, *-latest)", async () => {
  const { sideRequest } = await import("../src/core/effort")
  expect(sideRequest(withOptions("@ai-sdk/google", "gemini-4-argon", [{ type: "effort", values: ["low", "medium", "high"] }]), 256).providerOptions).toEqual({
    google: { thinkingConfig: { thinkingLevel: "low", includeThoughts: false } },
  })
})

// --- OpenRouter: the levels each model lists in the catalog ---

const OR = "@openrouter/ai-sdk-provider"
const efforts = (...values: unknown[]) => [{ type: "effort", values }]

test("openrouter: levels come from the catalog, lowest first; none becomes off, minimal is dropped", () => {
  // anthropic/claude-sonnet-4.6 lists none and max but no xhigh.
  const sonnet = withOptions(OR, "anthropic/claude-sonnet-4.6", efforts("none", "low", "medium", "high", "max"))
  expect(supportedEfforts(sonnet)).toEqual(["off", "low", "medium", "high", "max"])
  expect(effectiveEffort(sonnet, "xhigh")).toBe("high")
  // Claude goes through OpenRouter's Messages API: the same levels, sent the Anthropic way.
  expect(effortOptions(sonnet, "max")).toEqual({ anthropic: { effort: "max" } })
  expect(effortDetail(sonnet, "high")).toBe("effort high")
  // With openrouter.messagesApi false, Chat Completions as before.
  setOpenRouterMessages(false)
  try {
    expect(supportedEfforts(sonnet)).toEqual(["off", "low", "medium", "high", "max"])
    expect(effortOptions(sonnet, "max")).toEqual({ openrouter: { reasoning: { effort: "max" } } })
    expect(effortDetail(sonnet, "high")).toBe("reasoning.effort high")
  } finally {
    setOpenRouterMessages(true)
  }
  // OpenRouter's own API lists levels highest first: the order must not matter.
  const reversed = withOptions(OR, "x-ai/grok-4.7", efforts("xhigh", "high", "medium", "low"))
  expect(supportedEfforts(reversed)).toEqual(["low", "medium", "high", "xhigh"])
  expect(effectiveEffort(reversed, "max")).toBe("xhigh")
  expect(effectiveEffort(reversed, "medium")).toBe("medium")
})

test("openrouter: a gap steps down to the level below; unknown names and nulls are dropped", () => {
  // z-ai/glm-5.3: low/high/max.
  const glm = withOptions(OR, "z-ai/glm-5.3", efforts("low", "high", "max", null, "turbo", "high"))
  expect(supportedEfforts(glm)).toEqual(["low", "high", "max"])
  expect(effectiveEffort(glm, "medium")).toBe("low")
  expect(effectiveEffort(glm, "xhigh")).toBe("high")
  // deepseek/deepseek-v4-pro: none/high/xhigh — low is below every level it has, so its lowest.
  expect(effectiveEffort(withOptions(OR, "deepseek/deepseek-v4-pro", efforts("none", "high", "xhigh")), "low")).toBe("high")
})

test("openrouter: no effort list means no levels; an on/off toggle (or none alone) gives off only", () => {
  expect(supportedEfforts(withOptions(OR, "nvidia/nemotron-3.5-lightning:free", [{ type: "toggle" }]))).toEqual(["off"])
  expect(supportedEfforts(withOptions(OR, "deepseek/deepseek-r1-0528", []))).toEqual([])
  expect(supportedEfforts(withOptions(OR, "x/budget", [{ type: "budget_tokens", min: 1024, max: 32000 }]))).toEqual([])
  expect(supportedEfforts(withOptions(OR, "x/none-only", efforts("none", "minimal")))).toEqual(["off"])
  expect(effortOptions(withOptions(OR, "qwen/qwen3-coder", undefined, false), "high")).toBeUndefined()
  expect(effortOptions(withOptions(OR, "x/no-options", undefined), "high")).toBeUndefined()
})

test("openrouter: a gateway that reuses the SDK (standardcompute) gets no effort", () => {
  const gateway = withOptions(OR, "anthropic/claude-sonnet-4.6", efforts("low", "medium", "high"))
  ;(gateway.provider as unknown as { api: string }).api = "https://api.stdcmpt.com/v1"
  expect(supportedEfforts(gateway)).toEqual([])
  const own = withOptions(OR, "anthropic/claude-sonnet-4.6", efforts("low", "medium", "high"))
  ;(own.provider as unknown as { api: string }).api = "https://openrouter.ai/api/v1"
  expect(supportedEfforts(own)).toEqual(["low", "medium", "high"])
})

test("wire: OpenRouter sends reasoning.effort, max included and stepped down where missing", async () => {
  const capture = async (t: ReturnType<typeof withOptions>, level: Effort) => {
    const realFetch = globalThis.fetch
    let sent: Record<string, unknown> = {}
    globalThis.fetch = (async (_url: unknown, init?: RequestInit) => {
      sent = JSON.parse(String(init?.body))
      throw new Error("captured")
    }) as unknown as typeof fetch
    try {
      await generateText({ model: languageModel(t.provider, t.model, "x"), prompt: "hi", maxRetries: 0, providerOptions: effortOptions(t, level) } as never).catch(() => {})
    } finally {
      globalThis.fetch = realFetch
    }
    return sent
  }
  // Claude: OpenRouter's Messages API, effort in output_config.
  const opus = withOptions(OR, "anthropic/claude-opus-5.5", efforts("low", "medium", "high", "xhigh", "max"))
  expect((await capture(opus, "max")).output_config).toEqual({ effort: "max" })
  // Chat Completions (messagesApi false): max is outside the provider's TS type but reaches the body (its options are spread raw).
  setOpenRouterMessages(false)
  try {
    expect((await capture(opus, "max")).reasoning).toEqual({ effort: "max" })
  } finally {
    setOpenRouterMessages(true)
  }
  expect((await capture(withOptions(OR, "openai/gpt-oss-120b", efforts("low", "medium", "high")), "xhigh")).reasoning).toEqual({ effort: "high" })
})

// --- off: reasoning off where the model allows it, else its lowest level ---

test("off per provider: what is sent, and where it runs as the lowest level", () => {
  // OpenRouter: none where listed, enabled:false for Claude and for an on/off toggle.
  expect(effortOptions(withOptions(OR, "openai/gpt-5.5", efforts("none", "low", "medium", "high", "xhigh")), "off")).toEqual({ openrouter: { reasoning: { effort: "none" } } })
  // Claude on the Messages API turns thinking off; on Chat Completions enabled:false (it rejects "none").
  const claude = withOptions(OR, "anthropic/claude-sonnet-4.6", efforts("none", "low", "medium", "high", "max"))
  expect(effortOptions(claude, "off")).toEqual({ anthropic: { thinking: { type: "disabled" } } })
  setOpenRouterMessages(false)
  try {
    expect(effortOptions(claude, "off")).toEqual({ openrouter: { reasoning: { enabled: false } } })
  } finally {
    setOpenRouterMessages(true)
  }
  expect(effortOptions(withOptions(OR, "nvidia/nemotron-3.5-lightning:free", [{ type: "toggle" }]), "off")).toEqual({ openrouter: { reasoning: { enabled: false } } })
  // Gemini 2.5 Flash: a zero budget; Pro and Gemini 3 cannot stop thinking.
  expect(effortOptions(target("@ai-sdk/google", "gemini-2.5-flash"), "off")).toEqual({ google: { thinkingConfig: { thinkingBudget: 0 } } })
  expect(effectiveEffort(target("@ai-sdk/google", "gemini-2.5-pro"), "off")).toBe("low")
  expect(effectiveEffort(target("@ai-sdk/google", "gemini-3.1-flash-lite"), "off")).toBe("low")
  // OpenAI gpt-5.2+: none; gpt-5 and the o-series: low.
  expect(effortOptions(target("@ai-sdk/openai", "gpt-5.5"), "off")).toEqual({ openai: { reasoningEffort: "none" } })
  expect(effectiveEffort(target("@ai-sdk/openai", "gpt-5-mini"), "off")).toBe("low")
  expect(effectiveEffort(target("@ai-sdk/openai", "gpt-5.5-pro"), "off")).toBe("low")
  // Claude without always-on thinking: off sends nothing; always-on models run it as low.
  expect(effectiveEffort(target("@ai-sdk/anthropic", "claude-opus-4-6"), "off")).toBe("off")
  expect(effortOptions(target("@ai-sdk/anthropic", "claude-opus-4-6"), "off")).toBeUndefined()
  expect(effortDetail(target("@ai-sdk/anthropic", "claude-opus-4-6"), "off")).toBe("không bật thinking")
  expect(effortOptions(target("@ai-sdk/anthropic", "claude-opus-5-5"), "off")).toEqual({ anthropic: { effort: "low" } })
  // Groq gpt-oss and OpenRouter grok-4.7 must reason.
  expect(effectiveEffort(target("@ai-sdk/groq", "openai/gpt-oss-120b"), "off")).toBe("low")
  expect(effectiveEffort(withOptions(OR, "x-ai/grok-4.7", efforts("xhigh", "high", "medium", "low")), "off")).toBe("low")
})

test("off is only an exact match: no reasoning level steps down to it", () => {
  // deepseek/deepseek-v4-pro (none/high/xhigh): low and medium run as high, not off.
  const deepseek = withOptions(OR, "deepseek/deepseek-v4-pro", efforts("none", "high", "xhigh"))
  expect(supportedEfforts(deepseek)).toEqual(["off", "high", "xhigh"])
  expect(effectiveEffort(deepseek, "low")).toBe("high")
  expect(effectiveEffort(deepseek, "medium")).toBe("high")
  expect(effectiveEffort(deepseek, "off")).toBe("off")
  // A Gemini image model (none/minimal/high): medium runs as high.
  expect(effectiveEffort(withOptions(OR, "google/gemini-3.1-flash-image", efforts("high", "minimal", "none")), "medium")).toBe("high")
  // Only an on/off switch: a reasoning level sends nothing (the model's default), off turns it off.
  const toggle = withOptions(OR, "nvidia/nemotron-3.5-lightning:free", [{ type: "toggle" }])
  expect(effectiveEffort(toggle, "high")).toBeUndefined()
  expect(effortOptions(toggle, "high")).toBeUndefined()
  expect(effectiveEffort(toggle, "off")).toBe("off")
  // Gemini 2.5 Flash: low stays low.
  expect(effectiveEffort(target("@ai-sdk/google", "gemini-2.5-flash"), "low")).toBe("low")
})

test("off steps like any level and is a valid frontmatter effort", () => {
  const choices: (Effort | undefined)[] = [undefined, "off", "low", "medium"]
  expect(stepEffort(undefined, choices, 1)).toBe("off")
  expect(stepEffort("off", choices, 1)).toBe("low")
  expect(stepEffort("off", choices, -1)).toBeUndefined()
  // off on a model without it: up goes to its lowest level, down to auto.
  expect(stepEffort("off", [undefined, "low", "high"], 1)).toBe("low")
  expect(stepEffort("off", [undefined, "low", "high"], -1)).toBeUndefined()
  expect(AgentFrontmatter.safeParse({ name: "a", description: "d", effort: "off" }).success).toBe(true)
  expect(subagentEffort({}, { effort: "off" }, target("@ai-sdk/openai", "gpt-5.5"))).toBe("off")
})

test("wire: off reaches each SDK's own field", async () => {
  const gemini = (await wire("@ai-sdk/google", "gemini-2.5-flash", "off")) as { generationConfig: { thinkingConfig: unknown } }
  expect(gemini.generationConfig.thinkingConfig).toMatchObject({ thinkingBudget: 0 })
  expect(JSON.stringify(await wire("@ai-sdk/openai", "gpt-5.5", "off"))).toMatch(/"(reasoning_effort|effort)":"none"/)
  expect(JSON.stringify(await wire("@ai-sdk/anthropic", "claude-opus-4-6", "off"))).not.toContain("effort")
})

/** An openrouter.ai model with these catalog reasoning options, under provider id "openrouter". */
function orTarget(model: string, reasoning_options: unknown[]) {
  const t = withOptions("@openrouter/ai-sdk-provider", model, reasoning_options)
  ;(t.provider as { id: string }).id = "openrouter"
  return t
}

test("deskEffortLevels: the levels of the desk agents' model (desk.model > subagents.model > session); unknown when picked at run time", async () => {
  const { deskEffortLevels } = await import("../src/core/desk/settings")
  const groq = target("@ai-sdk/groq", "openai/gpt-oss-120b").provider
  const openai = target("@ai-sdk/openai", "gpt-5.5").provider
  const catalog = { groq, openai }
  expect(deskEffortLevels({ provider: "groq", model: "openai/gpt-oss-120b" }, catalog)).toEqual(["low", "medium", "high"])
  expect(deskEffortLevels({ provider: "groq", model: "openai/gpt-oss-120b", subagents: { provider: "openai", model: "gpt-5.5" } }, catalog)).toEqual(supportedEfforts({ provider: openai, model: "gpt-5.5" }))
  expect(deskEffortLevels({ provider: "openai", model: "gpt-5.5", desk: { provider: "groq", model: "openai/gpt-oss-120b" } }, catalog)).toEqual(["low", "medium", "high"])
  expect(deskEffortLevels({ provider: "groq", model: "x", subagents: { model: "auto" } }, catalog)).toBeUndefined()
  expect(deskEffortLevels({ provider: "nope", model: "x" }, catalog)).toBeUndefined()
})
