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
 * OpenAI, Gemini và Anthropic đều từ chối request có hơn 128 định nghĩa tool
 * (OpenAI trả 400). Việc chọn tool đã kém đi từ lâu trước ngưỡng đó, nên đây là trần cứng,
 * không phải mục tiêu.
 */
export const MAX_TOOLS_PER_REQUEST = 128

/** Ảnh lớn hơn mức này, hoặc vượt quá số lượng này trong một kết quả, được thay bằng placeholder. */
const MAX_IMAGE_BASE64 = 5 * 1024 * 1024 * (4 / 3)
const MAX_IMAGES_PER_RESULT = 4

export interface ToolSetOptions {
  financeState?: FinancePolicyState
  groundedFinancial?: boolean
  /** Phương ngữ schema của provider đích. */
  flavor?: SchemaFlavor
  /** Model đích có xem được ảnh trong tool result hay không. */
  images?: boolean
  maxTools?: number
  /**
   * Tool search: để các tool `deferrable` ra ngoài tập model nhìn thấy (trừ khi nằm trong `loaded`)
   * nhưng vẫn khai báo chúng, để chúng chạy được khi được gọi và có thể bật theo từng bước.
   */
  defer?: boolean | "default"
  /**
   * Các tool bị hoãn mà model đã nạp (tool_search, load_skill, hoặc gọi trực tiếp), theo
   * thứ tự đã nạp: chúng đứng sau các tool hiển thị theo đúng thứ tự đó, nên nạp thêm một tool là nối
   * vào cuối danh sách tool của request thay vì làm xê dịch nó (prompt cache).
   */
  loaded?: ReadonlySet<string>
  /**
   * Hoãn kiểu native (Anthropic `defer_loading`, đi cùng `defer`): các tool bị hoãn được khai báo với
   * `defer_loading: true` và gửi ở mọi request, dù đã nạp hay chưa, nên nạp một tool không bao giờ làm đổi
   * danh sách tool của request. Một `tool_reference` trong kết quả tool_search sẽ nạp nó (tools/native-deferral.ts).
   * Khi đó `loaded` chỉ giữ những gì được khai báo đầy đủ: các tool của chế độ, các tool nạp sẵn, các tool được mang
   * qua một lần compaction.
   */
  native?: boolean
}

export interface BuiltToolSet {
  /** Các tool được khai báo. Với `defer` là mọi tool; nếu không thì chỉ các tool hiển thị. */
  tools: ToolSet
  /** Các tên model nhìn thấy, theo thứ tự ưu tiên. */
  names: string[]
  /** Các tool bị hoãn chưa được nạp: đã khai báo, nhưng không hiển thị cho model. */
  deferred: string[]
  /**
   * Mọi tool mà chính sách của request này hoãn, dù đã nạp hay chưa: những gì <tool_hoan> liệt kê, để
   * system prompt không đổi khi model nạp một tool.
   */
  deferrable: string[]
  /** Tool search có bật cho request này không (`defer`); "default": chỉ các tool `deferByDefault`. */
  deferring: boolean | "default"
  /** Các tool bị bỏ ra vì `maxTools`, theo từng nguồn. */
  hidden: { source: string; count: number }[]
  /** Ước lượng số token của các định nghĩa hiển thị (tên + mô tả + schema, số ký tự / 4). */
  tokens: number
  /** `deferred` được khai báo với `defer_loading` và gửi ở mọi request (ToolSetOptions.native). */
  native: boolean
}

const imageNote = (mediaType: string, why: string) => `[image ${mediaType} — ${why}]`

/** Những gì model nhận cho một tool result: văn bản, cộng thêm ảnh chỉ khi model xem được ảnh. */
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

/** Mọi tool model có thể gọi: các tool native cộng với những gì các server MCP cung cấp. */
export class ToolRegistry {
  private tools = new Map<string, ToolDef>()
  private listeners = new Set<Listener>()
  /** Schema đã làm sạch theo từng định nghĩa tool và từng biến thể; tool đăng ký lại là một khóa mới. */
  private schemas = new WeakMap<ToolDef, Map<SchemaFlavor, JSONSchema7>>()
  readonly lock: RwLock
  /** Subagent sở hữu registry này; các tool call của nó mang theo thông tin này (hộp hỏi phê duyệt). */
  readonly origin?: AgentOrigin
  /** State "tool bị ẩn do giới hạn" gần nhất đã báo cho người dùng. */
  lastHiddenNotice = ""
  /** Hỏi người dùng trước khi chạy các tool có tác dụng phụ; không đặt = chạy tất cả (test). */
  gate?: PermissionGate
  /** Các thư mục mà tool file làm việc trong đó; mô tả của nó đến model dưới dạng `<quyen_tep>`. */
  workspace?: Workspace
  /** Hồ sơ prompt của lượt chính đang chạy (agent.ts); các subagent nó khởi chạy dùng cùng hồ sơ này (#328). */
  turnProfile?: PromptProfile

