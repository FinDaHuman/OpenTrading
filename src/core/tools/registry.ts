import { validateAuthoritativeInput, type FinancePolicyState, type FinanceAuditOrigin } from "../finance-policy"
import { dynamicTool, jsonSchema, tool, type ModelMessage, type ToolSet } from "ai"
import type { JSONSchema7 } from "@ai-sdk/provider"
import { z } from "zod"
import type { Workspace } from "../fs/workspace"
import type { PermissionGate } from "../permission"
import type { PromptProfile } from "../prompt/assemble"
import { sanitizeSchema, type SchemaFlavor } from "../mcp/schema"
import type { AgentOrigin, ToolDef, ToolResult } from "./types"
import { notLoadedYet, referencedTools } from "./native-deferral"
import { RwLock, runTool } from "./wrap"
import { LoopGuard } from "./loop-guard"

type Listener = () => void

/**
 * OpenAI, Gemini and Anthropic all reject requests with more than 128 tool definitions
 * (OpenAI answers 400). Tool choice degrades long before that, so this is a hard ceiling,
 * not a target.
 */
export const MAX_TOOLS_PER_REQUEST = 128

/** Images bigger than this, or beyond this many per result, are replaced by a placeholder. */
const MAX_IMAGE_BASE64 = 5 * 1024 * 1024 * (4 / 3)
const MAX_IMAGES_PER_RESULT = 4

export interface ToolSetOptions {
  financeState?: FinancePolicyState
  groundedFinancial?: boolean
  /** Schema dialect of the target provider. */
  flavor?: SchemaFlavor
  /** Whether the target model can see images in tool results. */
  images?: boolean
  maxTools?: number
  /**
   * Tool search: leave `deferrable` tools out of the model-visible set (unless in `loaded`)
   * but still declare them, so they run when called and can be activated per step.
   */
  defer?: boolean | "default"
  /**
   * Deferred tools the model already loaded (tool_search, load_skill, or a direct call), in the
   * order they were loaded: they follow the visible tools in that order, so loading one appends
   * to the request's tool list instead of shifting it (prompt cache).
   */
  loaded?: ReadonlySet<string>
  /**
   * Native deferral (Anthropic `defer_loading`, with `defer`): the deferred tools are declared with
   * `defer_loading: true` and sent on every request, loaded or not, so loading one never changes the
   * request's tool list. A `tool_reference` in the tool_search result loads it (tools/native-deferral.ts).
   * `loaded` then holds only what is declared in full: the mode's tools, preloads, tools carried
   * through a compaction.
   */
  native?: boolean
}

export interface BuiltToolSet {
  /** Declared tools. With `defer`, every tool; otherwise only the visible ones. */
  tools: ToolSet
  /** Model-visible names, in priority order. */
  names: string[]
  /** Deferred tools not loaded yet: declared, not shown to the model. */
  deferred: string[]
  /**
   * Every tool this request's policy defers, loaded or not: what <tool_hoan> lists, so the
   * system prompt does not change when the model loads one.
   */
  deferrable: string[]
  /** Whether tool search is on for this request (`defer`); "default": only `deferByDefault` tools. */
  deferring: boolean | "default"
  /** Tools left out because of `maxTools`, per source. */
  hidden: { source: string; count: number }[]
  /** Rough token cost of the visible definitions (name + description + schema, chars / 4). */
  tokens: number
  /** `deferred` is declared with `defer_loading` and sent on every request (ToolSetOptions.native). */
  native: boolean
}

const imageNote = (mediaType: string, why: string) => `[image ${mediaType} — ${why}]`

