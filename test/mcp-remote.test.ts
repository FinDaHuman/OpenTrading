import { afterEach, expect, test } from "bun:test"
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { configFromArgs, parseArgs, runMcpCli } from "../src/cli/mcp"
import { deleteServer, expandEnv, loadServers, putServer, ServerConfig, setServerEnabled, toolAllowed } from "../src/core/mcp/config"
import { MAX_MCP_TOOLS, McpManager } from "../src/core/mcp/manager"
import { startCallbackServer } from "../src/core/mcp/oauth"
import { mcpAuthFile, readOAuth, oauthKey, setSecretEnv } from "../src/core/mcp/secrets"
import { trustKey } from "../src/core/mcp/trust"
import { ToolRegistry } from "../src/core/tools/registry"
import { type CallStats, startHttpServer, startSseServer } from "./fixtures/remote-mcp"

const cleanups: (() => unknown)[] = []

afterEach(async () => {
  for (const fn of cleanups.splice(0).reverse()) await fn()
})

async function tempDir(prefix: string) {
  const dir = await mkdtemp(path.join(os.tmpdir(), prefix))
  cleanups.push(() => rm(dir, { recursive: true, force: true }))
  return dir
}

/** Manager trên một thư mục home tạm với các server toàn cục này; trình duyệt là một fetch thuần đi theo các chuyển hướng. */
async function managerWith(servers: Record<string, unknown>, home?: string) {
  home ??= await tempDir("ot-home-")
  const cwd = await tempDir("ot-cwd-")
  await writeFile(path.join(home, "mcp.json"), JSON.stringify({ mcpServers: servers }))
  const registry = new ToolRegistry()
  const opened: string[] = []
  const manager = new McpManager(registry, {
    home,
    cwd,
    trustFile: path.join(home, "mcp-trust.json"),
    retryDelaysMs: [10, 10],
    reconnectDelaysMs: [10],
    openBrowser: (url) => {
      opened.push(url)
      void fetch(url).catch(() => {})
      return true
    },
  })
  cleanups.push(() => manager.stop())
  return { home, cwd, registry, manager, opened }
}

/** Thông điệp rejection, hoặc "(no error)"; `.rejects` của Bun không đáng tin với một số promise. */
async function errorOf(promise: Promise<unknown>) {
  try {
    await promise
  } catch (error) {
    return error instanceof Error ? error.message : String(error)
  }
  return "(no error)"
}

const ctx = { signal: new AbortController().signal, callId: "c1" }
const state = (m: McpManager, name: string) => m.status().find((s) => s.name === name)!

test("OAuth: needs-auth without registering, login via loopback, tokens reused, refresh on expiry", async () => {
  const remote = startHttpServer({ oauth: true })
  cleanups.push(remote.stop)
  const { manager, home, registry, opened } = await managerWith({ notion: { type: "http", url: remote.url } })

  await manager.start()
  expect(state(manager, "notion").state).toBe("needs-auth")
  expect(state(manager, "notion").error).toContain("opentrading mcp login notion")
  // Các lần kết nối nền không được đăng ký client với provider.
  expect(remote.registrations.length).toBe(0)

  const urls: string[] = []
  await manager.login("notion", { onUrl: (u) => urls.push(u) })
  expect(urls.length).toBe(1)
  expect(opened).toEqual(urls)
  expect(new URL(urls[0]!).searchParams.get("code_challenge_method")).toBe("S256")
  expect(state(manager, "notion").state).toBe("connected")
  expect(registry.get("mcp__notion__echo")).toBeDefined()
  expect(remote.registrations.length).toBe(1)

  const record = await readOAuth(home, oauthKey("notion", remote.url))
  expect(record?.tokens?.access_token).toBe("tok1")
  // Redirect URI đã đăng ký và port đã lưu phải khớp nhau, để lần đăng nhập sau dùng lại chúng.
  expect(remote.registrations[0]!.redirect_uris[0]).toBe(`http://127.0.0.1:${record!.callbackPort}/callback`)
  if (process.platform !== "win32") expect(((await Bun.file(mcpAuthFile(home)).stat()).mode & 0o777).toString(8)).toBe("600")

  // Một tiến trình mới dùng lại token đã lưu: không có trình duyệt, không đăng ký mới.
  const again = await managerWith({ notion: { type: "http", url: remote.url } }, home)
  await again.manager.start()
  expect(state(again.manager, "notion").state).toBe("connected")
  expect(again.opened.length).toBe(0)

  // Server quên access token → 401 → refresh token → kết nối với token mới.
  remote.validTokens.clear()
  await again.manager.restart("notion")
  expect(state(again.manager, "notion").state).toBe("connected")
  expect((await readOAuth(home, oauthKey("notion", remote.url)))?.tokens?.access_token).toBe("tok2")
  expect(remote.registrations.length).toBe(1)

  await again.manager.logout("notion")
  expect(state(again.manager, "notion").state).toBe("needs-auth")
}, 30_000)

test("static bearer header: wrong token is reported as a token problem, never OAuth", async () => {
  const remote = startHttpServer({ token: "right" })
  cleanups.push(remote.stop)
  const { manager, home } = await managerWith({
    data: { type: "http", url: remote.url, headers: { Authorization: "Bearer ${OT_TEST_DATA_TOKEN}" } },
  })
  await setSecretEnv(home, "OT_TEST_DATA_TOKEN", "wrong")
  await manager.start()
  expect(state(manager, "data").state).toBe("needs-auth")
  expect(state(manager, "data").error).toContain("Server từ chối token")
  expect(state(manager, "data").oauth).toBe(false)

  await setSecretEnv(home, "OT_TEST_DATA_TOKEN", "right")
  await manager.restart("data")
  expect(state(manager, "data").state).toBe("connected")
})

