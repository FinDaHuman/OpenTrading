import { afterEach, expect, setSystemTime, test } from "bun:test"
import { mkdir, mkdtemp, rm, utimes, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { until } from "./helpers/tui"

// A session open for hours must see models that came out meanwhile (15/12: DeepSeek V4.1 Flash 1214
// was missing from /model until ot was restarted). Mocked fetch and a scratch OPENTRADING_HOME only.
const { addedModels, catalogStatus, loadCatalog, onCatalogChange, refreshCatalog } = await import("../src/core/catalog")

const original = process.env.OPENTRADING_HOME
const realFetch = globalThis.fetch
const dirs: string[] = []
const offs: (() => void)[] = []

afterEach(async () => {
  setSystemTime()
  offs.splice(0).forEach((off) => off())
  if (original === undefined) delete process.env.OPENTRADING_HOME
  else process.env.OPENTRADING_HOME = original
  globalThis.fetch = realFetch
  await Promise.all(dirs.splice(0).map((d) => rm(d, { recursive: true, force: true })))
})

const HOUR = 60 * 60 * 1000
const catalog = (id: string, models: string[] = []) => ({
  [id]: { id, name: id, env: [], models: Object.fromEntries(models.map((m) => [m, { id: m, name: m }])) },
})

async function home(cached?: object, ageMs = 0) {
  const dir = await mkdtemp(path.join(os.tmpdir(), "ot-catalog-refresh-"))
  dirs.push(dir)
  process.env.OPENTRADING_HOME = dir
  const file = path.join(dir, "cache", "models.json")
  if (cached) {
    await mkdir(path.dirname(file), { recursive: true })
    await writeFile(file, JSON.stringify(cached))
    const at = new Date(Date.now() - ageMs)
    await utimes(file, at, at)
  }
  return file
}

/** fetch answers with `next()`; counts the calls. */
function serve(next: () => object | Error) {
  const calls = { n: 0 }
  globalThis.fetch = (async () => {
    calls.n++
    const body = next()
    if (body instanceof Error) throw body
    return Response.json(body)
  }) as unknown as typeof fetch
  return calls
}

function listen() {
  const seen: { ids: string[]; added: string[] }[] = []
  offs.push(onCatalogChange((c, added) => seen.push({ ids: Object.keys(c), added: added.map((a) => `${a.provider}/${a.model}`) })))
  return seen
}

test("a copy an hour old in memory is downloaded again on the next call, and listeners get it", async () => {
  await home(catalog("p", ["old"]), 60 * 1000)
  let served = catalog("p", ["old", "new"])
  const calls = serve(() => served)
  const seen = listen()
  expect(Object.keys((await loadCatalog()).p!.models)).toEqual(["old"])
  expect(calls.n).toBe(0)

  setSystemTime(new Date(Date.now() + HOUR + 1000))
  // Answers at once with the copy it has; the download runs behind.
  expect(Object.keys((await loadCatalog()).p!.models)).toEqual(["old"])
  await until(async () => seen.length === 1)
  expect(seen[0]).toEqual({ ids: ["p"], added: ["p/new"] })
  expect(Object.keys((await loadCatalog()).p!.models)).toEqual(["old", "new"])
  expect(calls.n).toBe(1)
  // Fresh again: no download.
  await loadCatalog()
  expect(calls.n).toBe(1)
  served = catalog("p")
})

test("a stale cache's background download reaches a listener that subscribed late", async () => {
  await home(catalog("cached"), 2 * HOUR)
  let answer: (r: Response) => void = () => {}
  globalThis.fetch = (async () => new Promise<Response>((r) => (answer = r))) as unknown as typeof fetch
  expect(Object.keys(await loadCatalog())).toEqual(["cached"])
  answer(Response.json(catalog("fresh")))
  await until(async () => Object.keys(await loadCatalog())[0] === "fresh")
  // The TUI subscribes, then reads what is current: it gets the fresh copy even though the event went by.
  const seen = listen()
  expect(Object.keys(await loadCatalog())).toEqual(["fresh"])
  expect(seen).toEqual([])
})

test("a failed download waits five minutes before calls try again; force does not wait", async () => {
  await home(catalog("p"), 60 * 1000)
  let up = false
  const calls = serve(() => (up ? catalog("p", ["m"]) : new Error("offline")))
  await loadCatalog()
  setSystemTime(new Date(Date.now() + HOUR + 1000))
  await loadCatalog()
  await until(async () => calls.n === 1 && catalogStatus().lastError !== undefined)
  expect(catalogStatus().lastError).toBe("không kết nối được models.dev")
  await loadCatalog()
  await new Promise((r) => setTimeout(r, 20))
  expect(calls.n).toBe(1)
  // /model opening meanwhile does not try either: it shows the failure.
  expect(await refreshCatalog()).toEqual({ ok: false, reason: "không kết nối được models.dev" })
  expect(calls.n).toBe(1)

  up = true
  const forced = await refreshCatalog({ force: true })
  expect(calls.n).toBe(2)
  expect(forced.ok && forced.added).toEqual([{ provider: "p", model: "m" }])
  expect(catalogStatus().lastError).toBeUndefined()
})

test("refresh without force downloads nothing while the copy is fresh; force joins one download", async () => {
  await home(catalog("p"), 60 * 1000)
  const calls = serve(() => catalog("p", ["x"]))
  const soft = await refreshCatalog()
  expect(soft.ok && soft.changed).toBe(false)
  expect(calls.n).toBe(0)

  const [a, b] = await Promise.all([refreshCatalog({ force: true }), refreshCatalog({ force: true })])
  expect(calls.n).toBe(1)
  expect(a).toEqual(b)
  expect(a.ok && a.changed).toBe(true)
})

test("a newer cache file written by another ot is read instead of downloaded", async () => {
  const file = await home(catalog("p"), 2 * 60 * 1000)
  const calls = serve(() => new Error("must not download"))
  const seen = listen()
  await loadCatalog()
  await writeFile(file, JSON.stringify(catalog("p", ["other"])))
  const at = new Date(Date.now() + 5000)
  await utimes(file, at, at)

  const result = await refreshCatalog()
  expect(calls.n).toBe(0)
  expect(result.ok && result.added).toEqual([{ provider: "p", model: "other" }])
  expect(seen).toEqual([{ ids: ["p"], added: ["p/other"] }])
})

test("first run offline: the fallback is replaced, and listeners hear it, once the network is back", async () => {
  await home()
  let up = false
  serve(() => (up ? catalog("real", ["m"]) : new Error("offline")))
  const seen = listen()
  const fallback = await loadCatalog()
  expect(Object.values(fallback).every((p) => Object.keys(p.models).length === 0)).toBe(true)
  expect(await refreshCatalog()).toEqual({ ok: false, reason: "không kết nối được models.dev" })

  up = true
  expect(Object.keys(await loadCatalog())).toEqual(["real"])
  expect(seen).toEqual([{ ids: ["real"], added: [] }])
})

test("addedModels lists new models and models of new providers", () => {
  expect(addedModels(catalog("a", ["1"]) as never, { ...catalog("a", ["1", "2"]), ...catalog("b", ["3"]) } as never)).toEqual([
    { provider: "a", model: "2" },
    { provider: "b", model: "3" },
  ])
})
