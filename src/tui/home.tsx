import os from "node:os"
import { For, Show } from "solid-js"
import { logo } from "./logo"
import { state } from "./state"
import { color } from "./theme"

const TIPS = [
  ["/connect", "nhập API key: Groq, Gemini, NVIDIA, OpenAI…"],
  ["/model", "chọn model"],
  ["/profile", "hồ sơ nhà đầu tư của bạn"],
  ["/mcp", "kết nối nguồn dữ liệu (MCP)"],
  ["/skills", "skill phân tích"],
  ["/help", "tất cả lệnh"],
]

/** `~` thay cho thư mục home, để dòng workspace ngắn gọn. */
export function shortPath(p: string, home = os.homedir()) {
  const lower = (s: string) => (process.platform === "win32" ? s.toLowerCase() : s)
  return lower(p).startsWith(lower(home)) && /^[\\/]?$/.test(p.charAt(home.length)) ? `~${p.slice(home.length)}` : p
}

/** `workspace`: nơi agent đọc và ghi; `fallback`: lý do nó không phải thư mục mà ta đã mở. */
export function Home(props: { workspace?: string; fallback?: string }) {
  return (
    // Co lại (và bị cắt) khi danh sách lệnh cần chỗ, không bao giờ ngược lại.
    <box flexGrow={1} flexShrink={1} minHeight={0} overflow="hidden" flexDirection="column" alignItems="center" justifyContent="center">
      {/* Thẻ nền đặc để dải băng động bao quanh wordmark thay vì chạy xuyên qua nó. */}
      {/* flexShrink 0: khi danh sách "/" chiếm chỗ, box bên ngoài cắt thẻ này
          thay vì ép các dòng của nó đè lên nhau ("/modelct"). */}
      <box
        flexShrink={0}
        flexDirection="column"
        alignItems="center"
        backgroundColor={color.bg}
        paddingLeft={4}
        paddingRight={4}
        paddingTop={1}
        paddingBottom={1}
      >
        <For each={logo.left}>
          {(row, i) => (
            <text>
              <span style={{ fg: color.tx }}>{row}</span>
              <span style={{ fg: color.tang }}>{"  " + logo.right[i()]}</span>
            </text>
          )}
        </For>
        <text marginTop={1}>
          <span style={{ fg: color.tang }}>{"▲ "}</span>
          <span style={{ fg: color.tx2 }}>Harness AI phân tích chứng khoán Việt Nam</span>
        </text>
        <text fg={color.tx3}>
          {(() => {
            const live = state.mcp.filter((s) => s.state === "connected").length
            return `${live > 0 ? `${live} nguồn dữ liệu MCP đã kết nối` : "chưa kết nối nguồn dữ liệu — /mcp để thêm"} · không phải tư vấn đầu tư`
          })()}
        </text>

        <Show when={props.workspace}>
          {(dir) => (
            <text fg={color.tx3}>
              {`workspace ${shortPath(dir())}${props.fallback ? ` (mở ở ${props.fallback} nên dùng thư mục riêng)` : ""}`}
            </text>
          )}
        </Show>

        <box marginTop={1} flexDirection="column">
          <For each={TIPS}>
            {([cmd, desc]) => (
              <text>
                <span style={{ fg: color.tang }}>{cmd!.padEnd(12)}</span>
                <span style={{ fg: color.tx3 }}>{desc}</span>
              </text>
            )}
          </For>
        </box>

        <Show when={!state.provider || !state.model}>
          <text fg={color.tham} marginTop={1}>
            {!state.provider ? "● Chưa kết nối provider — gõ /connect để bắt đầu" : "● Chưa chọn model — gõ /model"}
          </text>
        </Show>
      </box>
    </box>
  )
}