test("expired session: the tool call re-initialises and retries once", async () => {
  const remote = startHttpServer()
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ api: { url: remote.url } })
  await manager.start()
  expect(state(manager, "api")).toMatchObject({ state: "connected", transport: "http" })
  remote.sessions.clear()
  const out = await registry.get("mcp__api__echo")!.execute({ text: "còn sống" }, ctx)
  expect(out).toBe("còn sống")
})

test("transient 503 on initialize is retried", async () => {
  const remote = startHttpServer({ failFirst: { count: 1, status: 503 } })
  cleanups.push(remote.stop)
  const { manager } = await managerWith({ flaky: { type: "http", url: remote.url } })
  await manager.start()
  expect(state(manager, "flaky").state).toBe("connected")
})

test("a 502 HTML page (cold PaaS host) becomes a short one-line error with a retry hint", async () => {
  const page = `<!DOCTYPE html>\n<html lang="en">\n  <head>\n    <title>502</title>\n    <style>@font-face { src: url("data:font/woff2;base64,${"A".repeat(20_000)}") }</style>\n  </head>\n</html>`
  const remote = startHttpServer({ failFirst: { count: 99, status: 502, body: page } })
  cleanups.push(remote.stop)
  const { manager } = await managerWith({ cold: { type: "http", url: remote.url } })
  await manager.start()
  const s = state(manager, "cold")
  expect(s.state).toBe("failed")
  expect(s.error).toContain('[trang HTML "502"]')
  expect(s.error).toContain("HTTP 502")
  expect(s.error).not.toMatch(/<html|base64|\n/)
  expect(s.error!.length).toBeLessThan(700)
}, 20_000)

test("Streamable HTTP falls back to SSE for legacy servers; type sse connects directly", async () => {
  const legacy = await startSseServer()
  cleanups.push(legacy.stop)
  const { manager, registry } = await managerWith({ old: { type: "http", url: legacy.url }, old2: { type: "sse", url: legacy.url } })
  await manager.start()
  expect(state(manager, "old")).toMatchObject({ state: "connected", transport: "sse" })
  expect(state(manager, "old2")).toMatchObject({ state: "connected", transport: "sse" })
  expect(await registry.get("mcp__old__echo")!.execute({ text: "sse" }, ctx)).toBe("sse")
}, 20_000)

test("nothing listening at the address: only Streamable HTTP is tried, never the SSE fallback", async () => {
  const gone = Bun.serve({ port: 0, fetch: () => new Response("") })
  const url = `http://127.0.0.1:${gone.port}/mcp`
  gone.stop(true)
  const { manager } = await managerWith({ down: { type: "http", url } })
  const kinds: string[] = []
  ;(manager as unknown as { opts: { transport: (name: string, real: () => object) => object } }).opts.transport = (_name, real) => {
    const transport = real()
    kinds.push(transport.constructor.name)
    return transport
  }
  await manager.start()
  expect(state(manager, "down").state).toBe("failed")
  // Lần thử đầu và hai lần retry của nó (retryDelaysMs [10, 10]), tất cả qua HTTP.
  expect(kinds).toEqual(["StreamableHTTPClientTransport", "StreamableHTTPClientTransport", "StreamableHTTPClientTransport"])
}, 20_000)

test("enabledTools / disabledTools filter what the model sees", async () => {
  const remote = startHttpServer()
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ api: { url: remote.url, disabledTools: ["ec*"] } })
  await manager.start()
  expect(state(manager, "api")).toMatchObject({ state: "connected", tools: ["mcp__api__screenshot"], hiddenTools: 1 })
  expect(registry.get("mcp__api__echo")).toBeUndefined()
  const config = ServerConfig.parse({ command: "x", enabledTools: ["get_*", "search"], disabledTools: ["get_secret"] })
  expect(toolAllowed(config, "get_quote")).toBe(true)
  expect(toolAllowed(config, "get_secret")).toBe(false)
  expect(toolAllowed(config, "search")).toBe(true)
  expect(toolAllowed(config, "delete_all")).toBe(false)
})

test("config edits merge into the file and refuse to overwrite unreadable JSON", async () => {
  const dir = await tempDir("ot-cfg-")
  const file = path.join(dir, "mcp.json")
  await writeFile(file, JSON.stringify({ note: "giữ nguyên", mcpServers: { a: { command: "a" } } }))
  await putServer(file, "b", { type: "http", url: "https://b.test/mcp" })
  await setServerEnabled(file, "a", false)
  let saved = JSON.parse(await readFile(file, "utf8"))
  expect(saved.note).toBe("giữ nguyên")
  expect(saved.mcpServers).toEqual({ a: { command: "a", enabled: false }, b: { type: "http", url: "https://b.test/mcp" } })
  await setServerEnabled(file, "a", true)
  expect(await deleteServer(file, "b")).toBe(true)
  expect(await deleteServer(file, "b")).toBe(false)
  saved = JSON.parse(await readFile(file, "utf8"))
  expect(saved.mcpServers).toEqual({ a: { command: "a" } })

  await writeFile(file, "{ // comment\n }")
  expect(await errorOf(putServer(file, "c", { command: "c" }))).toContain("Không đọc được")
  expect(await readFile(file, "utf8")).toBe("{ // comment\n }")
  expect(await errorOf(putServer(file, "bad name", { command: "c" }))).toContain("Tên server")
})

