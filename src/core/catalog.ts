import { stat } from "node:fs/promises"
import { catalogCacheFile } from "./paths"
import { readJson, writeJson } from "./store"

/**
 * Provider/model catalog from models.dev — the same source opencode uses.
 * Cached on disk and refreshed once an hour: a cache past that is still used at once while a
 * fresh copy downloads in the background (about 6 MB), so a start never waits on the network
 * unless there is no cache at all. Usable offline from the cache.
 *
 * A long session stays current too: a call to {@link loadCatalog} once the copy in memory is an
 * hour old starts another background download, and {@link refreshCatalog} (/model, ctrl+r there)
 * asks for one. Each new copy goes to {@link onCatalogChange} listeners: the TUI read the catalog
 * once at start and showed that list until a restart (15/12: a model out the day before was
 * missing from /model although the cache on disk already had it).
 */

export interface CatalogModel {
  id: string
  name: string
  family?: string
  /** models.dev release date (YYYY-MM-DD or YYYY-MM). */
  release_date?: string
  reasoning?: boolean
  /**
   * How the model's reasoning can be set (models.dev): effort levels, an on/off toggle, a token
   * budget. Shapes as cached on 30/10: `{type:"effort", values}` (4560 models), `{type:"toggle"}`
   * (1426), `{type:"budget_tokens", min?, max?}` (606).
   */
  reasoning_options?: ReasoningOption[]
  tool_call?: boolean
  status?: "alpha" | "beta" | "deprecated"
  /** `input`: some models accept less input than their context (GPT-5: 400k context, 272k input). */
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
/** After a failed background download, calls of loadCatalog wait this long before trying again. */
const RETRY_MS = 5 * 60 * 1000

/** Used only when the catalog has never been fetched and the network is down. */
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

/** A model that a new copy of the catalog has and the one before it had not. */
export type AddedModel = { provider: string; model: string }

export type RefreshResult =
  | { ok: true; catalog: Catalog; fetchedAt: number; added: AddedModel[]; changed: boolean }
  | { ok: false; reason: string }

export interface CatalogStatus {
  /** When the copy in use was downloaded (the cache file's time for a copy read from disk). */
  fetchedAt?: number
  refreshing: boolean
  /** Why the last download failed, until one succeeds. */
  lastError?: string
}

/** One cache file's catalog in this process. */
interface Entry {
  /** What loadCatalog answers with. */
  memo: Promise<Catalog>
  /** The copy in use, once one was read or downloaded (never FALLBACK). */
  catalog?: Catalog
  fetchedAt?: number
  inflight?: Promise<RefreshResult>
  failedAt?: number
  lastError?: string
}

/**
 * One entry per cache file, so a process only fetches once an hour — but a different state dir
 * (another OPENTRADING_HOME) gets its own catalog instead of a stale shared one.
 */
const entries = new Map<string, Entry>()
const listeners = new Set<(catalog: Catalog, added: AddedModel[]) => void>()

export function loadCatalog(): Promise<Catalog> {
  const file = catalogCacheFile()
  const entry = entries.get(file)
  // Offline fallback is not kept: the next call tries the network again.
  if (!entry || (!entry.catalog && !entry.inflight)) return start(file)
  if (due(entry)) void refresh(file, entry, false)
  return entry.memo
}

/**
 * Bring the catalog up to date. Without `force` nothing is downloaded while the copy in use is
 * younger than an hour (a newer cache file another `ot` wrote is still picked up); with it the
 * catalog is always downloaded. Joins a download already running.
 */
export async function refreshCatalog(opts: { force?: boolean } = {}): Promise<RefreshResult> {
  const file = catalogCacheFile()
  const had = entries.get(file)?.catalog !== undefined
  await loadCatalog()
  const entry = entries.get(file)!
  // No copy before this call: loadCatalog just read or tried to download one; a second try now would only repeat it.
  if (!had) {
    if (!entry.catalog) return { ok: false, reason: entry.lastError ?? "không tải được danh mục" }
    return { ok: true, catalog: entry.catalog, fetchedAt: entry.fetchedAt!, added: [], changed: false }
  }
  return refresh(file, entry, opts.force === true)
}

/** Called with each new copy of the catalog and the models it added; returns the unsubscribe. */
export function onCatalogChange(listener: (catalog: Catalog, added: AddedModel[]) => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function catalogStatus(): CatalogStatus {
  const entry = entries.get(catalogCacheFile())
  return { fetchedAt: entry?.fetchedAt, refreshing: entry?.inflight !== undefined, lastError: entry?.lastError }
}

/** The copy in use now, without waiting; undefined before the first one is read. */
export function currentCatalog(): Catalog | undefined {
  return entries.get(catalogCacheFile())?.catalog
}

/** Past the hour, nothing running, and not right after a failure. */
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
    // Stale: answer with it now; later calls get the fresh copy once it lands.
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

/** `disk`: false right after the cache file was read, so the download starts at once. */
function refresh(file: string, entry: Entry, force: boolean, disk = true): Promise<RefreshResult> {
  if (entry.inflight) return entry.inflight
  const fresh = entry.fetchedAt !== undefined && Date.now() - entry.fetchedAt < TTL_MS
  const work = (async (): Promise<RefreshResult> => {
    const before = entry.catalog
    // Another `ot` may have downloaded since: its file is as good as a download, and free.
    let next = disk ? await newerOnDisk(file, entry.fetchedAt) : undefined
    if (!next) {
      // Right after a failure only a forced refresh tries again (calls of loadCatalog wait too).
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
    // Another home took this file's place meanwhile (tests switch OPENTRADING_HOME): leave it be.
    if (entries.get(file) !== entry) return { ok: true, catalog: next.catalog, fetchedAt: next.at, added: [], changed: false }
    use(entry, next.catalog, next.at)
    const added = before ? addedModels(before, next.catalog) : []
    for (const listener of listeners) {
      try {
        listener(next.catalog, added)
      } catch {
        // A listener's failure is its own; the catalog is updated either way.
      }
    }
    return { ok: true, catalog: next.catalog, fetchedAt: next.at, added, changed: true }
  })()
  entry.inflight = work
  void work.finally(() => entry.inflight === work && (entry.inflight = undefined))
  return work
}

/** The models `next` has that `before` had not, provider by provider. */
export function addedModels(before: Catalog, next: Catalog): AddedModel[] {
  const out: AddedModel[] = []
  for (const [provider, p] of Object.entries(next)) {
    const had = before[provider]?.models ?? {}
    for (const model of Object.keys(p.models ?? {})) if (!(model in had)) out.push({ provider, model })
  }
  return out
}

/** The cache file, when it is newer than the copy in use (written by another `ot`). */
async function newerOnDisk(file: string, since: number | undefined): Promise<{ catalog: Catalog; at: number } | undefined> {
  if (since === undefined) return undefined
  const mtime = await stat(file)
    .then((s) => s.mtimeMs)
    .catch(() => undefined)
  // A second of slack: our own write lands just before fetchedAt is taken.
  if (mtime === undefined || mtime <= since + 1000) return undefined
  const catalog = await readJson<Catalog | undefined>(file, undefined)
  return isCatalog(catalog) ? { catalog, at: mtime } : undefined
}

const isCatalog = (value: unknown): value is Catalog => typeof value === "object" && value !== null && !Array.isArray(value)

/** The catalog from the network, written to the cache; why not when it could not be fetched. */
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
