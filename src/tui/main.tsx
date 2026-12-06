import { render } from "@opentui/solid"
import { loadConfig, memoryChoiceOf, shellSandboxOn } from "../core/config"
import { createMemory, initRuntime } from "../core/runtime"
import { App } from "./app"
import { hyperlinkEnvironment } from "./file-links"
import { requestExit, setState, state } from "./state"
import { startMode } from "../core/permission/mode"
import { color } from "./theme"

/** Boot the TUI. Kept out of src/index.tsx so `opentrading mcp …` never needs a JSX runtime. */
export async function startTui(resume: string | undefined, opts: { yolo?: boolean; sandbox?: boolean } = {}) {
  // The AI SDK prints its warnings with console.warn, over the TUI's screen (an unknown model id's
  // "compatibility mode" note drew across the prompt, 06/12). They say nothing the user can act on there.
  ;(globalThis as { AI_SDK_LOG_WARNINGS?: boolean }).AI_SDK_LOG_WARNINGS = false
  const config = await loadConfig()
  const runtime = initRuntime({ skills: () => state.skills, memory: createMemory(memoryChoiceOf(config)), workspaceDirs: config.workspace?.dirs, scratchpad: {}, resultFiles: config.results?.exportDir, sandbox: shellSandboxOn(config, opts.sandbox) })
  if (runtime.workspace.scratch) runtime.workspace.scratch.enabled = config.scratchpad?.enabled !== false
  // ▸▸ auto never accepted (set by hand or in /config) opens as ▸; the app asks first.
  runtime.permissions.setMode(startMode(config.permissions))
  // --yolo: ▸▸▸ bypass becomes reachable, but only after the warning's yes (app.tsx).
  runtime.permissions.bypassAvailable = opts.yolo === true
  if (opts.yolo) setState("yoloWarning", true)
  await runtime.permissions.refreshRules()

  // Ctrl+C is handled inside the app; this is the fallback if the terminal still delivers SIGINT.
  // Stop MCP servers first (bounded), so no child process outlives us on Windows.
  // Same exit path as /exit (renderer restored, session saved, MCP stopped); before the
  // app has mounted there is nothing to save.
  process.on("SIGINT", () => requestExit())

  await render(() => <App runtime={runtime} resume={resume} />, {
    exitOnCtrlC: false,
    targetFps: 30,
    backgroundColor: color.bg,
    // OPENTRADING_HYPERLINKS=1: file links on where the terminal cannot be detected (#345).
    environment: hyperlinkEnvironment(),
  })
}