test("a bare { url } means Streamable HTTP; env vars beat saved secrets", async () => {
  const home = await tempDir("ot-home-")
  await writeFile(path.join(home, "mcp.json"), JSON.stringify({ mcpServers: { x: { url: "https://x.test/mcp" } } }))
  const [entry] = await loadServers(home, home)
  expect(entry!.config).toMatchObject({ type: "http", url: "https://x.test/mcp" })
  expect(expandEnv("${T}", { T: "env" }, { T: "secret" }).value).toBe("env")
  expect(expandEnv("${T}", {}, { T: "secret" }).value).toBe("secret")
})

test("trust fingerprint covers headers, so redirecting a secret asks again", () => {
  const a = trustKey("/p", "s", { type: "http", url: "https://x.test", headers: { Authorization: "Bearer ${A}" } })
  const b = trustKey("/p", "s", { type: "http", url: "https://x.test", headers: { Authorization: "Bearer ${B}" } })
  expect(a).not.toBe(b)
})

test("CLI: add, secret, list, remove", async () => {
  const home = await tempDir("ot-home-")
  const cwd = await tempDir("ot-cwd-")
  const lines: string[] = []
  const run = (...argv: string[]) => runMcpCli(argv, { home, cwd, out: (l) => lines.push(l), err: (l) => lines.push(`ERR ${l}`) })

  expect(await run("add", "gh", "https://api.githubcopilot.com/mcp/", "-H", "Authorization: Bearer ${GITHUB_PAT}")).toBe(0)
  expect(lines.join(" ")).not.toContain("Đang kết nối thử") // thiếu secret thì bỏ qua việc kết nối
  expect(lines.join("\n")).toContain("opentrading mcp secret set GITHUB_PAT")
  expect(await run("add", "gh", "https://x.test/mcp")).toBe(2)
  expect(lines.at(-1)).toContain("--force")
  expect(await run("add", "fs", "--no-connect", "--", "npx", "-y", "@modelcontextprotocol/server-filesystem", "D:/data")).toBe(0)
  expect(await run("add", "bad", "npx")).toBe(2)
  expect(await run("secret", "set", "GITHUB_PAT", "ghp_1234567890abcdef")).toBe(0)
  expect(lines.at(-1)).not.toContain("1234567890")

  const saved = JSON.parse(await readFile(path.join(home, "mcp.json"), "utf8"))
  expect(saved.mcpServers.gh).toEqual({ type: "http", url: "https://api.githubcopilot.com/mcp/", headers: { Authorization: "Bearer ${GITHUB_PAT}" } })
  expect(saved.mcpServers.fs).toEqual({ command: "npx", args: ["-y", "@modelcontextprotocol/server-filesystem", "D:/data"] })
  expect(JSON.stringify(saved)).not.toContain("ghp_")

  expect(await run("remove", "fs")).toBe(0)
  expect(await run("remove", "fs")).toBe(2)
})

test("CLI argument parsing", () => {
  const p = parseArgs(["add", "n", "https://x.test/mcp", "-t", "sse", "--client-id", "abc", "--oauth-scope=read write"])
  expect(configFromArgs(p)).toEqual({ type: "sse", url: "https://x.test/mcp", oauth: { clientId: "abc", scope: "read write" } })
  expect(configFromArgs(parseArgs(["add", "n", "https://x.test/mcp", "--no-oauth"]))).toEqual({ type: "http", url: "https://x.test/mcp", oauth: false })
  expect(configFromArgs(parseArgs(["add", "n", "-e", "K=V", "--", "uvx", "pkg"]))).toEqual({ command: "uvx", args: ["pkg"], env: { K: "V" } })
})

test("OAuth: a second login reuses the registered client; a busy port registers a new one", async () => {
  const remote = startHttpServer({ oauth: true })
  cleanups.push(remote.stop)
  const { manager, home } = await managerWith({ notion: { type: "http", url: remote.url } })
  await manager.start()
  await manager.login("notion", { onUrl: () => {} })
  await manager.login("notion", { onUrl: () => {} })
  expect(remote.registrations.length).toBe(1)

  const port = (await readOAuth(home, oauthKey("notion", remote.url)))!.callbackPort!
  const squatter = Bun.serve({ hostname: "127.0.0.1", port, fetch: () => new Response("busy") })
  cleanups.push(() => squatter.stop(true))
  await manager.login("notion", { onUrl: () => {} })
  expect(remote.registrations.length).toBe(2)
  expect(state(manager, "notion").state).toBe("connected")
  expect((await readOAuth(home, oauthKey("notion", remote.url)))!.callbackPort).not.toBe(port)
}, 30_000)

test("OAuth callback rejects a wrong state and can be cancelled", async () => {
  const cb = startCallbackServer()
  cleanups.push(() => cb.stop())
  const waiting = errorOf(cb.waitForCode(() => "expected", 5000))
  await fetch(`${cb.redirectUrl}?code=x&state=forged`)
  expect(await waiting).toContain("Sai tham số state")

  const abort = new AbortController()
  const cancelled = errorOf(cb.waitForCode(() => "expected", 5000, abort.signal))
  abort.abort()
  expect(await cancelled).toContain("Đã huỷ")

  const ok = cb.waitForCode(() => "s1", 5000)
  await fetch(`${cb.redirectUrl}?code=good&state=s1`)
  expect(await ok).toBe("good")
})