  constructor(opts: { lock?: RwLock; origin?: AgentOrigin } = {}) {
    // Subagent dùng chung khóa với cha, nên thao tác ghi của nó loại trừ thao tác ghi của cha và các anh em.
    this.lock = opts.lock ?? new RwLock()
    this.origin = opts.origin
  }

  register(def: ToolDef) {
    this.tools.set(def.name, def)
    this.emit()
  }

  /** Gỡ mọi tool có tên bắt đầu bằng `prefix` (ví dụ mọi tool của một server MCP). */
  unregister(prefix: string) {
    let changed = false
    for (const name of [...this.tools.keys()]) {
      if (name.startsWith(prefix)) changed = this.tools.delete(name) || changed
    }
    if (changed) this.emit()
  }

  /** Gỡ mọi tool đăng ký với `source` này (ví dụ "memory:notebook" khi chuyển đổi bộ nhớ). */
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

  /** Sắp xếp theo tên để danh sách tool — và prompt cache của provider — luôn ổn định. */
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

  /** JSON Schema mà provider nhận cho tool này. */
  jsonSchemaFor(def: ToolDef, flavor: SchemaFlavor = "default"): JSONSchema7 {
    // Model viết input của tool: mô tả phía input (output của một transform không có JSON Schema).
    return def.input instanceof z.ZodType ? (z.toJSONSchema(def.input, { io: "input" }) as JSONSchema7) : this.schemaFor(def, flavor)
  }

  /** Ước lượng số token khi gửi các định nghĩa này (tên + mô tả + schema, số ký tự / 4). */
  estimateTokens(defs: ToolDef[], flavor: SchemaFlavor = "default") {
    let chars = 0
    for (const def of defs) chars += def.name.length + def.description.length + JSON.stringify(this.jsonSchemaFor(def, flavor)).length
    return Math.ceil(chars / 4)
  }

  /**
   * Các tool cho một request: schema đã làm sạch cho provider, tập hiển thị bị giới hạn ở
   * `maxTools` (native trước, rồi đến các server MCP theo thứ tự config), với kết quả được chuyển thành
   * văn bản hoặc văn bản + ảnh cho model. Với `defer`, các tool bị hoãn cũng được khai báo nhưng
   * nằm ngoài `names`; vòng lặp agent mở chúng ra theo từng bước qua `activeTools`.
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
    // Các tool luôn hiển thị theo tên, rồi đến các tool bị hoãn đã nạp theo thứ tự nạp (nối vào cuối, không bao giờ chèn giữa).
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
    // Giữ thứ tự tool của request ổn định cho prompt caching: SDK gửi các tool đã khai báo theo
    // thứ tự của object này, lọc theo các tên đang bật của bước. Tool hiển thị đứng trước, rồi
    // đến các tool bị hoãn, nên tool được nạp giữa lượt sẽ nằm sau mọi thứ đã gửi.
    const declared = opts.defer ? [...visible, ...deferred] : [...kept].sort((a, b) => a.name.localeCompare(b.name))
    // Mỗi tập tool một bộ chặn lặp: mỗi lượt (hoặc mỗi lần chạy subagent) tự đếm các lần lặp của mình.
    const loop = new LoopGuard()
    // Mọi tool đã đăng ký, kể cả tool bị hoãn: mô tả chỉ nêu tên các tool mà lượt này có thể dùng tới.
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
      // Hợp đồng nguồn tài chính là JSON Schema chuẩn mực, gồm cả các biến thể
      // hữu hạn, mệnh đề tổ hợp chỉ có required, not và object đóng. Việc làm sạch chung
      // cho provider sẽ nới rộng các ràng buộc này và không an toàn ở chế độ này.
      const inputContract = def.input instanceof z.ZodType ? {} : opts.groundedFinancial && def.source?.startsWith("mcp:")
        ? structuredClone(def.input as JSONSchema7)
        : this.schemaFor(def, flavor)
      const toModelOutput = ({ output }: { output: unknown }) => modelOutput(output as ToolResult, opts.images ?? false)
      // Hoãn kiểu native: nằm ngoài context của model cho tới khi một tool_reference nêu tên nó, nên nạp nó không làm thay đổi gì.
      const providerOptions = native && isDeferred(def) ? { anthropic: { deferLoading: true } } : undefined
      // Được gọi trước khi có gì nạp nó (model biết tên, chưa biết schema): nó không chạy, và lỗi của nó
      // được gửi đi dưới dạng một tool_reference để nạp nó (native-deferral.ts notLoadedYet).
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
 * Lịch sử cho model không xem được ảnh (hoặc cho file session): các tool result và
 * message người dùng có mang ảnh trở thành văn bản thuần kèm placeholder. Cần làm ở mỗi
 * request, vì người dùng có thể chuyển từ model xem được ảnh sang model sẽ bị nghẹn với base64.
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
