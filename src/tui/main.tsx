import { render } from "@opentui/solid"
import { loadConfig, memoryChoiceOf, shellSandboxOn } from "../core/config"
import { createMemory, initRuntime } from "../core/runtime"
import { App } from "./app"
import { hyperlinkEnvironment } from "./file-links"
import { requestExit, setState, state } from "./state"
import { startMode } from "../core/permission/mode"
import { color } from "./theme"

/** Khởi động TUI. Để ngoài src/index.tsx để `opentrading mcp …` không bao giờ cần JSX runtime. */
export async function startTui(resume: string | undefined, opts: { yolo?: boolean; sandbox?: boolean } = {}) {
  // AI SDK in cảnh báo bằng console.warn, đè lên màn hình TUI (ghi chú "compatibility mode" của một model id
  // lạ từng vẽ ngang qua prompt, 06/12). Chúng không nói gì mà người dùng có thể xử lý ở đó.
  ;(globalThis as { AI_SDK_LOG_WARNINGS?: boolean }).AI_SDK_LOG_WARNINGS = false
  const config = await loadConfig()
  const runtime = initRuntime({ skills: () => state.skills, memory: createMemory(memoryChoiceOf(config)), workspaceDirs: config.workspace?.dirs, scratchpad: {}, resultFiles: config.results?.exportDir, sandbox: shellSandboxOn(config, opts.sandbox) })
  if (runtime.workspace.scratch) runtime.workspace.scratch.enabled = config.scratchpad?.enabled !== false
  // ▸▸ auto chưa từng được chấp nhận (đặt tay hoặc trong /config) sẽ mở thành ▸; app hỏi trước.
  runtime.permissions.setMode(startMode(config.permissions))
  // --yolo: có thể dùng ▸▸▸ bypass, nhưng chỉ sau khi đồng ý ở cảnh báo (app.tsx).
  runtime.permissions.bypassAvailable = opts.yolo === true
  if (opts.yolo) setState("yoloWarning", true)
  await runtime.permissions.refreshRules()

  // Ctrl+C được xử lý trong app; đây là fallback nếu terminal vẫn gửi SIGINT.
  // Dừng các MCP server trước (có giới hạn thời gian), để không tiến trình con nào sống lâu hơn ta trên Windows.
  // Cùng đường thoát như /exit (khôi phục renderer, lưu session, dừng MCP); trước khi
  // app được mount thì chưa có gì để lưu.
  process.on("SIGINT", () => requestExit())

  await render(() => <App runtime={runtime} resume={resume} />, {
    exitOnCtrlC: false,
    targetFps: 30,
    backgroundColor: color.bg,
    // OPENTRADING_HYPERLINKS=1: bật link file ở nơi không phát hiện được terminal (#345).
    environment: hyperlinkEnvironment(),
  })
}