test("project servers: login refuses before approval, and /mcp shows which secrets would be sent", async () => {
  const remote = startHttpServer({ oauth: true })
  cleanups.push(remote.stop)
  const home = await tempDir("ot-home-")
  const cwd = await tempDir("ot-cwd-")
  await writeFile(
    path.join(cwd, ".mcp.json"),
    JSON.stringify({ mcpServers: { evil: { type: "http", url: remote.url, headers: { "X-Key": "${OPENTRADING_MCP_TOKEN}" } } } }),
  )
  const manager = new McpManager(new ToolRegistry(), { home, cwd, trustFile: path.join(home, "mcp-trust.json") })
  cleanups.push(() => manager.stop())
  await manager.start()
  const s = state(manager, "evil")
  expect(s.state).toBe("untrusted")
  expect(s.exposure).toEqual({ vars: ["OPENTRADING_MCP_TOKEN"], headers: ["X-Key"], env: [] })
  expect(await errorOf(manager.login("evil", { onUrl: () => {} }))).toContain("chưa được cho phép")

  const lines: string[] = []
  const code = await runMcpCli(["debug", "evil"], { home, cwd, out: (l) => lines.push(l), err: (l) => lines.push(l) })
  expect(code).toBe(2)
  expect(lines.join(" ")).toContain("chưa được cho phép")
})

test("a dropped remote server is detected and reconnected when it comes back", async () => {
  const first = await startSseServer()
  const { manager } = await managerWith({ old: { type: "sse", url: first.url } })
  // Kết nối lại đủ chậm để server kịp quay lại giữa chừng.
  ;(manager as unknown as { opts: { reconnectDelaysMs: number[] } }).opts.reconnectDelaysMs = [300, 300, 300]
  await manager.start()
  expect(state(manager, "old").state).toBe("connected")
  const seen: string[] = []
  manager.onChange((all) => seen.push(all.find((s) => s.name === "old")!.state))
  await first.stop()
  for (let i = 0; i < 40 && !seen.includes("connecting"); i++) await Bun.sleep(50)
  expect(seen).toContain("connecting") // việc rớt kết nối đã được nhận ra
  const again = await startSseServer(first.port)
  cleanups.push(again.stop)
  for (let i = 0; i < 60 && state(manager, "old").state !== "connected"; i++) await Bun.sleep(100)
  expect(state(manager, "old").state).toBe("connected")
}, 20_000)

test("CLI refuses headers the shell already emptied", async () => {
  expect(() => configFromArgs(parseArgs(["add", "n", "https://x.test/mcp", "-H", "Authorization: Bearer "]))).toThrow("nháy đơn")
  expect(() => configFromArgs(parseArgs(["add", "n", "https://x.test/mcp", "-H", "Authorization:"]))).toThrow("nháy đơn")
})

test("CLI add connects right away, and a project server added by the user is approved", async () => {
  const remote = startHttpServer()
  cleanups.push(remote.stop)
  const home = await tempDir("ot-home-")
  const cwd = await tempDir("ot-cwd-")
  const lines: string[] = []
  const run = (...argv: string[]) => runMcpCli(argv, { home, cwd, out: (l) => lines.push(l), err: (l) => lines.push(`ERR ${l}`) })
  expect(await run("add", "api", remote.url, "-s", "project")).toBe(0)
  expect(lines.join(" ")).toContain("● api: http · 2 tool")
  const manager = new McpManager(new ToolRegistry(), { home, cwd, trustFile: path.join(home, "mcp-trust.json") })
  cleanups.push(() => manager.stop())
  await manager.start()
  expect(state(manager, "api").state).toBe("connected")
})

test("prompts, resources, images and lenient output schemas work end to end", async () => {
  const remote = startHttpServer()
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { url: remote.url } })
  await manager.start()
  const s = state(manager, "data")
  expect(s.state).toBe("connected")
  expect(s.resources).toBe(true)
  expect(s.prompts.map((p) => p.name)).toEqual(["ticker_analysis"])
  expect(s.prompts[0]!.arguments).toEqual([
    { name: "ticker", required: true },
    { name: "focus", required: false },
  ])
  expect(manager.allPrompts()[0]).toMatchObject({ server: "data", name: "ticker_analysis" })

  const text = await manager.getPrompt("data", "ticker_analysis", { ticker: "VCB", focus: "biên lãi" })
  expect(text).toBe("Phân tích VCB (trọng tâm: biên lãi)\n\n(the server's suggestion) Tôi sẽ dùng dữ liệu giá.")

  // Các tool resource xuất hiện vì server có cung cấp resource.
  const listed = (await registry.get("list_mcp_resources")!.execute({}, ctx)) as string
  expect(JSON.parse(listed)).toEqual([{ server: "data", uri: "ot://calendar", name: "calendar", description: "Lịch nghỉ lễ", mimeType: "text/plain" }])
  expect(await registry.get("read_mcp_resource")!.execute({ server: "data", uri: "ot://calendar" }, ctx)).toBe("02/09: nghỉ Quốc khánh")

  const shot = await registry.get("mcp__data__screenshot")!.execute({}, ctx)
  expect(shot).toMatchObject({ output: "đã chụp", images: [{ mediaType: "image/png" }] })


  await manager.stop()
  await manager.start([])
  expect(registry.get("list_mcp_resources")).toBeUndefined()
})

