#!/usr/bin/env bun
/**
 * MCP server (stdio) tối giản — mẫu cho các data server của OpenTrading.
 *
 *   bun examples/mcp-demo/server.ts
 *
 * Các quy ước nên làm theo:
 * - Mô tả từng tool cho model, bằng tiếng Việt nếu model cần trả lời bằng tiếng Việt.
 * - Đánh dấu các tool tra cứu dữ liệu `readOnlyHint: true` để OpenTrading có thể chạy chúng song song.
 * - Báo lỗi bằng `isError: true` kèm thông điệp dễ đọc; model sẽ thấy thông điệp đó.
 * - Không bao giờ ghi ra stdout ngoài đường transport (stdout là kênh giao thức);
 *   dùng console.error để ghi log.
 * - `instructions` cho model biết cách dùng server nói chung (OpenTrading đưa chúng vào
 *   system prompt, giới hạn 2048 ký tự).
 * - `_meta["anthropic/searchHint"]` thêm các từ mà tool search sẽ khớp (ví dụ thuật ngữ tiếng Việt
 *   cho một mô tả tiếng Anh); `_meta["anthropic/alwaysLoad"]: true` giữ một tool cốt lõi không
 *   bị hoãn nạp (deferral).
 */
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js"
import { StdioServerTransport } from "@modelcontextprotocol/sdk/server/stdio.js"
import { z } from "zod"

const server = new McpServer(
  { name: "opentrading-demo", version: "0.1.0" },
  { instructions: "Server demo: echo để thử kết nối, add để cộng số, ghi_chu để lưu ghi chú." },
)

server.registerTool(
  "echo",
  {
    description: "Trả lại nguyên văn đoạn text được gửi vào. Dùng để kiểm tra kết nối.",
    inputSchema: { text: z.string().describe("Nội dung cần trả lại") },
    annotations: { readOnlyHint: true },
    _meta: { "anthropic/searchHint": "lap lai van ban | repeat ping" },
  },
  async ({ text }) => ({ content: [{ type: "text", text }] }),
)

server.registerTool(
  "add",
  {
    description: "Cộng hai số và trả về kết quả.",
    inputSchema: { a: z.number(), b: z.number() },
    annotations: { readOnlyHint: true },
    _meta: { "anthropic/alwaysLoad": true },
  },
  async ({ a, b }) => ({ content: [{ type: "text", text: String(a + b) }] }),
)

server.registerTool(
  "fail",
  {
    description: "Luôn báo lỗi. Dùng để kiểm tra cách harness xử lý lỗi từ tool.",
    annotations: { readOnlyHint: true },
  },
  async () => ({ isError: true, content: [{ type: "text", text: "Nguồn dữ liệu demo đang lỗi (cố ý)." }] }),
)

// Một tool làm thay đổi gì đó (không có readOnlyHint): OpenTrading hỏi người dùng trước khi chạy.
const notes: string[] = []
server.registerTool(
  "ghi_chu",
  {
    description: "Lưu một ghi chú vào sổ tay demo. Ví dụ về tool ghi: OpenTrading hỏi người dùng trước khi chạy.",
    inputSchema: { noi_dung: z.string().describe("Nội dung ghi chú") },
  },
  async ({ noi_dung }) => {
    notes.push(noi_dung)
    return { content: [{ type: "text", text: `Đã lưu ghi chú #${notes.length}.` }] }
  },
)

// Prompts là các quy trình làm sẵn: OpenTrading hiển thị chúng dưới dạng slash command
// (`/demo:phan_tich VCB`) và gửi đoạn text bên dưới như tin nhắn của người dùng.
server.registerPrompt(
  "phan_tich",
  {
    description: "Phân tích nhanh một mã cổ phiếu",
    argsSchema: { ma: z.string().describe("Mã cổ phiếu, ví dụ VCB"), goc_nhin: z.string().optional().describe("Trọng tâm phân tích") },
  },
  ({ ma, goc_nhin }) => ({
    messages: [
      {
        role: "user",
        content: { type: "text", text: `Phân tích nhanh mã ${ma.toUpperCase()}${goc_nhin ? `, trọng tâm: ${goc_nhin}` : ""}. Nêu nguồn và thời điểm dữ liệu.` },
      },
    ],
  }),
)

await server.connect(new StdioServerTransport())
console.error("opentrading-demo MCP server đang chạy (stdio)")
