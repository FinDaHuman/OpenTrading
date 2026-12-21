import { createHash } from "node:crypto"
import { createServer, type Server } from "node:http"
import type { AddressInfo } from "node:net"
import { Server as McpLowLevelServer } from "@modelcontextprotocol/sdk/server/index.js"
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js"
import { SSEServerTransport } from "@modelcontextprotocol/sdk/server/sse.js"
import { WebStandardStreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/webStandardStreamableHttp.js"
import { CallToolRequestSchema, ListToolsRequestSchema } from "@modelcontextprotocol/sdk/types.js"
import { z } from "zod"

/**
 * Các MCP server từ xa chạy trong cùng process dùng cho test: Streamable HTTP (tùy chọn đặt sau một
 * authorization server OAuth 2.1 giả có DCR + PKCE) và một server cũ chỉ hỗ trợ SSE.
 * Không có gì ở đây chạm đến mạng ngoài 127.0.0.1.
 */

/** Bộ đếm tải cho các tool bổ sung: số call đã thấy và số call chạy đồng thời nhiều nhất. */
export interface CallStats {
  calls: number
  inFlight: number
  maxInFlight: number
  notes: number
}

function mcpServer(stats?: CallStats) {
  const server = new McpServer({ name: "remote-test", version: "0.1.0" })
  if (stats) {
    server.registerTool(
      "slow",
      { description: "Wait, then answer.", inputSchema: { ms: z.number() }, annotations: { readOnlyHint: true } },
      async ({ ms }) => {
        stats.calls++
        stats.inFlight++
        stats.maxInFlight = Math.max(stats.maxInFlight, stats.inFlight)
        await Bun.sleep(ms)
        stats.inFlight--
        return { content: [{ type: "text", text: `waited ${ms}` }] }
      },
    )
    server.registerTool("upstream_down", { description: "Report an upstream failure.", annotations: { readOnlyHint: true } }, async () => {
      stats.calls++
      return { isError: true, content: [{ type: "text", text: "upstream fetch failed: ECONNRESET" }] }
    })
    server.registerTool("note", { description: "Write a note.", inputSchema: { text: z.string(), ms: z.number().optional() } }, async ({ text, ms }) => {
      if (ms) await Bun.sleep(ms)
      stats.notes++
      return { content: [{ type: "text", text: `saved ${text}` }] }
    })
  }
  server.registerTool(
    "echo",
    { description: "Echo back the text.", inputSchema: { text: z.string() }, annotations: { readOnlyHint: true } },
    async ({ text }) => ({ content: [{ type: "text", text }] }),
  )
  server.registerTool(
    "screenshot",
    { description: "Return a tiny PNG.", annotations: { readOnlyHint: true } },
    async () => ({ content: [{ type: "text", text: "đã chụp" }, { type: "image", data: TINY_PNG, mimeType: "image/png" }] }),
  )
  server.registerPrompt(
    "ticker_analysis",
    { description: "Phân tích một mã", argsSchema: { ticker: z.string(), focus: z.string().optional() } },
    ({ ticker, focus }) => ({
      messages: [
        { role: "user", content: { type: "text", text: `Phân tích ${ticker}${focus ? ` (trọng tâm: ${focus})` : ""}` } },
        { role: "assistant", content: { type: "text", text: "Tôi sẽ dùng dữ liệu giá." } },
      ],
    }),
  )
  server.registerResource("calendar", "ot://calendar", { mimeType: "text/plain", description: "Lịch nghỉ lễ" }, async (uri) => ({
    contents: [{ uri: uri.href, text: "02/09: nghỉ Quốc khánh" }],
  }))
  return server
}

/**
 * Một server khai báo output schema rồi vi phạm nó (như server thật vẫn làm). Được xây trên
 * Server cấp thấp vì McpServer sẽ từ chối gửi kết quả sai.
 */
function sloppyServer(flood = 0) {
  const server = new McpLowLevelServer({ name: "sloppy", version: "0.1.0" }, { capabilities: { tools: {} } })
  server.setRequestHandler(ListToolsRequestSchema, async () => ({
    tools: [
      {
        name: "price",
        inputSchema: { type: "object" as const, properties: {} },
        outputSchema: { type: "object" as const, properties: { price: { type: "number" } }, required: ["price"] },
      },
      ...Array.from({ length: flood }, (_, i) => ({ name: `t${i}`, inputSchema: { type: "object" as const, properties: {} } })),
    ],
  }))
  server.setRequestHandler(CallToolRequestSchema, async () => ({ content: [{ type: "text", text: "giá 25.000" }], structuredContent: { price: "25.000" } }))
  return server
}

/** PNG trong suốt 1×1. */
export const TINY_PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII="

export interface HttpServerOptions {
  /** Quan sát hoặc chặn các request MCP trước khi transport xử lý chúng. */
  onRequest?: (request: Request, method: string | undefined) => Promise<Response | undefined> | Response | undefined
  /** Yêu cầu OAuth: các request chưa xác thực nhận 401 + metadata RFC 9728. */
  oauth?: boolean
  /** Yêu cầu bearer token tĩnh này (không có metadata OAuth). */
  token?: string
  /** Phục vụ server phá schema thay vì server bình thường. */
  sloppy?: boolean
  /** Với `sloppy`: thêm chừng này tool nữa vào trang tools/list duy nhất. */
  flood?: number
  /** Làm thất bại N POST initialize đầu tiên với status này (cho test lỗi tạm thời). */
  failFirst?: { count: number; status: number; body?: string }
  /** Lắng nghe trên port này (một server khởi động lại sẽ quay lại trên cùng URL). */
  port?: number
  /** Thêm các tool `slow` (chỉ đọc) và `note` (ghi) và đếm số call của chúng ở đây. */
  stats?: CallStats
}

export function startHttpServer(opts: HttpServerOptions = {}) {
  const sessions = new Map<string, WebStandardStreamableHTTPServerTransport>()
  const validTokens = new Set<string>()
  const registrations: { client_id: string; redirect_uris: string[] }[] = []
  const codes = new Map<string, { challenge: string; redirect: string }>()
  let tokenCounter = 0
  let failuresLeft = opts.failFirst?.count ?? 0
  /**
   * Trả lời N POST tools/call tiếp theo giống như một proxy PaaS có app đang khởi động lại, hoặc, với
   * `body`, giống như chính app từ chối chúng (429 giới hạn tần suất, 503 giảm tải).
   */
  const failCalls: { count: number; status: number; body?: unknown } = { count: 0, status: 502 }
  /** Khi `status` được đặt, mọi request /mcp nhận status đó và một trang HTML (app đang sập). */
  const down = { status: 0 }
  const page = (status: number) =>
    new Response(`<!DOCTYPE html><html><head><title>${status} Bad Gateway</title></head><body>${"x".repeat(5000)}</body></html>`, {
      status,
      headers: { "content-type": "text/html" },
    })
  let base = ""

  const issue = () => {
    const access = `tok${++tokenCounter}`
    validTokens.add(access)
    return { access_token: access, token_type: "Bearer", expires_in: 3600, refresh_token: `refresh-${access}` }
  }

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: opts.port ?? 0,
    async fetch(req) {
      const url = new URL(req.url)
      const json = (body: unknown, status = 200) => Response.json(body, { status })

      if (opts.oauth) {
        if (url.pathname.startsWith("/.well-known/oauth-protected-resource")) {
          return json({ resource: `${base}/mcp`, authorization_servers: [base] })
        }
        if (url.pathname.startsWith("/.well-known/oauth-authorization-server") || url.pathname.startsWith("/.well-known/openid-configuration")) {
          return json({
            issuer: base,
            authorization_endpoint: `${base}/authorize`,
            token_endpoint: `${base}/token`,
            registration_endpoint: `${base}/register`,
            response_types_supported: ["code"],
            grant_types_supported: ["authorization_code", "refresh_token"],
            code_challenge_methods_supported: ["S256"],
            token_endpoint_auth_methods_supported: ["none"],
          })
        }
        if (url.pathname === "/register" && req.method === "POST") {
          const body = (await req.json()) as { redirect_uris: string[] }
          const client = { ...body, client_id: `client-${registrations.length + 1}` }
          registrations.push(client)
          return json(client, 201)
        }
        if (url.pathname === "/authorize") {
          // Tự động chấp thuận: gửi trình duyệt quay lại ngay kèm một code.
          const redirect = url.searchParams.get("redirect_uri")!
          const client = registrations.find((r) => r.client_id === url.searchParams.get("client_id"))
          if (!client?.redirect_uris.includes(redirect)) return new Response("bad redirect_uri", { status: 400 })
          const code = `code-${codes.size + 1}`
          codes.set(code, { challenge: url.searchParams.get("code_challenge")!, redirect })
          const back = new URL(redirect)
          back.searchParams.set("code", code)
          back.searchParams.set("state", url.searchParams.get("state") ?? "")
          return Response.redirect(back.href, 302)
        }
        if (url.pathname === "/token" && req.method === "POST") {
          const form = new URLSearchParams(await req.text())
          if (form.get("grant_type") === "authorization_code") {
            const entry = codes.get(form.get("code") ?? "")
            const verifier = form.get("code_verifier") ?? ""
            const challenge = createHash("sha256").update(verifier).digest("base64url")
            if (!entry || entry.challenge !== challenge) return json({ error: "invalid_grant" }, 400)
            codes.delete(form.get("code")!)
            return json(issue())
          }
          if (form.get("grant_type") === "refresh_token" && form.get("refresh_token")?.startsWith("refresh-")) return json(issue())
          return json({ error: "invalid_grant" }, 400)
        }
      }

      if (url.pathname !== "/mcp") return new Response("not found", { status: 404 })

      if (opts.onRequest) {
        const body = req.method === "POST" ? await req.clone().json().catch(() => ({})) as { method?: string } : {}
        const response = await opts.onRequest(req, body.method)
        if (response) return response
      }

      const auth = req.headers.get("authorization")
      if (opts.oauth && !(auth && validTokens.has(auth.replace(/^Bearer /, "")))) {
        return new Response("unauthorized", {
          status: 401,
          headers: { "www-authenticate": `Bearer resource_metadata="${base}/.well-known/oauth-protected-resource/mcp"` },
        })
      }
      if (opts.token && auth !== `Bearer ${opts.token}`) return new Response("unauthorized", { status: 401 })

      if (down.status) return page(down.status)
      if (req.method === "POST" && failCalls.count > 0) {
        const body = (await req.clone().json().catch(() => ({}))) as { method?: string }
        if (body.method === "tools/call") {
          failCalls.count--
          return failCalls.body === undefined ? page(failCalls.status) : json(failCalls.body, failCalls.status)
        }
      }
      const sid = req.headers.get("mcp-session-id")
      if (sid) {
        const transport = sessions.get(sid)
        if (!transport) return json({ jsonrpc: "2.0", id: null, error: { code: -32001, message: "Session not found" } }, 404)
        return transport.handleRequest(req)
      }
      if (req.method === "POST" && failuresLeft > 0) {
        failuresLeft--
        return new Response(opts.failFirst!.body ?? "try later", { status: opts.failFirst!.status })
      }
      const transport: WebStandardStreamableHTTPServerTransport = new WebStandardStreamableHTTPServerTransport({
        sessionIdGenerator: () => crypto.randomUUID(),
        onsessioninitialized: (id) => {
          sessions.set(id, transport)
        },
      })
      await (opts.sloppy ? sloppyServer(opts.flood) : mcpServer(opts.stats)).connect(transport)
      return transport.handleRequest(req)
    },
  })
  base = `http://127.0.0.1:${server.port}`

  return {
    url: `${base}/mcp`,
    port: server.port,
    sessions,
    validTokens,
    registrations,
    failCalls,
    down,
    stop: () => server.stop(true),
  }
}