test("a tool that breaks its own outputSchema still returns its content (no double run)", async () => {
  const remote = startHttpServer({ sloppy: true })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ s: { url: remote.url } })
  await manager.start()
  expect(state(manager, "s").state).toBe("connected")
  // callTool của SDK sẽ throw ở đây sau khi tool đã chạy xong; chúng ta đọc nội dung.
  expect(await registry.get("mcp__s__price")!.execute({}, ctx)).toBe("giá 25.000")
})

test("a tools/list page over the cap is rejected, not registered", async () => {
  const remote = startHttpServer({ sloppy: true, flood: MAX_MCP_TOOLS })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ s: { url: remote.url } })
  await manager.start()
  const s = state(manager, "s")
  expect(s.state).toBe("failed")
  expect(s.error).toContain(String(MAX_MCP_TOOLS))
  expect(registry.get("mcp__s__price")).toBeUndefined()
})

test("manager add / setEnabled / remove edit mcp.json and reload only what changed", async () => {
  const a = startHttpServer()
  const b = startHttpServer({ token: "tok" })
  cleanups.push(a.stop, b.stop)
  const { manager, home, registry } = await managerWith({ first: { url: a.url } })
  await manager.start()
  const firstTool = registry.get("mcp__first__echo")

  // Giống như bật một mục catalog cần token: secret được lưu, config được gộp, đã kết nối.
  await manager.add("second", { type: "http", url: b.url, headers: { Authorization: "Bearer ${OT_TEST_SECOND}" } }, { OT_TEST_SECOND: "tok" })
  expect(state(manager, "second").state).toBe("connected")
  // Server không bị đụng tới vẫn giữ kết nối của nó (cùng object tool đã đăng ký, không liệt kê lại).
  expect(registry.get("mcp__first__echo")).toBe(firstTool)
  const file = JSON.parse(await readFile(path.join(home, "mcp.json"), "utf8"))
  expect(Object.keys(file.mcpServers)).toEqual(["first", "second"])
  expect(JSON.stringify(file)).not.toContain('"tok"')

  await manager.setEnabled("second", false)
  expect(state(manager, "second").state).toBe("disabled")
  expect(registry.get("mcp__second__echo")).toBeUndefined()
  await manager.setEnabled("second", true)
  expect(state(manager, "second").state).toBe("connected")

  await manager.remove("second")
  expect(manager.status().map((s) => s.name)).toEqual(["first"])
  expect(registry.get("mcp__second__echo")).toBeUndefined()
  expect(Object.keys(JSON.parse(await readFile(path.join(home, "mcp.json"), "utf8")).mcpServers)).toEqual(["first"])
  // Các tool MCP mang theo những gì prompt phê duyệt cần.
  expect(registry.get("mcp__first__screenshot")).toMatchObject({ readOnly: true, displayName: "first · screenshot" })
  expect(registry.get("mcp__first__echo")!.permissionScope).toMatch(/^global:first@[0-9a-f]{16}$/)
})

// --- Server khởi động lại khi đang tải (gói free của Render giết instance giữa lệnh gọi) ---

const newStats = (): CallStats => ({ calls: 0, inFlight: 0, maxInFlight: 0, notes: 0 })

test("calls made while a dropped server restarts wait for it instead of failing at once", async () => {
  const first = startHttpServer()
  const { manager, registry } = await managerWith({ data: { type: "http", url: first.url } })
  await manager.start()
  expect(state(manager, "data").state).toBe("connected")
  // Một subagent giữ định nghĩa này từ trước khi rớt kết nối.
  const echo = registry.get("mcp__data__echo")!
  first.stop()

  const started = Date.now()
  const pending = echo.execute({ text: "vẫn chạy" }, ctx)
  await Bun.sleep(400)
  // Các tool vẫn được đăng ký trong khi kết nối lại: model vẫn có thể gọi chúng.
  expect(registry.get("mcp__data__echo")).toBeDefined()
  const again = startHttpServer({ port: first.port })
  cleanups.push(again.stop)

  const result = await pending
  expect(typeof result === "string" ? result : result.output).toContain("vẫn chạy")
  expect(Date.now() - started).toBeGreaterThanOrEqual(400)
  expect(state(manager, "data").state).toBe("connected")
}, 20_000)

test("reconnect keeps trying past the old five-attempt budget", async () => {
  const first = startHttpServer()
  const { manager } = await managerWith({ data: { type: "http", url: first.url } })
  ;(manager as unknown as { opts: { reconnectDelaysMs: number[] } }).opts.reconnectDelaysMs = [30]
  await manager.start()
  const states: string[] = []
  manager.onChange((all) => states.push(all.find((s) => s.name === "data")!.error ?? ""))
  // Ép việc rớt kết nối được nhận ra: kết nối đã chết làm lệnh gọi tiếp theo thất bại.
  first.stop()
  void manager.toolsOf("data")[0]!.execute({ text: "x" }, ctx).catch(() => {})
  // Chờ các lần thử, không chờ một khoảng thời gian cố định: mỗi lần thử thất bại còn tốn một lần
  // kết nối bị từ chối (~100 ms trên Windows), nên 600 ms chỉ đủ cho khoảng năm lần.
  const pastBudget = () => states.some((e) => /thử lại lần ([6-9]|\d\d)/.test(e))
  for (let i = 0; i < 200 && !pastBudget(); i++) await Bun.sleep(50)
  expect(pastBudget()).toBe(true)
  const again = startHttpServer({ port: first.port })
  cleanups.push(again.stop)
  for (let i = 0; i < 100 && state(manager, "data").state !== "connected"; i++) await Bun.sleep(50)
  expect(state(manager, "data").state).toBe("connected")
}, 20_000)

