import { afterEach, beforeEach, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { existsSync, readdirSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync, mkdirSync, linkSync, symlinkSync, lstatSync } from "node:fs"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { runUpdateCli } from "../src/cli/update"
import { applyUpdate, archiveFor, checkForUpdate, compareVersions, detectInstall, removeOldBinaries, type Fetch } from "../src/core/update"

// Các test applyUpdate đóng gói và giải nén archive thật: chậm trên runner Windows của CI.
const dirs: string[] = []
let savedHome: string | undefined
beforeEach(async () => {
  savedHome = process.env.OPENTRADING_HOME
  process.env.OPENTRADING_HOME = await temp()
})
afterEach(async () => {
  if (savedHome === undefined) delete process.env.OPENTRADING_HOME
  else process.env.OPENTRADING_HOME = savedHome
  delete process.env.OPENTRADING_RELEASE_BASE
  await Promise.all(dirs.splice(0).map((d) => rm(d, { recursive: true, force: true })))
})
async function temp() {
  const dir = await mkdtemp(path.join(os.tmpdir(), "ot-update-"))
  dirs.push(dir)
  return dir
}

const windows = process.platform === "win32"
const exeName = windows ? "opentrading.exe" : "opentrading"
const aliasName = windows ? "ot.exe" : "ot"
const target = windows ? "windows-x64" : process.platform === "darwin" ? "darwin-arm64" : "linux-x64"

/** Một fetch phục vụ `files` theo đoạn cuối của đường dẫn và đếm số lần gọi. */
function server(files: Record<string, Uint8Array | string>) {
  const calls: string[] = []
  const fetchFn: Fetch = async (url) => {
    calls.push(url)
    const body = files[url.split("/").pop()!]
    return body === undefined ? new Response("missing", { status: 404 }) : new Response(body as BodyInit)
  }
  return { fetch: fetchFn, calls }
}

test("versions compare numerically, ignoring v and prerelease tags", () => {
  expect(compareVersions("0.10.0", "0.9.9")).toBe(1)
  expect(compareVersions("v1.2.3", "1.2.3")).toBe(0)
  expect(compareVersions("1.2.3-rc.1", "1.2.3")).toBe(0)
  expect(compareVersions("1.2", "1.2.1")).toBe(-1)
})

test("install kind from where the binary runs", () => {
  const info = { version: "0.2.0", commit: "abc", target: "linux-x64" }
  expect(detectInstall("/x/opentrading", undefined)).toEqual({ kind: "source" })
  expect(detectInstall("/usr/lib/node_modules/opentrading/bin/opentrading", info).kind).toBe("npm")
  expect(detectInstall("C:\\Users\\a\\AppData\\Roaming\\npm\\node_modules\\opentrading\\bin\\opentrading.exe", info).kind).toBe("npm")
  expect(detectInstall("/home/a/.opentrading/bin/opentrading", info)).toEqual({ kind: "binary", dir: "/home/a/.opentrading/bin", target: "linux-x64" })
})

test("archive names match the release", () => {
  expect(archiveFor("linux-arm64")).toBe("opentrading-linux-arm64.tar.gz")
  expect(archiveFor("windows-x64-baseline")).toBe("opentrading-windows-x64-baseline.zip")
  expect(archiveFor("darwin-arm64")).toBe("opentrading-darwin-arm64.zip")
})

test("the check asks the network at most once a day and never throws", async () => {
  const install = { kind: "binary", dir: "/x", target } as const
  const gh = server({ latest: JSON.stringify({ tag_name: "v0.3.0" }) })
  const now = Date.UTC(2026, 9, 24)
  expect(await checkForUpdate("0.2.0", install, { fetch: gh.fetch, now })).toBe("0.3.0")
  expect(await checkForUpdate("0.2.0", install, { fetch: gh.fetch, now: now + 3_600_000 })).toBe("0.3.0")
  expect(gh.calls).toHaveLength(1)
  expect(await checkForUpdate("0.3.0", install, { fetch: gh.fetch, now: now + 3_600_000 })).toBeUndefined()
  // Một ngày sau nó hỏi lại.
  await checkForUpdate("0.2.0", install, { fetch: gh.fetch, now: now + 25 * 3_600_000 })
  expect(gh.calls).toHaveLength(2)
  // Không có mạng: không có tin mới, không có lỗi, câu trả lời cũ không được dùng lại quá một ngày.
  const down: Fetch = async () => {
    throw new Error("offline")
  }
  expect(await checkForUpdate("0.2.0", install, { fetch: down, now: now + 60 * 3_600_000 })).toBeUndefined()
})

test("npm installs read the npm registry, not GitHub", async () => {
  const npm = server({ latest: JSON.stringify({ version: "0.4.0" }) })
  expect(await checkForUpdate("0.2.0", { kind: "npm", dir: "/x" }, { fetch: npm.fetch })).toBe("0.4.0")
  expect(npm.calls[0]).toBe("https://registry.npmjs.org/@findahuman%2fopentrading/latest")
})

test("update CLI: source, npm, up to date, --check, bad arguments", async () => {
  const lines: string[] = []
  const out = (t: string) => void lines.push(t)
  const gh = server({ latest: JSON.stringify({ tag_name: "v0.3.0" }) })
  const binary = { kind: "binary", dir: "/x", target } as const
  let applied: unknown
  const apply = (async (o: unknown) => {
    applied = o
    return "opentrading 0.3.0"
  }) as typeof applyUpdate

  expect(await runUpdateCli([], { install: { kind: "source" }, out })).toBe(0)
  expect(lines.pop()).toContain("git pull")

  expect(await runUpdateCli([], { install: { kind: "npm", dir: "/x" }, current: "0.2.0", fetch: server({ latest: JSON.stringify({ version: "0.3.0" }) }).fetch, out, apply })).toBe(0)
  expect(lines.pop()).toContain("npm i -g @findahuman/opentrading@latest")
  expect(applied).toBeUndefined()

  expect(await runUpdateCli([], { install: binary, current: "0.3.0", fetch: gh.fetch, out, apply })).toBe(0)
  expect(lines.pop()).toContain("mới nhất")

  expect(await runUpdateCli(["--check"], { install: binary, current: "0.2.0", fetch: gh.fetch, out, apply })).toBe(0)
  expect(lines.pop()).toContain("Có OpenTrading 0.3.0")
  expect(applied).toBeUndefined()

  expect(await runUpdateCli([], { install: binary, current: "0.2.0", fetch: gh.fetch, out, apply })).toBe(0)
  expect(applied).toMatchObject({ dir: "/x", target, version: "0.3.0" })
  expect(lines.pop()).toContain("Đã cập nhật")

  // Một phiên bản chỉ định rõ được cài kể cả khi cũ hơn, không cần hỏi GitHub.
  applied = undefined
  const calls = gh.calls.length
  expect(await runUpdateCli(["v0.1.0"], { install: binary, current: "0.2.0", fetch: gh.fetch, out, apply })).toBe(0)
  expect(applied).toMatchObject({ version: "0.1.0" })
  expect(gh.calls.length).toBe(calls)

  const errs: string[] = []
  expect(await runUpdateCli(["--yolo"], { install: binary, out, err: (t) => void errs.push(t) })).toBe(1)
  const failing = (async () => {
    throw new Error("sai checksum")
  }) as typeof applyUpdate
  expect(await runUpdateCli([], { install: binary, current: "0.2.0", fetch: gh.fetch, out, err: (t) => void errs.push(t), apply: failing })).toBe(1)
  expect(errs.pop()).toContain("vẫn giữ nguyên")
})

/** Một thư mục cài đặt chứa `old` dưới dạng opentrading(.exe) và một alias ot, cùng một bản release với `next`. */
async function fixture(next: string) {
  const dir = await temp()
  writeFileSync(path.join(dir, exeName), "old")
  if (windows) linkSync(path.join(dir, exeName), path.join(dir, aliasName))
  else symlinkSync("opentrading", path.join(dir, aliasName))
  const stage = await temp()
  writeFileSync(path.join(stage, exeName), next)
  const archive = path.join(stage, archiveFor(target))
  const tar = windows ? path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar"
  const args = windows ? ["-a", "-cf", archive, "-C", stage, exeName] : archive.endsWith(".zip") ? ["-a", "-cf", archive, "-C", stage, exeName] : ["-czf", archive, "-C", stage, exeName]
  const made = Bun.spawnSync([tar, ...args])
  if (!made.success) throw new Error(made.stderr.toString())
  const bytes = new Uint8Array(readFileSync(archive))
  const sum = createHash("sha256").update(bytes).digest("hex")
  return { dir, bytes, sums: `${sum}  ${archiveFor(target)}\n` }
}

test("applyUpdate swaps in the new binary and its alias", async () => {
  const f = await fixture("new")
  const rel = server({ [archiveFor(target)]: f.bytes, SHA256SUMS: f.sums })
  const line = await applyUpdate({ dir: f.dir, target, version: "0.3.0", fetch: rel.fetch, probe: () => "opentrading 0.3.0 (abc)" })
  expect(line).toBe("opentrading 0.3.0 (abc)")
  expect(rel.calls[0]).toContain("/releases/download/v0.3.0/")
  expect(readFileSync(path.join(f.dir, exeName), "utf8")).toBe("new")
  expect(readFileSync(path.join(f.dir, aliasName), "utf8")).toBe("new")
  if (windows) expect(readdirSync(f.dir).filter((n) => n.endsWith(".old")).sort()).toEqual(["opentrading.exe.old", "ot.exe.old"])
  else expect(lstatSync(path.join(f.dir, aliasName)).isSymbolicLink()).toBe(true)
  expect(readdirSync(f.dir).filter((n) => n.startsWith(".update-"))).toEqual([])
  removeOldBinaries(f.dir)
  expect(readdirSync(f.dir).filter((n) => n.endsWith(".old"))).toEqual([])
}, 30_000)

test("applyUpdate: a work folder Windows keeps locked (EBUSY) is retried, then left; the update still succeeds", async () => {
  const busy = () => {
    throw Object.assign(new Error("EBUSY: resource busy or locked, rm '.update-x'"), { code: "EBUSY" })
  }
  const f = await fixture("new")
  const rel = server({ [archiveFor(target)]: f.bytes, SHA256SUMS: f.sums })
  let tries = 0
  const waits: number[] = []
  const line = await applyUpdate({
    dir: f.dir,
    target,
    version: "0.3.0",
    fetch: rel.fetch,
    probe: () => "opentrading 0.3.0 (abc)",
    removeWork: () => (tries++, busy()),
    sleep: async (ms) => void waits.push(ms),
  })
  expect(line).toBe("opentrading 0.3.0 (abc)")
  expect(readFileSync(path.join(f.dir, exeName), "utf8")).toBe("new")
  expect(tries).toBe(8)
  expect(waits).toEqual([100, 200, 300, 400, 500, 600, 700])
  // Để lại cho lần khởi động sau: removeOldBinaries dọn nó khi đã được một giờ.
  const [left] = readdirSync(f.dir).filter((n) => n.startsWith(".update-"))
  expect(left).toBeDefined()
  const old = new Date(Date.now() - 2 * 3_600_000)
  utimesSync(path.join(f.dir, left!), old, old)
  removeOldBinaries(f.dir)
  expect(readdirSync(f.dir).filter((n) => n.startsWith(".update-"))).toEqual([])

  // Một khóa được nhả ở lần thử thứ hai: đã xóa, không còn sót lại gì.
  const g = await fixture("new")
  const rel2 = server({ [archiveFor(target)]: g.bytes, SHA256SUMS: g.sums })
  let second = 0
  await applyUpdate({
    dir: g.dir,
    target,
    version: "0.3.0",
    fetch: rel2.fetch,
    probe: () => "opentrading 0.3.0 (abc)",
    removeWork: (dir) => (second++ === 0 ? busy() : rmSync(dir, { recursive: true, force: true })),
    sleep: async () => {},
  })
  expect(readdirSync(g.dir).filter((n) => n.startsWith(".update-"))).toEqual([])
}, 30_000)

test("applyUpdate changes nothing on a bad checksum, a wrong version or a missing file", async () => {
  const f = await fixture("new")
  const bad = server({ [archiveFor(target)]: f.bytes, SHA256SUMS: f.sums.replace(/^./, (c) => (c === "0" ? "1" : "0")) })
  await expect(applyUpdate({ dir: f.dir, target, version: "0.3.0", fetch: bad.fetch, probe: () => "opentrading 0.3.0" })).rejects.toThrow("checksum")
  const good = server({ [archiveFor(target)]: f.bytes, SHA256SUMS: f.sums })
  await expect(applyUpdate({ dir: f.dir, target, version: "0.3.0", fetch: good.fetch, probe: () => "opentrading 0.2.9" })).rejects.toThrow("0.3.0")
  await expect(applyUpdate({ dir: f.dir, target, version: "0.3.0", fetch: server({}).fetch })).rejects.toThrow("404")
  expect(readFileSync(path.join(f.dir, exeName), "utf8")).toBe("old")
  expect(readdirSync(f.dir).sort()).toEqual([exeName, aliasName].sort())
}, 30_000)

test("OPENTRADING_RELEASE_BASE points downloads at a local server", async () => {
  process.env.OPENTRADING_RELEASE_BASE = "http://127.0.0.1:9/rel/"
  const f = await fixture("new")
  const rel = server({ [archiveFor(target)]: f.bytes, SHA256SUMS: f.sums })
  await applyUpdate({ dir: f.dir, target, version: "0.3.0", fetch: rel.fetch, probe: () => "opentrading 0.3.0" })
  expect(rel.calls[0]).toBe(`http://127.0.0.1:9/rel/${archiveFor(target)}`)
}, 30_000)

test("leftovers: the updater's .old files go, a fresh .update- folder stays, the user's files stay", async () => {
  const dir = await temp()
  for (const name of ["opentrading.exe.old", "ot.exe.old", "opentrading.exe.1730000000.old", "ot.exe.1730000000.old"]) writeFileSync(path.join(dir, name), "x")
  // Không phải của updater: ghi chú của người dùng, một bản backup, một thư mục tình cờ kết thúc bằng .old, và
  // những tên mà updater không bao giờ tạo (nó chỉ dời các file .exe sang một bên).
  writeFileSync(path.join(dir, "research-notes.old"), "keep")
  for (const name of ["ot.old", "opentrading.1730000000.old"]) writeFileSync(path.join(dir, name), "keep")
  writeFileSync(path.join(dir, "research-notes.bak"), "keep")
  mkdirSync(path.join(dir, "notes.old"))
  writeFileSync(path.join(dir, "notes.old", "a.txt"), "keep")
  mkdirSync(path.join(dir, ".update-fresh"))
  mkdirSync(path.join(dir, ".update-stale"))
  const old = new Date(Date.now() - 2 * 3_600_000)
  utimesSync(path.join(dir, ".update-stale"), old, old)
  removeOldBinaries(dir)
  expect(readdirSync(dir).sort()).toEqual([".update-fresh", "notes.old", "opentrading.1730000000.old", "ot.old", "research-notes.bak", "research-notes.old"])
  expect(readFileSync(path.join(dir, "research-notes.old"), "utf8")).toBe("keep")
  expect(existsSync(path.join(dir, "notes.old", "a.txt"))).toBe(true)
  expect(existsSync(path.join(dir, ".update-fresh")) && statSync(path.join(dir, ".update-fresh")).isDirectory()).toBe(true)
})

test("the TUI toast: binary installs only, once a newer release exists, off by config", async () => {
  const { announceUpdate } = await import("../src/tui/update-notice")
  const { state } = await import("../src/tui/state")
  const gh = server({ latest: JSON.stringify({ tag_name: "v0.3.0" }) })
  const binary = { kind: "binary", dir: await temp(), target } as const
  await announceUpdate({ update: { check: false } }, { install: binary, version: "0.2.0", fetch: gh.fetch })
  await announceUpdate({}, { install: { kind: "source" }, version: "0.2.0", fetch: gh.fetch })
  expect(gh.calls).toHaveLength(0)
  await announceUpdate({}, { install: binary, version: "0.2.0", fetch: gh.fetch })
  const toast = state.toasts.find((t) => t.key === "update")
  expect(toast?.title).toBe("Có OpenTrading 0.3.0")
  expect(toast?.text).toContain("ot update")
})