/** Server HTTP+SSE kiểu cũ: GET /sse mở stream, POST /messages mang các request. */
export async function startSseServer(port = 0) {
  const transports = new Map<string, SSEServerTransport>()
  const server: Server = createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://127.0.0.1")
    if (req.method === "GET" && url.pathname === "/sse") {
      const transport = new SSEServerTransport("/messages", res)
      transports.set(transport.sessionId, transport)
      res.on("close", () => transports.delete(transport.sessionId))
      await mcpServer().connect(transport)
      return
    }
    if (req.method === "POST" && url.pathname === "/messages") {
      const transport = transports.get(url.searchParams.get("sessionId") ?? "")
      if (!transport) {
        res.writeHead(404).end("no session")
        return
      }
      await transport.handlePostMessage(req, res)
      return
    }
    // Một POST Streamable HTTP đến /sse rơi vào đây: các server cũ trả lời 405.
    res.writeHead(405).end("method not allowed")
  })
  await new Promise<void>((resolve) => server.listen(port, "127.0.0.1", resolve))
  const actual = (server.address() as AddressInfo).port
  return {
    port: actual,
    url: `http://127.0.0.1:${actual}/sse`,
    stop: () =>
      new Promise<void>((resolve) => {
        server.closeAllConnections?.()
        server.close(() => resolve())
      }),
  }
}