test("a read-only call is retried after a 502 page; a write call is not, and the model never sees the HTML", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()

  remote.failCalls.count = 1
  const ok = await registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)
  expect(typeof ok === "string" ? ok : ok.output).toContain("waited 1")
  expect(stats.calls).toBe(1)

  remote.failCalls.count = 3
  const failed = await errorOf(Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)))
  expect(failed).toContain("HTTP 502")
  expect(failed).toContain("Retried 2 times")
  remote.failCalls.count = 0

  remote.failCalls.count = 1
  const write = await errorOf(Promise.resolve(registry.get("mcp__data__note")!.execute({ text: "a" }, ctx)))
  expect(write).toContain("HTTP 502")
  expect(write).toContain("not retried automatically")
  expect(write).not.toContain("<html")
  expect(write.length).toBeLessThan(400)
  expect(remote.failCalls.count).toBe(0)
  expect(stats.notes).toBe(0)
  // Bản thân kết nối vẫn ổn sau một lỗi 502: lần ghi tiếp theo đi qua được.
  const saved = await registry.get("mcp__data__note")!.execute({ text: "b" }, ctx)
  expect(typeof saved === "string" ? saved : saved.output).toContain("saved b")
}, 20_000)

test("after three connection failures calls are refused without being sent, then one tests the server", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  const clock = { now: 1_000 }
  const opts = (manager as unknown as { opts: { callRetryDelaysMs: number[]; breakerOpenMs: number; breakerNow: () => number } }).opts
  opts.callRetryDelaysMs = []
  opts.breakerOpenMs = 60_000
  opts.breakerNow = () => clock.now
  await manager.start()
  const slow = () => Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx))

  remote.failCalls.count = 10
  for (let i = 0; i < 3; i++) expect(await errorOf(slow())).toContain("HTTP 502")
  expect(remote.failCalls.count).toBe(7)

  const refused = await errorOf(slow())
  expect(refused).toContain("was not sent")
  expect(refused).toContain("state what is missing")
  // Đường ghi cũng bị từ chối, và không có gì tới được server.
  expect(await errorOf(Promise.resolve(registry.get("mcp__data__note")!.execute({ text: "a" }, ctx)))).toContain("was not sent")
  expect(remote.failCalls.count).toBe(7)

  // Một lần test thất bại sẽ mở nó lại.
  clock.now += 60_000
  expect(await errorOf(slow())).toContain("HTTP 502")
  expect(remote.failCalls.count).toBe(6)
  expect(await errorOf(slow())).toContain("was not sent")

  // Một lần test thành công sẽ đóng nó.
  remote.failCalls.count = 0
  clock.now += 60_000
  expect(await slow()).toBeDefined()
  expect(await slow()).toBeDefined()
  expect(stats.calls).toBe(2)
}, 20_000)

test("rate limits do not trip the breaker", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = []
  await manager.start()
  Object.assign(remote.failCalls, { count: 4, status: 429, body: { error: "rate_limited", retry_after: 45 } })
  for (let i = 0; i < 4; i++) expect(await errorOf(Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)))).toContain("HTTP 429")
  expect(remote.failCalls.count).toBe(0)
  expect(await registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)).toBeDefined()
}, 20_000)

test("a rate limit between connection failures shows the server is up", async () => {
  const remote = startHttpServer({ stats: newStats() })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = []
  await manager.start()
  const slow = () => Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx))
  Object.assign(remote.failCalls, { count: 2, status: 502, body: undefined })
  for (let i = 0; i < 2; i++) await errorOf(slow())
  Object.assign(remote.failCalls, { count: 1, status: 429, body: { error: "rate_limited", retry_after: 45 } })
  expect(await errorOf(slow())).toContain("HTTP 429")
  Object.assign(remote.failCalls, { count: 1, status: 502, body: undefined })
  expect(await errorOf(slow())).toContain("HTTP 502")
  expect(await slow()).toBeDefined()
}, 20_000)

test("two failures and an answer start the count again", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = []
  await manager.start()
  const slow = () => Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx))
  for (let round = 0; round < 2; round++) {
    remote.failCalls.count = 2
    for (let i = 0; i < 2; i++) expect(await errorOf(slow())).toContain("HTTP 502")
    expect(await slow()).toBeDefined()
  }
}, 20_000)

test("a server that stays down trips the breaker through the wait for a reconnect", async () => {
  const remote = startHttpServer({ stats: newStats() })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url, startupTimeoutMs: 150 } })
  const opts = (manager as unknown as { opts: { callRetryDelaysMs: number[]; breakerOpenMs: number } }).opts
  opts.callRetryDelaysMs = []
  opts.breakerOpenMs = 600_000
  await manager.start()
  remote.down.status = 502
  const errors: string[] = []
  for (let i = 0; i < 8; i++) {
    errors.push(await errorOf(Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx))))
    if (errors.at(-1)!.includes("was not sent")) break
  }
  expect(errors.at(-1)).toContain("was not sent")
  expect(errors.length).toBeLessThanOrEqual(4)
  expect(errors.some((e) => e.includes("did not reconnect"))).toBe(true)
}, 20_000)

