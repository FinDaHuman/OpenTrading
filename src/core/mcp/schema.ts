import type { JSONSchema7 } from "@ai-sdk/provider"

/**
 * Làm cho input schema của một MCP tool được mọi provider mà ta làm việc chấp nhận.
 *
 * MCP server gửi bất kỳ JSON Schema nào mà framework của chúng sinh ra (Pydantic, zod, viết tay);
 * các provider chấp nhận những tập con khác nhau. Bài học từ opencode (`provider/transform.ts`) và
 * Codex (`tools/src/json_schema.rs`):
 * - `$ref`/`$defs` phải được inline: @ai-sdk/google âm thầm bỏ chúng, để lại `{}`.
 * - Mảng cần `items`, `required` chỉ được nêu các thuộc tính đã khai báo, `const` → `enum`.
 * - Gemini chỉ nhận enum kiểu chuỗi và vài format chuỗi.
 * - Schema quá lớn ăn mất context window; cần nén lại.
 *
 * Bộ duyệt chỉ coi các khóa ở *vị trí schema* là từ khóa. Các khóa bên trong một
 * map `properties` là tên tham số — một tham số tên `pattern`, `title` hay
 * `description` phải được giữ nguyên.
 */

export type SchemaFlavor = "default" | "gemini"

type Node = Record<string, unknown>

const isObj = (v: unknown): v is Node => typeof v === "object" && v !== null && !Array.isArray(v)

/** Các khóa có giá trị là một sub-schema. */
const ONE = ["items", "additionalProperties", "not", "contains", "propertyNames", "if", "then", "else", "additionalItems", "unevaluatedProperties", "unevaluatedItems"]
/** Các khóa có giá trị là một danh sách sub-schema. */
const MANY = ["anyOf", "oneOf", "allOf", "prefixItems"]
/** Các khóa có giá trị là một map tên → sub-schema (các tên là dữ liệu, không phải từ khóa). */
const MAP = ["properties", "patternProperties", "$defs", "definitions", "dependentSchemas"]

/** Các từ khóa chỉ tốn token: bị bỏ ở mọi nơi. */
const NOISE = new Set(["$schema", "$id", "$anchor", "$comment", "title", "examples", "$defs", "definitions"])
/** Các từ khóa Gemini từ chối hoặc @ai-sdk/google sẽ làm hỏng. */
const GEMINI_DROP = new Set(["not", "if", "then", "else", "patternProperties", "propertyNames", "dependentSchemas", "contains", "unevaluatedProperties", "unevaluatedItems", "additionalItems"])
/** Các format chuỗi duy nhất Gemini chấp nhận. */
const GEMINI_FORMATS = new Set(["enum", "date-time"])

/** Áp dụng `fn` cho mọi sub-schema của `node` (một cấp), trả về một node mới. */
function mapChildren(node: Node, fn: (child: unknown) => unknown): Node {
  const out: Node = { ...node }
  for (const key of ONE) {
    const v = node[key]
    if (Array.isArray(v) && key === "items") out[key] = v.map(fn)
    else if (isObj(v)) out[key] = fn(v)
  }
  for (const key of MANY) if (Array.isArray(node[key])) out[key] = (node[key] as unknown[]).map(fn)
  for (const key of MAP) {
    const v = node[key]
    if (isObj(v)) out[key] = Object.fromEntries(Object.entries(v).map(([name, child]) => [name, fn(child)]))
  }
  return out
}

