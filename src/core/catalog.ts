import { stat } from "node:fs/promises"
import { catalogCacheFile } from "./paths"
import { readJson, writeJson } from "./store"

/**
 * Catalog provider/model lấy từ models.dev — cùng nguồn mà opencode dùng.
 * Được cache trên đĩa và làm mới mỗi giờ một lần: cache quá hạn vẫn được dùng ngay trong khi
 * một bản mới tải về ở nền (khoảng 6 MB), nên lúc khởi động không bao giờ phải chờ mạng
 * trừ khi hoàn toàn chưa có cache. Dùng được khi offline nhờ cache.
 *
 * Một session dài cũng luôn cập nhật: gọi {@link loadCatalog} khi bản trong bộ nhớ đã cũ
 * một giờ sẽ bắt đầu một lần tải nền nữa, và {@link refreshCatalog} (/model, ctrl+r ở đó)
 * yêu cầu tải một bản. Mỗi bản mới được gửi tới các listener của {@link onCatalogChange}: trước đây TUI
 * đọc catalog một lần lúc khởi động và hiện danh sách đó tới khi khởi động lại (15/12: một model ra
 * hôm trước bị thiếu trong /model dù cache trên đĩa đã có nó).
 */

export interface CatalogModel {
  id: string
  name: string
  family?: string
  /** Ngày phát hành theo models.dev (YYYY-MM-DD hoặc YYYY-MM). */
  release_date?: string
  reasoning?: boolean
  /**
   * Cách đặt chế độ suy luận của model (models.dev): các mức effort, một công tắc bật/tắt, một ngân sách
   * token. Các dạng theo cache ngày 30/10: `{type:"effort", values}` (4560 model), `{type:"toggle"}`
   * (1426), `{type:"budget_tokens", min?, max?}` (606).
   */
  reasoning_options?: ReasoningOption[]
  tool_call?: boolean
  status?: "alpha" | "beta" | "deprecated"
  /** `input`: một số model nhận đầu vào ít hơn context của chúng (GPT-5: context 400k, đầu vào 272k). */
  limit?: { context?: number; input?: number; output?: number }
  modalities?: { input?: string[]; output?: string[] }
  provider?: { npm?: string; api?: string }
}

export type ReasoningOption =
  | { type: "effort"; values: string[] }
  | { type: "toggle" }
  | { type: "budget_tokens"; min?: number; max?: number }

export interface CatalogProvider {
  id: string
  name: string
  env: string[]
  npm?: string
  api?: string
  doc?: string
  models: Record<string, CatalogModel>
}

export type Catalog = Record<string, CatalogProvider>

export const CATALOG_URL = process.env.OPENTRADING_MODELS_URL ?? "https://models.opencode.ai/api.json"
const TTL_MS = 60 * 60 * 1000
/** Sau một lần tải nền thất bại, các lần gọi loadCatalog chờ khoảng này trước khi thử lại. */
const RETRY_MS = 5 * 60 * 1000

/** Chỉ dùng khi catalog chưa từng được tải và mạng đang mất. */
const FALLBACK: Catalog = {
  groq: { id: "groq", name: "Groq", env: ["GROQ_API_KEY"], npm: "@ai-sdk/groq", models: {} },
  google: {
    id: "google",
    name: "Google",
    env: ["GOOGLE_GENERATIVE_AI_API_KEY", "GEMINI_API_KEY", "GOOGLE_API_KEY"],
    npm: "@ai-sdk/google",
    models: {},
  },
  nvidia: {
    id: "nvidia",
    name: "Nvidia",
    env: ["NVIDIA_API_KEY"],
    npm: "@ai-sdk/openai-compatible",
    api: "https://integrate.api.nvidia.com/v1",
    models: {},
  },
}

/** Một model mà bản catalog mới có còn bản trước đó thì không. */
export type AddedModel = { provider: string; model: string }

export type RefreshResult =
  | { ok: true; catalog: Catalog; fetchedAt: number; added: AddedModel[]; changed: boolean }
  | { ok: false; reason: string }

export interface CatalogStatus {
  /** Thời điểm bản đang dùng được tải về (thời gian của file cache với bản đọc từ đĩa). */
  fetchedAt?: number
  refreshing: boolean
  /** Lý do lần tải gần nhất thất bại, cho tới khi có một lần thành công. */
  lastError?: string
}