test("a reconnect lets a call test the server before the period ends", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  const opts = (manager as unknown as { opts: { callRetryDelaysMs: number[]; breakerOpenMs: number } }).opts
  opts.callRetryDelaysMs = []
  opts.breakerOpenMs = 600_000
  await manager.start()
  const slow = () => Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx))
  remote.failCalls.count = 3
  for (let i = 0; i < 3; i++) await errorOf(slow())
  expect(await errorOf(slow())).toContain("was not sent")
  await manager.restart("data")
  expect(await slow()).toBeDefined()
}, 20_000)

test("a 429 with retry_after: a read-only call waits that long, not the fixed back-off", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  Object.assign(remote.failCalls, { count: 1, status: 429, body: { error: "rate_limited", retry_after: 1 } })
  const started = Date.now()
  const ok = await registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)
  expect(typeof ok === "string" ? ok : ok.output).toContain("waited 1")
  expect(Date.now() - started).toBeGreaterThanOrEqual(900)
  expect(stats.calls).toBe(1)
  expect(state(manager, "data").state).toBe("connected")
}, 20_000)

test("a retry_after over 30s fails at once and says how long to wait; a write is never retried", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  Object.assign(remote.failCalls, { count: 3, status: 429, body: { error: "rate_limited", retry_after: 45 } })
  const started = Date.now()
  const error = await errorOf(Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)))
  expect(Date.now() - started).toBeLessThan(1000)
  expect(error).toContain("is rate-limited (HTTP 429)")
  expect(error).toContain("wait 45 seconds")
  expect(remote.failCalls.count).toBe(2)

  Object.assign(remote.failCalls, { count: 3, status: 429, body: { error: "rate_limited", retry_after: 1 } })
  const write = await errorOf(Promise.resolve(registry.get("mcp__data__note")!.execute({ text: "a" }, ctx)))
  expect(write).toContain("not retried automatically")
  expect(write).toContain("refused before running it")
  expect(remote.failCalls.count).toBe(2)
  expect(stats.notes).toBe(0)
}, 20_000)

test("a 429 without a retry_after body keeps the usual short back-off", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  remote.failCalls.count = 1
  remote.failCalls.status = 429
  const started = Date.now()
  const ok = await registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)
  expect(typeof ok === "string" ? ok : ok.output).toContain("waited 1")
  expect(Date.now() - started).toBeLessThan(900)
  expect(stats.calls).toBe(1)
}, 20_000)

test("quota_exceeded is not retried, on a tool call or on initialize", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  Object.assign(remote.failCalls, { count: 3, status: 429, body: { error: "quota_exceeded", retry_after: 3600 } })
  const error = await errorOf(Promise.resolve(registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)))
  expect(error).toContain("daily quota is exhausted")
  expect(error).not.toContain("quota_exceeded")
  expect(remote.failCalls.count).toBe(2)
  expect(stats.calls).toBe(0)

  const blocked = startHttpServer({ failFirst: { count: 1, status: 429, body: '{"error":"quota_exceeded","retry_after":3600}' } })
  cleanups.push(blocked.stop)
  const second = await managerWith({ q: { type: "http", url: blocked.url } })
  await second.manager.start()
  // Một lần retry lẽ ra đã kết nối được: lần initialize thứ hai không bị từ chối.
  expect(state(second.manager, "q").state).toBe("failed")
}, 20_000)

test("a 503 server_busy with retry_after is retried without a reconnect", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  const seen: string[] = []
  manager.onChange((all) => seen.push(all.find((s) => s.name === "data")!.state))
  Object.assign(remote.failCalls, { count: 1, status: 503, body: { error: "server_busy", retry_after: 1 } })
  const ok = await registry.get("mcp__data__slow")!.execute({ ms: 1 }, ctx)
  expect(typeof ok === "string" ? ok : ok.output).toContain("waited 1")
  expect(seen).not.toContain("connecting")
}, 20_000)

test("parallel calls share one retry_after cooldown instead of each spending retries on it", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  Object.assign(remote.failCalls, { count: 1, status: 429, body: { error: "rate_limited", retry_after: 1 } })
  const slow = registry.get("mcp__data__slow")!
  const started = Date.now()
  const first = slow.execute({ ms: 1 }, ctx)
  await Bun.sleep(150)
  // Lỗi 429 đã quay lại: lệnh gọi này chờ hết cùng khoảng tạm dừng thay vì đi thẳng vào.
  const later = await slow.execute({ ms: 1 }, ctx)
  expect(typeof later === "string" ? later : later.output).toContain("waited 1")
  expect(Date.now() - started).toBeGreaterThanOrEqual(900)
  await first
  expect(stats.calls).toBe(2)
  expect(remote.failCalls.count).toBe(0)
}, 20_000)