/** What the model receives for a tool result: text, plus images only when it can see them. */
export function modelOutput(result: ToolResult, images: boolean) {
  const list = result.images ?? []
  const sendable = images ? list.filter((i) => i.data.length <= MAX_IMAGE_BASE64).slice(0, MAX_IMAGES_PER_RESULT) : []
  const notes = list
    .filter((i) => !sendable.includes(i))
    .map((i) => imageNote(i.mediaType, images ? "too large or too many images, not sent to the model" : "this model cannot view images"))
  const text = [result.output, ...notes, ...(result.provenance ? [`[${result.provenance}]`] : [])].filter(Boolean).join("\n")
  if (sendable.length === 0) return { type: "text" as const, value: text }
  return {
    type: "content" as const,
    value: [
      { type: "text" as const, text },
      ...sendable.map((i) => ({ type: "file" as const, mediaType: i.mediaType, data: { type: "data" as const, data: i.data } })),
    ],
  }
}

/** Every tool the model can call: native ones plus whatever MCP servers expose. */
export class ToolRegistry {
  private tools = new Map<string, ToolDef>()
  private listeners = new Set<Listener>()
  /** Sanitized schemas per tool definition and flavor; a re-registered tool is a new key. */
  private schemas = new WeakMap<ToolDef, Map<SchemaFlavor, JSONSchema7>>()
  readonly lock: RwLock
  /** The subagent this registry belongs to; its tool calls carry it (approval prompts). */
  readonly origin?: AgentOrigin
  /** Last "tools hidden by the limit" state the user was told about. */
  lastHiddenNotice = ""
  /** Asks the user before tools with side effects run; unset = run everything (tests). */
  gate?: PermissionGate
  /** Folders the file tools work in; its description reaches the model as `<quyen_tep>`. */
  workspace?: Workspace
  /** The prompt profile of the main turn now running (agent.ts); subagents it starts run with it (#328). */
  turnProfile?: PromptProfile

  constructor(opts: { lock?: RwLock; origin?: AgentOrigin } = {}) {
    // A subagent shares its parent's lock, so its writes exclude the parent's and siblings'.
    this.lock = opts.lock ?? new RwLock()
    this.origin = opts.origin
  }

  register(def: ToolDef) {
    this.tools.set(def.name, def)
    this.emit()
  }

  /** Remove every tool whose name starts with `prefix` (e.g. all tools of one MCP server). */
  unregister(prefix: string) {
    let changed = false
    for (const name of [...this.tools.keys()]) {
      if (name.startsWith(prefix)) changed = this.tools.delete(name) || changed
    }
    if (changed) this.emit()
  }

  /** Remove every tool registered with this `source` (e.g. "memory:notebook" when memory is switched). */
  unregisterSource(source: string) {
    let changed = false
    for (const [name, def] of [...this.tools]) {
      if (def.source === source) changed = this.tools.delete(name) || changed
    }
    if (changed) this.emit()
  }

  get(name: string) {
    return this.tools.get(name)
  }

  /** Sorted by name so the tool list — and the provider's prompt cache — stays stable. */
  list(): ToolDef[] {
    return [...this.tools.values()].sort((a, b) => a.name.localeCompare(b.name))
  }

  onChange(listener: Listener) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private emit() {
    for (const listener of this.listeners) listener()
  }

  private schemaFor(def: ToolDef, flavor: SchemaFlavor): JSONSchema7 {
    let perFlavor = this.schemas.get(def)
    if (!perFlavor) this.schemas.set(def, (perFlavor = new Map()))
    let schema = perFlavor.get(flavor)
    if (!schema) perFlavor.set(flavor, (schema = sanitizeSchema(def.input, flavor)))
    return schema
  }

  /** JSON Schema the provider receives for this tool. */
  jsonSchemaFor(def: ToolDef, flavor: SchemaFlavor = "default"): JSONSchema7 {
    // The model writes the tool's input: describe the input side (a transform's output has no JSON Schema).
    return def.input instanceof z.ZodType ? (z.toJSONSchema(def.input, { io: "input" }) as JSONSchema7) : this.schemaFor(def, flavor)
  }

