/**
 * Ultradesk hoạt động mà không cần API key: TUI, engine, subagents và các thẻ thật, với
 * một model theo kịch bản thay cho provider.
 *
 *   bun scripts/dev/desk-demo.tsx
 *
 * Sau đó gõ, ví dụ:  ultradesk so sánh FPT, MWG, VNM, HPG, VCB, ACB theo ROE
 * và nhấn enter trên thẻ phê duyệt. Lần chạy diễn ra trong thẻ chat và trong /desk.
 *
 * An toàn: state nằm trong một OPENTRADING_HOME tạm mới tạo (không bao giờ là ~/.opentrading), các biến
 * chứa key của provider bị xoá, và mọi request mạng trừ provider giả đều bị từ chối, nên
 * script này không bao giờ tiêu tốn key thật hay chạm tới server thật. Các con số là ngẫu nhiên.
 */
import { mkdtemp } from "node:fs/promises"
import os from "node:os"
import path from "node:path"

const home = await mkdtemp(path.join(os.tmpdir(), "opentrading-desk-demo-"))
process.env.OPENTRADING_HOME = home
for (const name of Object.keys(process.env)) if (/(API_?KEY|TOKEN|SECRET)$/i.test(name)) delete process.env[name]

const { installFakeModel, MODEL } = await import("./desk-demo-model")
installFakeModel()
const { setKey } = await import("../../src/core/auth")
const { saveConfig } = await import("../../src/core/config")
await setKey("nvidia", "demo-key-khong-dung-duoc")
await saveConfig({ provider: "nvidia", model: MODEL, desk: { staggerMs: 300 } } as never)

console.log(`Ultradesk demo · OPENTRADING_HOME=${home}`)
console.log("Gõ: ultradesk so sánh FPT, MWG, VNM, HPG, VCB, ACB theo ROE  → enter trên thẻ duyệt.")
await new Promise((r) => setTimeout(r, 1200))
const { startTui } = await import("../../src/tui/main")
await startTui(undefined)