/** Giải các ref cục bộ (`#/$defs/X`, `#/definitions/X`, `#`). Ref bên ngoài thành `{}`. */
function inlineRefs(root: Node): Node {
  const defs: Record<string, unknown> = {
    ...(isObj(root.definitions) ? root.definitions : {}),
    ...(isObj(root.$defs) ? root.$defs : {}),
  }
  const lookup = (ref: string): unknown => {
    if (ref === "#") return root
    const m = /^#\/(?:\$defs|definitions)\/(.+)$/.exec(ref)
    return m ? defs[decodeURIComponent(m[1]!.replace(/~1/g, "/").replace(/~0/g, "~"))] : undefined
  }
  const walk = (node: unknown, stack: string[]): unknown => {
    if (!isObj(node)) return node
    if (typeof node.$ref === "string") {
      const ref = node.$ref
      const { $ref: _, ...siblings } = node
      const target = lookup(ref)
      // Vòng lặp (hoặc ref bên ngoài) không thể inline: để lại một object mở kèm gợi ý.
      if (!isObj(target) || stack.includes(ref)) {
        const description = [siblings.description, `(type ${ref.split("/").pop()})`].filter(Boolean).join(" ")
        return { type: "object", description }
      }
      return walk({ ...target, ...siblings }, [...stack, ref])
    }
    return mapChildren(node, (child) => walk(child, stack))
  }
  return walk(root, []) as Node
}

function inferType(node: Node): string | undefined {
  if (isObj(node.properties) || Array.isArray(node.required)) return "object"
  if (node.items !== undefined || node.prefixItems !== undefined) return "array"
  if (Array.isArray(node.enum) && node.enum.length > 0) {
    const t = typeof node.enum[0]
    return t === "number" ? (node.enum.every((x) => Number.isInteger(x)) ? "integer" : "number") : t === "boolean" ? "boolean" : "string"
  }
  if (node.minimum !== undefined || node.maximum !== undefined) return "number"
  if (node.minLength !== undefined || node.maxLength !== undefined || node.pattern !== undefined || node.format !== undefined) return "string"
  return undefined
}

const hasType = (node: Node, t: string) => node.type === t || (Array.isArray(node.type) && node.type.includes(t))

/** Dọn dẹp từng node; các node con đã được dọn sạch. */
function cleanNode(input: unknown, flavor: SchemaFlavor): unknown {
  // `true` / `{}` = bất kỳ; `false` không thể biểu diễn hữu ích — cũng coi là bất kỳ.
  if (typeof input === "boolean") return {}
  if (!isObj(input)) return {}
  const node: Node = {}
  for (const [key, value] of Object.entries(input)) {
    if (NOISE.has(key)) continue
    if (flavor === "gemini" && GEMINI_DROP.has(key)) continue
    if (key === "const") {
      if (input.enum === undefined) node.enum = [value]
      continue
    }
    node[key] = value
  }

  const combinator = node.anyOf || node.oneOf || node.allOf
  if (node.type === undefined && !combinator) {
    const t = inferType(node)
    if (t) node.type = t
  }
  if (Array.isArray(node.required)) {
    const props = isObj(node.properties) ? node.properties : {}
    const kept = (node.required as unknown[]).filter((r): r is string => typeof r === "string" && r in props)
    if (kept.length > 0) node.required = kept
    else delete node.required
  }
  if (hasType(node, "object") && !combinator && node.properties === undefined && !isObj(node.additionalProperties)) {
    node.properties = {}
  }
  if (hasType(node, "array") && node.items === undefined && node.prefixItems === undefined) {
    node.items = flavor === "gemini" ? { type: "string" } : {}
  }

  if (flavor === "gemini") {
    // Tuple: Gemini muốn một schema items duy nhất.
    if (Array.isArray(node.items)) node.items = node.items[0] ?? { type: "string" }
    if (Array.isArray(node.prefixItems)) {
      node.items ??= node.prefixItems[0] ?? { type: "string" }
      delete node.prefixItems
    }
    // Gemini chỉ nhận enum kiểu chuỗi. Đổi kiểu sẽ khiến model gửi "5"
    // trong khi server mong đợi 5 — nên bỏ enum và ghi rõ các giá trị được phép.
    if (Array.isArray(node.enum) && node.enum.some((v) => typeof v !== "string")) {
      const values = node.enum.map((v) => JSON.stringify(v)).join(", ")
      node.description = [node.description, `One of: ${values}.`].filter(Boolean).join(" ")
      delete node.enum
    }
    if (typeof node.format === "string" && !GEMINI_FORMATS.has(node.format)) delete node.format
  }
  return node
}