  /** Rough token cost of sending these definitions (name + description + schema, chars / 4). */
  estimateTokens(defs: ToolDef[], flavor: SchemaFlavor = "default") {
    let chars = 0
    for (const def of defs) chars += def.name.length + def.description.length + JSON.stringify(this.jsonSchemaFor(def, flavor)).length
    return Math.ceil(chars / 4)
  }

  /**
   * The tools for one request: schemas sanitized for the provider, the visible set capped at
   * `maxTools` (native first, then MCP servers in config order), with results converted to
   * text or text + images for the model. With `defer`, deferred tools are declared too but
   * kept out of `names`; the agent loop exposes them per step via `activeTools`.
   */
  toToolSet(opts: ToolSetOptions = {}): BuiltToolSet {
    const flavor = opts.flavor ?? "default"
    const max = opts.maxTools ?? MAX_TOOLS_PER_REQUEST
    const ordered = this.list()
      .filter((d) => !d.onDemand || opts.loaded?.has(d.name))
      .sort((a, b) => (a.priority ?? -1) - (b.priority ?? -1) || a.name.localeCompare(b.name))
    const byPolicy = (def: ToolDef) => !!opts.defer && !!def.deferrable && (opts.defer !== "default" || !!def.deferByDefault)
    const native = !!opts.native && !!opts.defer
    const isDeferred = (def: ToolDef) => byPolicy(def) && !opts.loaded?.has(def.name)
    // Always-visible tools by name, then loaded deferred ones in load order (appended, never inserted).
    const loadOrder = [...(opts.loaded ?? [])]
    const rank = (def: ToolDef) => (byPolicy(def) ? loadOrder.indexOf(def.name) : -1)
    const visible = [
      ...ordered.filter((d) => !byPolicy(d)),
      ...ordered.filter((d) => byPolicy(d) && !isDeferred(d)).sort((a, b) => rank(a) - rank(b)),
    ]
    const kept = visible.slice(0, max)
    const hiddenBySource = new Map<string, number>()
    for (const def of visible.slice(max)) hiddenBySource.set(def.source ?? "?", (hiddenBySource.get(def.source ?? "?") ?? 0) + 1)
    const deferred = ordered.filter(isDeferred)

    const set: ToolSet = {}
    // Keep the request's tool order stable for prompt caching: the SDK sends declared tools in
    // this object's order, filtered by the step's active names. Visible tools come first, then
    // the deferred ones, so a tool loaded mid-turn lands after everything already sent.
    const declared = opts.defer ? [...visible, ...deferred] : [...kept].sort((a, b) => a.name.localeCompare(b.name))
    // One guard per tool set: a turn (or a subagent run) counts its own repeats.
    const loop = new LoopGuard()
    // Every registered tool, deferred ones included: a description names only tools the turn can reach.
    const present = new Set(this.list().map((d) => d.name))
    for (const def of declared) {
      const description = def.descriptionFor?.(present, this.gate?.mode) ?? def.description
      const execute = async (input: unknown, options: { abortSignal?: AbortSignal; toolCallId: string; messages?: ModelMessage[] }) => {
        let reservedOrigin:FinanceAuditOrigin|undefined
        try { reservedOrigin=opts.financeState?.before(def,input,options.toolCallId) } catch(error) {
          opts.financeState?.noteLocalRejection(options.toolCallId,{code:"policy_guard_rejected",tool:def.name,rawInput:JSON.stringify(input),reason:error instanceof Error?error.message:String(error)})
          throw error
        }
        try {
          const result=await runTool(def,input,{signal:options.abortSignal??new AbortController().signal,callId:options.toolCallId,agent:this.origin,loop,messages:options.messages},this.lock,this.gate)
          opts.financeState?.succeeded(def,result,input,options.toolCallId,reservedOrigin)
          return result
        }catch(error){opts.financeState?.failed(def,input,error,options.toolCallId,reservedOrigin);throw error}
      }
      // Financial source contracts are authoritative JSON Schema, including finite
      // variants, required-only combinator clauses, not and closed objects. Generic
      // provider sanitization broadens these constraints and is unsafe in this mode.
      const inputContract = def.input instanceof z.ZodType ? {} : opts.groundedFinancial && def.source?.startsWith("mcp:")
        ? structuredClone(def.input as JSONSchema7)
        : this.schemaFor(def, flavor)
      const toModelOutput = ({ output }: { output: unknown }) => modelOutput(output as ToolResult, opts.images ?? false)
      // Native deferral: out of the model's context until a tool_reference names it, so loading it is no change.
      const providerOptions = native && isDeferred(def) ? { anthropic: { deferLoading: true } } : undefined
      // Called before anything loaded it (the model knew the name, not the schema): it does not run, and its error
      // goes out as a tool_reference that loads it (native-deferral.ts notLoadedYet).
      const run = providerOptions
        ? async (input: unknown, options: { abortSignal?: AbortSignal; toolCallId: string; messages?: ModelMessage[] }) => {
            if (!referencedTools(options.messages ?? []).has(def.name)) throw new Error(notLoadedYet(def.name))
            return execute(input, options)
          }
        : execute
      set[def.name] =
        def.input instanceof z.ZodType
          ? tool({ description, inputSchema: def.input, execute: run, toModelOutput, ...(providerOptions ? { providerOptions } : {}) })
          : dynamicTool({ description, inputSchema: opts.groundedFinancial && def.source?.startsWith("mcp:") ? jsonSchema(inputContract, {validate:value=>validateAuthoritativeInput(inputContract,value)}) : opts.financeState ? jsonSchema(inputContract, {validate:value=>opts.financeState!.validate({...def,input:inputContract},value)}) : jsonSchema(inputContract), execute: run, toModelOutput, ...(providerOptions ? { providerOptions } : {}) })
    }
    return {
      tools: set,
      names: kept.map((d) => d.name),
      deferred: deferred.map((d) => d.name),
      deferrable: ordered.filter(byPolicy).map((d) => d.name),
      deferring: opts.defer === "default" ? "default" : !!opts.defer,
      hidden: [...hiddenBySource].map(([source, count]) => ({ source, count })),
      tokens: this.estimateTokens(kept, flavor),
      native,
    }
  }
}