/** Catalog của một file cache trong tiến trình này. */
interface Entry {
  /** Thứ mà loadCatalog trả về. */
  memo: Promise<Catalog>
  /** Bản đang dùng, một khi đã đọc hoặc tải được một bản (không bao giờ là FALLBACK). */
  catalog?: Catalog
  fetchedAt?: number
  inflight?: Promise<RefreshResult>
  failedAt?: number
  lastError?: string
}

/**
 * Mỗi file cache một mục, nên một tiến trình chỉ tải mỗi giờ một lần — nhưng thư mục state khác
 * (OPENTRADING_HOME khác) có catalog riêng thay vì dùng chung một bản cũ.
 */
const entries = new Map<string, Entry>()
const listeners = new Set<(catalog: Catalog, added: AddedModel[]) => void>()

export function loadCatalog(): Promise<Catalog> {
  const file = catalogCacheFile()
  const entry = entries.get(file)
  // Fallback offline không được giữ: lần gọi kế tiếp sẽ thử lại mạng.
  if (!entry || (!entry.catalog && !entry.inflight)) return start(file)
  if (due(entry)) void refresh(file, entry, false)
  return entry.memo
}

/**
 * Cập nhật catalog. Không có `force` thì không tải gì khi bản đang dùng còn
 * chưa tới một giờ (file cache mới hơn do một `ot` khác ghi vẫn được nhận); có nó thì
 * catalog luôn được tải. Nhập vào lần tải đang chạy nếu có.
 */
export async function refreshCatalog(opts: { force?: boolean } = {}): Promise<RefreshResult> {
  const file = catalogCacheFile()
  const had = entries.get(file)?.catalog !== undefined
  await loadCatalog()
  const entry = entries.get(file)!
  // Chưa có bản nào trước lần gọi này: loadCatalog vừa đọc hoặc thử tải một bản; thử lần nữa bây giờ chỉ lặp lại việc đó.
  if (!had) {
    if (!entry.catalog) return { ok: false, reason: entry.lastError ?? "không tải được danh mục" }
    return { ok: true, catalog: entry.catalog, fetchedAt: entry.fetchedAt!, added: [], changed: false }
  }
  return refresh(file, entry, opts.force === true)
}