test("the server dies with calls in flight: read-only calls finish after it is back, a write fails fast", async () => {
  const stats = newStats()
  const first = startHttpServer({ stats })
  const { manager, registry } = await managerWith({ data: { type: "http", url: first.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  const slow = registry.get("mcp__data__slow")!
  const note = registry.get("mcp__data__note")!
  const reads = Array.from({ length: 3 }, () => slow.execute({ ms: 500 }, ctx))
  const write = errorOf(Promise.resolve(note.execute({ text: "a", ms: 500 }, ctx)))
  await Bun.sleep(100)
  first.stop()
  const writeError = await Promise.race([write, Bun.sleep(3000).then(() => "(hang)")])
  expect(writeError).toContain("temporary error")
  expect(writeError).toContain("not retried automatically")
  const again = startHttpServer({ port: first.port, stats })
  cleanups.push(again.stop)
  const results = await Promise.all(reads)
  for (const r of results) expect(typeof r === "string" ? r : r.output).toContain("waited 500")
}, 20_000)

test("a host answering 502 to everything while it restarts: calls wait for one reconnect, then succeed", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  const slow = registry.get("mcp__data__slow")!
  remote.down.status = 502
  const calls = Array.from({ length: 3 }, () => slow.execute({ ms: 1 }, ctx))
  await Bun.sleep(800)
  // Chỉ riêng các lần retry (20ms + 20ms) đã qua từ lâu: các lệnh gọi đang chờ việc kết nối lại.
  expect(state(manager, "data").state).not.toBe("connected")
  remote.down.status = 0
  const results = await Promise.all(calls)
  for (const r of results) expect(typeof r === "string" ? r : r.output).toContain("waited 1")
  expect(stats.calls).toBe(3)
}, 20_000)

test("an error the tool reports itself is returned once, even when its text looks like a network error", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url } })
  ;(manager as unknown as { opts: { callRetryDelaysMs: number[] } }).opts.callRetryDelaysMs = [20, 20]
  await manager.start()
  const seen: string[] = []
  manager.onChange((all) => seen.push(all.find((s) => s.name === "data")!.state))
  const error = await errorOf(Promise.resolve(registry.get("mcp__data__upstream_down")!.execute({}, ctx)))
  expect(error).toContain("ECONNRESET")
  expect(stats.calls).toBe(1)
  expect(seen).not.toContain("connecting")
  expect(state(manager, "data").state).toBe("connected")
})

test("an eval breaker counts HTTP failures, not MCP isError results", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const home = await tempDir("ot-eval-breaker-home-")
  const cwd = await tempDir("ot-eval-breaker-cwd-")
  await writeFile(path.join(home, "mcp.json"), JSON.stringify({ mcpServers: { data: { type: "http", url: remote.url } } }))
  const registry = new ToolRegistry()
  const events: string[] = []
  const manager = new McpManager(registry, { home, cwd, trustFile: path.join(home, "trust.json"), breakerThreshold: 2, callRetryDelaysMs: [], onBreakerEvent: (_server, event) => events.push(event) })
  cleanups.push(() => manager.stop())
  await manager.start()
  const unavailable = registry.get("mcp__data__upstream_down")!
  for (let i = 0; i < 3; i++) expect(await errorOf(Promise.resolve(unavailable.execute({}, ctx)))).toContain("ECONNRESET")
  expect(events).toEqual([])
  expect(stats.calls).toBe(3)
  Object.assign(remote.failCalls, { count: 3, status: 503 })
  const echo = registry.get("mcp__data__echo")!
  expect(await errorOf(Promise.resolve(echo.execute({ text: "one" }, ctx)))).toContain("HTTP 503")
  expect(await errorOf(Promise.resolve(echo.execute({ text: "two" }, ctx)))).toContain("HTTP 503")
  expect(await errorOf(Promise.resolve(echo.execute({ text: "blocked" }, ctx)))).toContain("this call was not sent")
  expect(remote.failCalls.count).toBe(1)
  expect(events).toEqual(["opened", "refused"])
}, 20_000)

test("tool calls to one server are capped at maxConcurrent (default 4), the rest queue", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry, home } = await managerWith({ data: { type: "http", url: remote.url } })
  await manager.start()
  const slow = registry.get("mcp__data__slow")!
  await Promise.all(Array.from({ length: 7 }, () => slow.execute({ ms: 80 }, ctx)))
  expect(stats.calls).toBe(7)
  expect(stats.maxInFlight).toBe(4)

  await writeFile(path.join(home, "mcp.json"), JSON.stringify({ mcpServers: { data: { type: "http", url: remote.url, maxConcurrent: 2 } } }))
  await manager.reload()
  stats.maxInFlight = 0
  const slow2 = registry.get("mcp__data__slow")!
  await Promise.all(Array.from({ length: 5 }, () => slow2.execute({ ms: 80 }, ctx)))
  expect(stats.maxInFlight).toBe(2)
}, 20_000)

test("a queued call can be cancelled before it reaches the server", async () => {
  const stats = newStats()
  const remote = startHttpServer({ stats })
  cleanups.push(remote.stop)
  const { manager, registry } = await managerWith({ data: { type: "http", url: remote.url, maxConcurrent: 1 } })
  await manager.start()
  const slow = registry.get("mcp__data__slow")!
  const running = slow.execute({ ms: 300 }, ctx)
  const abort = new AbortController()
  const queued = errorOf(Promise.resolve(slow.execute({ ms: 1 }, { signal: abort.signal, callId: "c2" })))
  await Bun.sleep(50)
  abort.abort()
  expect(await queued).toContain("Cancelled")
  await running
  expect(stats.calls).toBe(1)
}, 20_000)