type ToolMessage = Extract<ModelMessage, { role: "tool" }>

type UserMessage = Extract<ModelMessage, { role: "user" }>

/**
 * History for a model that cannot see images (or for the session file): tool results and
 * user messages that carried images become plain text with a placeholder. Needed per
 * request, because the user may switch from a vision model to one that would choke on base64.
 */
export function stripImages<M extends ModelMessage>(messages: M[], which: { tool?: boolean; user?: boolean } = {}): M[] {
  const { tool = true, user = true } = which
  return messages.map((m) => {
    if (m.role === "user" && user && typeof m.content !== "string") {
      const parts = (m as UserMessage).content
      if (typeof parts === "string" || !parts.some((p) => p.type === "image" || p.type === "file")) return m
      const content = parts.map((p) =>
        p.type === "image" || p.type === "file"
          ? { type: "text" as const, text: imageNote(p.mediaType ?? "image", "this model cannot view images, or the image is no longer in the history") }
          : p,
      )
      return { ...m, content } as M
    }
    if (m.role !== "tool" || !tool) return m
    let changed = false
    const content = (m as ToolMessage).content.map((part) => {
      if (part.type !== "tool-result" || part.output.type !== "content") return part
      changed = true
      const text = part.output.value
        .map((item) => (item.type === "text" ? item.text : imageNote("mediaType" in item ? String(item.mediaType) : item.type, "no longer in the history")))
        .join("\n")
      return { ...part, output: { type: "text" as const, value: text } }
    })
    return changed ? ({ ...m, content } as M) : m
  })
}