/** Được gọi với mỗi bản catalog mới và các model nó thêm vào; trả về hàm hủy đăng ký. */
export function onCatalogChange(listener: (catalog: Catalog, added: AddedModel[]) => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function catalogStatus(): CatalogStatus {
  const entry = entries.get(catalogCacheFile())
  return { fetchedAt: entry?.fetchedAt, refreshing: entry?.inflight !== undefined, lastError: entry?.lastError }
}

/** Bản đang dùng lúc này, không chờ; undefined trước khi đọc được bản đầu tiên. */
export function currentCatalog(): Catalog | undefined {
  return entries.get(catalogCacheFile())?.catalog
}

/** Đã quá một giờ, không có gì đang chạy, và không phải ngay sau một lần thất bại. */
function due(entry: Entry): boolean {
  if (!entry.catalog || entry.inflight || entry.fetchedAt === undefined) return false
  if (entry.failedAt !== undefined && Date.now() - entry.failedAt < RETRY_MS) return false
  return Date.now() - entry.fetchedAt >= TTL_MS
}

function start(file: string): Promise<Catalog> {
  const entry: Entry = { memo: Promise.resolve(FALLBACK) }
  entries.set(file, entry)
  entry.memo = first(file, entry)
  return entry.memo
}

async function first(file: string, entry: Entry): Promise<Catalog> {
  const mtime = await stat(file)
    .then((s) => s.mtimeMs)
    .catch(() => undefined)
  const cached = await readJson<Catalog | undefined>(file, undefined)
  if (cached && mtime !== undefined) {
    use(entry, cached, mtime)
    // Đã cũ: trả về nó ngay; các lần gọi sau nhận bản mới khi bản đó về tới.
    if (Date.now() - mtime >= TTL_MS) void refresh(file, entry, false, false)
    return cached
  }
  const result = await refresh(file, entry, true)
  return result.ok ? result.catalog : FALLBACK
}

function use(entry: Entry, catalog: Catalog, fetchedAt: number) {
  entry.catalog = catalog
  entry.fetchedAt = fetchedAt
  entry.memo = Promise.resolve(catalog)
}

/** `disk`: false ngay sau khi file cache được đọc, để việc tải bắt đầu ngay. */
function refresh(file: string, entry: Entry, force: boolean, disk = true): Promise<RefreshResult> {
  if (entry.inflight) return entry.inflight
  const fresh = entry.fetchedAt !== undefined && Date.now() - entry.fetchedAt < TTL_MS
  const work = (async (): Promise<RefreshResult> => {
    const before = entry.catalog
    // Một `ot` khác có thể đã tải từ lúc đó: file của nó tốt ngang một lần tải, lại miễn phí.
    let next = disk ? await newerOnDisk(file, entry.fetchedAt) : undefined
    if (!next) {
      // Ngay sau một lần thất bại chỉ có làm mới bắt buộc mới thử lại (các lần gọi loadCatalog cũng chờ).
      if (!force && before && entry.failedAt !== undefined && Date.now() - entry.failedAt < RETRY_MS)
        return { ok: false, reason: entry.lastError ?? "không tải được danh mục" }
      if (!force && fresh && before) return { ok: true, catalog: before, fetchedAt: entry.fetchedAt!, added: [], changed: false }
      const got = await download(file)
      if ("error" in got) {
        entry.failedAt = Date.now()
        entry.lastError = got.error
        return { ok: false, reason: got.error }
      }
      next = got
    }
    entry.failedAt = undefined
    entry.lastError = undefined
    // Trong lúc đó một home khác đã chiếm chỗ file này (các test đổi OPENTRADING_HOME): để yên nó.
    if (entries.get(file) !== entry) return { ok: true, catalog: next.catalog, fetchedAt: next.at, added: [], changed: false }
    use(entry, next.catalog, next.at)
    const added = before ? addedModels(before, next.catalog) : []
    for (const listener of listeners) {
      try {
        listener(next.catalog, added)
      } catch {
        // Lỗi của một listener là chuyện của riêng nó; catalog vẫn được cập nhật dù thế nào.
      }
    }
    return { ok: true, catalog: next.catalog, fetchedAt: next.at, added, changed: true }
  })()
  entry.inflight = work
  void work.finally(() => entry.inflight === work && (entry.inflight = undefined))
  return work
}

/** Các model mà `next` có còn `before` thì không, theo từng provider. */
export function addedModels(before: Catalog, next: Catalog): AddedModel[] {
  const out: AddedModel[] = []
  for (const [provider, p] of Object.entries(next)) {
    const had = before[provider]?.models ?? {}
    for (const model of Object.keys(p.models ?? {})) if (!(model in had)) out.push({ provider, model })
  }
  return out
}

/** File cache, khi nó mới hơn bản đang dùng (do một `ot` khác ghi). */
async function newerOnDisk(file: string, since: number | undefined): Promise<{ catalog: Catalog; at: number } | undefined> {
  if (since === undefined) return undefined
  const mtime = await stat(file)
    .then((s) => s.mtimeMs)
    .catch(() => undefined)
  // Chừa một giây: lần ghi của chính ta diễn ra ngay trước khi lấy fetchedAt.
  if (mtime === undefined || mtime <= since + 1000) return undefined
  const catalog = await readJson<Catalog | undefined>(file, undefined)
  return isCatalog(catalog) ? { catalog, at: mtime } : undefined
}

const isCatalog = (value: unknown): value is Catalog => typeof value === "object" && value !== null && !Array.isArray(value)

/** Catalog lấy từ mạng, được ghi vào cache; lý do nếu không tải được. */
async function download(file: string): Promise<{ catalog: Catalog; at: number } | { error: string }> {
  try {
    const res = await fetch(CATALOG_URL, { signal: AbortSignal.timeout(15_000) })
    if (!res.ok) return { error: `models.dev trả lỗi ${res.status}` }
    const fresh = (await res.json()) as unknown
    if (!isCatalog(fresh)) return { error: "models.dev trả dữ liệu không đúng dạng" }
    await writeJson(file, fresh).catch(() => {})
    return { catalog: fresh, at: Date.now() }
  } catch (error) {
    const e = error as { name?: string }
    return { error: e?.name === "TimeoutError" ? "hết thời gian chờ models.dev" : "không kết nối được models.dev" }
  }
}