function clean(node: unknown, flavor: SchemaFlavor): unknown {
  const cleaned = cleanNode(node, flavor)
  return isObj(cleaned) ? mapChildren(cleaned, (child) => clean(child, flavor)) : cleaned
}

/** Xóa một từ khóa khỏi mọi sub-schema (không bao giờ ở root, không bao giờ ở tên trong `properties`). */
function stripNested(node: Node, keys: string[], depth = 0): Node {
  const out = depth > 0 ? Object.fromEntries(Object.entries(node).filter(([k]) => !keys.includes(k))) : { ...node }
  return mapChildren(out, (child) => (isObj(child) ? stripNested(child, keys, depth + 1) : child))
}

/** Thay các sub-schema sâu hơn `max` bằng một schema mở. */
function cutDepth(node: Node, max: number, flavor: SchemaFlavor, depth = 0): Node {
  return mapChildren(node, (child) => {
    if (!isObj(child)) return child
    if (depth + 1 > max) {
      if (child.type === "array") return { type: "array", items: flavor === "gemini" ? { type: "string" } : {} }
      return child.type ? { type: child.type } : {}
    }
    return cutDepth(child, max, flavor, depth + 1)
  })
}

/** Vượt quá số ký tự này thì schema của tool được nén lại. */
export const COMPACT_OVER_CHARS = 6000

export function sanitizeSchema(schema: unknown, flavor: SchemaFlavor = "default", compactOver = COMPACT_OVER_CHARS): JSONSchema7 {
  const root = isObj(schema) ? schema : {}
  let out = clean(inlineRefs(root), flavor) as Node
  // Root phải là một schema object thuần: vài provider từ chối `additionalProperties`
  // và các combinator ở root. Một union ở root ("đưa path HOẶC url") được làm phẳng:
  // tham số của mọi biến thể trở thành tham số root tùy chọn, nên không mất cái nào; các phần
  // `allOf` đều áp dụng, nên danh sách `required` của chúng cũng được giữ.
  delete out.additionalProperties
  for (const key of ["allOf", "anyOf", "oneOf"] as const) {
    const variants = out[key]
    if (!Array.isArray(variants)) continue
    for (const variant of variants) {
      if (!isObj(variant)) continue
      if (isObj(variant.properties)) out.properties = { ...variant.properties, ...(isObj(out.properties) ? out.properties : {}) }
      if (key === "allOf" && Array.isArray(variant.required)) {
        out.required = [...new Set([...(Array.isArray(out.required) ? out.required : []), ...variant.required])]
      }
    }
    delete out[key]
  }
  if (Array.isArray(out.required)) {
    const props = isObj(out.properties) ? out.properties : {}
    out.required = out.required.filter((r) => typeof r === "string" && r in props)
    if ((out.required as unknown[]).length === 0) delete out.required
  }
  out.type = "object"
  if (!isObj(out.properties)) out.properties = {}

  const size = () => JSON.stringify(out).length
  if (size() > compactOver) out = stripNested(out, ["default"])
  if (size() > compactOver) out = stripNested(out, ["description"])
  if (size() > compactOver) out = cutDepth(out, 4, flavor)
  return out as JSONSchema7
}

/** Mọi đường dẫn thuộc tính trong schema (`a`, `a.b`, `a[].c`) — dùng để chứng minh không mất gì. */
export function propertyPaths(schema: unknown, prefix = ""): string[] {
  if (!isObj(schema)) return []
  const paths: string[] = []
  if (isObj(schema.properties)) {
    for (const [name, child] of Object.entries(schema.properties)) {
      const path = prefix ? `${prefix}.${name}` : name
      paths.push(path, ...propertyPaths(child, path))
    }
  }
  if (isObj(schema.items)) paths.push(...propertyPaths(schema.items, `${prefix}[]`))
  for (const key of ["anyOf", "oneOf", "allOf"]) {
    if (Array.isArray(schema[key])) for (const sub of schema[key] as unknown[]) paths.push(...propertyPaths(sub, prefix))
  }
  return [...new Set(paths)]
}
