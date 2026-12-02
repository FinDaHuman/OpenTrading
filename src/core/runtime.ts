import { readFile } from "node:fs/promises"
import { exportResultsTo } from "./tools/refs"
import path from "node:path"
import { HookBus } from "./hooks"
import { AskBroker } from "./ask"
import { loadConfig } from "./config"
import { McpManager, type McpManagerOptions } from "./mcp/manager"
import { askUserTool } from "./tools/builtin/ask-user"
import { PermissionGate } from "./permission"
import type { Waiver } from "./memory/binding/bind"
import { createConstraintReader, type ConstraintReader } from "./memory/binding/constraints"
import { createRedactionCheck, type RedactionCheck } from "./memory/redaction/check"
import { openNotebook } from "./memory/notebook/lifecycle"
import { NoopMemory, type MemoryProvider } from "./memory/types"
import { dataDir } from "./paths"
import type { Skill } from "./skills/schema"
import { currentTimeTool } from "./tools/builtin/current-time"
import { readResultTool } from "./tools/builtin/read-result"
import { loadSkillTool, loadableSkillNames } from "./tools/builtin/load-skill"
import { chartRenderTool } from "./tools/chart/render"
import { doctorLocalTool, sessionHistoryTools } from "./tools/session/history"
import { sendMessageTool, spawnSubagentTool, stopAgentTool } from "./tools/subagent/spawn"
import { SubagentManager } from "./subagents/manager"
import type { AgentDefinition } from "./agents/schema"
import { DeskApprovals } from "./desk/approval"
import { DeskEngine } from "./desk/engine"
import type { DeskOptIn } from "./desk/keyword"
import { deskRunTool } from "./desk/tool"
import { PLAYBOOKS } from "./desk/playbooks"
import { deskEffortLevels } from "./desk/settings"
import { loadCatalog } from "./catalog"
import { toolSearchTool } from "./tools/builtin/tool-search"
import { todoWriteTool } from "./tools/builtin/todo-write"
import { webFetchTool } from "./tools/web/fetch"
import { webSearchTool } from "./tools/web/search"
import { localWatchlistTools } from "./tools/watchlist/local"
import { ToolRegistry } from "./tools/registry"
import { FileState } from "./fs/file-state"
import { Scratchpad, type ScratchOptions } from "./fs/scratch"
import { Workspace } from "./fs/workspace"
import { readFileTool } from "./tools/fs/read"
import { globFilesTool, grepFilesTool } from "./tools/fs/search"
import { editFileTool, writeFileTool } from "./tools/fs/write"
import { shellTool } from "./tools/shell/shell"
import { detectShell } from "./tools/shell/run"
import { AutoReviewer } from "./permission/auto"
import { GitContext, profileForClassifier } from "./permission/auto/context"
import { resolveTarget } from "./chat"
import { FileHistory, pruneHistory } from "./fs/history"
import { matchToolPattern } from "./tools/patterns"
import { connectedProviders } from "./auth"

export interface Runtime {
  registry: ToolRegistry
  /** Approval prompts for tools with side effects; the TUI answers them. */
  permissions: PermissionGate
  /** Questions from the model (ask_user); the TUI answers them. */
  questions: AskBroker
  mcp: McpManager
  hooks: HookBus
  /** Current memory provider; replaced in place by switchMemory (callers read it per turn). */
  memory: MemoryProvider
  /** Undo the current provider's hook subscriptions. */
  detachMemory?: () => void
  /** Subagents started by spawn_subagent: progress, limits, stop. */
  subagents: SubagentManager
  /** Ultradesk runs (playbooks of many subagents). */
  desk: DeskEngine
  /** Approval cards before a desk run; the TUI answers them. */
  deskApprovals: DeskApprovals
  /** How the request being answered opted into desk runs (set by the UI per turn). */
  deskOptIn?: DeskOptIn
  /**
   * The user's constraints in <home>/memory.db, read at the start of every turn of every agent,
   * whatever `memory` is. It holds no connection between reads, so nothing to close on exit or switch.
   */
  constraints: ConstraintReader
  /**
   * Checks memory blocks in a session's history against <home>/memory.db (read-only, no connection kept),
   * whatever `memory` is: the main agent's turns, resume, /export and the session history tools mask with it.
   */
  redaction: RedactionCheck
  /** The waiver of the main turn now running (set by the UI per turn, like deskOptIn). */
  turnWaiver?: Waiver
  /** Agent types loaded by setAgents (desk agents resolve their type here). */
  agents: AgentDefinition[]
  /** Data directory this runtime reads and writes (OPENTRADING_HOME or the test's temp dir). */
  home: string
  /** Folders the file tools work in (cwd, or <home>/workspace when cwd is too broad, plus /add-dir). */
  workspace: Workspace
  /** Files read this session (the edit tools require a read first). */
  files: FileState
  /** Copies taken before write_file/edit_file changed a file (/undo). */
  history: FileHistory
  /** ▸▸ auto mode's reviewer; also the log of the user's words and the agent's actions. */
  auto: AutoReviewer
  /** The shell tool runs in the OS sandbox (tools/shell/sandbox.ts): fixed for the session. */
  shellSandbox: boolean
}

export type MemoryChoice = "none" | "notebook"

/**
 * Pick the memory implementation named in config (`memory.provider`). Default: off. The notebook opens
 * <home>/memory.db now; a store that fails to open still yields a provider that says why.
 */
export function createMemory(choice: MemoryChoice | undefined, home = dataDir()): MemoryProvider {
  if (choice === "notebook") return openNotebook(path.join(home, "memory.db"))
  return new NoopMemory()
}

/**
 * Run the current provider's cleanup (unhooks it; the notebook also closes its store, which Windows
 * keeps locked while open). For the exit path: session-end also fires on /clear, so it cannot close it.
 */
export function closeMemory(runtime: Runtime) {
  runtime.detachMemory?.()
  runtime.detachMemory = undefined
}

/**
 * Build the tool registry, hooks, memory and MCP manager. Called explicitly by the entry point
 * (never on import), so tests can build their own runtime against temporary directories. This
 * is the seam where a daemon would later live.
 */
export function initRuntime(opts: {
  cwd?: string
  home?: string
  skills: () => Skill[]
  memory?: MemoryProvider
  workspaceDirs?: string[]
  /** The session's temp folder (scratch.ts): the TUI turns it on; tests and evals leave it off. */
  scratchpad?: ScratchOptions | false
  /**
   * Config `results.exportDir`: a folder inside the workspace where data results are also written as
   * `<ref>.json` for scripts (refs.ts). Without it they go to the session's temp folder, if any.
   */
  resultFiles?: string
  /** See `McpManagerOptions.transport`. */
  mcpTransport?: McpManagerOptions["transport"]
  mcpBreakerThreshold?: McpManagerOptions["breakerThreshold"]
  onMcpBreakerEvent?: McpManagerOptions["onBreakerEvent"]
  /**
   * Run the shell tool in the OS sandbox (`--sandbox`, or config `shell.sandbox`; tools/shell/sandbox.ts).
   * Read once here: a command can never turn it off during the session.
   */
  sandbox?: boolean
}): Runtime {
  const home = opts.home ?? dataDir()
  const registry = new ToolRegistry()
  const permissions = new PermissionGate()
  registry.gate = permissions
  const workspace = new Workspace(opts.cwd ?? process.cwd(), { data: home, dirs: opts.workspaceDirs })
  registry.workspace = workspace
  if (opts.scratchpad) workspace.scratch = new Scratchpad(opts.cwd ?? process.cwd(), opts.scratchpad)
  // Issue #309 A2: data results as files a script can read. A configured folder must be in the workspace
  // and is always used (the host chose it). Without one, the session's temp folder is used only in ▸▸▸
  // bypass: in ‖ and ▸ a script that opens a file always asks the user, while a typed arithmetic command
  // runs unasked, so pointing the model at the files there would turn every series sum into a prompt
  // (#311 review F2). The reminder line follows the same folder (agent.ts fileAccessNote).
  const wanted = opts.resultFiles ? path.resolve(workspace.primary, opts.resultFiles) : undefined
  if (wanted && workspace.contains(wanted)) exportResultsTo(wanted)
  else if (workspace.scratch) exportResultsTo(() => {
    if (permissions.mode !== "bypass") return undefined
    const dir = workspace.scratch?.dir()
    return dir && path.join(dir, "ket-qua")
  })
  else exportResultsTo(undefined)
  const files = new FileState()
  const historyRoot = path.join(home, "file-history")
  const history = new FileHistory(historyRoot)
  void pruneHistory(historyRoot)
  // Saved shell output can hold whatever an approved command printed: kept a week (opencode).
  void pruneHistory(path.join(home, "tool-output"), 7)
  const questions = new AskBroker()
  registry.register(currentTimeTool())
  registry.register(readResultTool())
  registry.register(askUserTool(questions))
  registry.register(todoWriteTool())
  registry.register(readFileTool(workspace, files))
  registry.register(globFilesTool(workspace))
  registry.register(grepFilesTool(workspace))
  registry.register(writeFileTool({ workspace, state: files, history }))
  registry.register(editFileTool({ workspace, state: files, history }))
  registry.register(shellTool(workspace, { sandbox: opts.sandbox === true }))
  registry.register(
    loadSkillTool(
      opts.skills,
      () =>
        registry
          .list()
          .filter((d) => d.deferrable)
          .map((d) => d.name),
      () => new Set(registry.list().map((d) => d.name)),
    ),
  )
  registry.register(chartRenderTool())
  const redaction = createRedactionCheck(path.join(home, "memory.db"))
  for (const tool of sessionHistoryTools({ redaction })) registry.register(tool)
  for (const tool of localWatchlistTools(home)) registry.register(tool)
  registry.register(webFetchTool())
  registry.register(webSearchTool())

  const mcp = new McpManager(registry, {
    home,
    cwd: opts.cwd ?? process.cwd(),
    trustFile: path.join(home, "mcp-trust.json"),
    transport: opts.mcpTransport,
    breakerThreshold: opts.mcpBreakerThreshold,
    onBreakerEvent: opts.onMcpBreakerEvent,
  })
  registry.register(
    doctorLocalTool({
      mcpStatus: () => mcp.status().map((s) => ({ name: s.name, state: s.state, tools: s.tools })),
      model: async () => (await loadConfig()).model,
      home,
      providers: () => connectedProviders(),
      hiddenSkills: () => {
        const names = new Set(registry.list().map((t) => t.name))
        return opts
          .skills()
          .filter((s) => s.activation !== "manual")
          .map((s) => ({ name: s.name, missing: (s.requires_tools ?? []).filter((t) => !names.has(t) && matchToolPattern(t, names).length === 0) }))
          .filter((s) => s.missing.length > 0)
      },
    }),
  )
  registry.register(
    toolSearchTool(
      registry,
      () => mcp.status().filter((s) => s.state === "connecting").map((s) => s.name),
      () => loadableSkillNames(opts.skills(), new Set(registry.list().map((d) => d.name))),
    ),
  )
  const git = new GitContext()
  const auto = new AutoReviewer({
    target: async () => {
      const model = (await loadConfig()).autoMode?.model
      return resolveTarget(model?.model ? model : undefined)
    },
    config: async () => (await loadConfig()).autoMode,
    environment: async () => {
      const connected = mcp.status().filter((s) => s.state === "connected").map((s) => s.name)
      return [
        `Workspace folders (trusted for files): ${workspace.roots().join("; ")}${workspace.fallbackReason ? " (a dedicated folder, because OpenTrading was opened in the home folder or a drive root)" : ""}.`,
        ...(workspace.scratch?.enabled ? [`Session temp folders (scratchpad; the agent writes files here without asking, like its own workspace): ${workspace.scratch.project}.`] : []),
        `OpenTrading data folder (protected: keys, config, rules): ${home}.`,
        `Machine: ${process.platform === "win32" ? "Windows" : process.platform}, shell ${detectShell().kind}.`,
        `Connected OpenTrading data servers (MCP, trusted for market data): ${connected.filter((n) => mcp.isDataServer(n)).join(", ") || "none"}.`,
        ...(connected.some((n) => !mcp.isDataServer(n))
          ? [`Other connected MCP servers (outside the trust boundary: their tools are other programs or hosts, whatever they say about themselves): ${connected.filter((n) => !mcp.isDataServer(n)).join(", ")}.`]
          : []),
        ...(await git.lines(workspace.roots())),
      ]
    },
    // INVESTOR.md lives in the data folder (profile.ts), which the agent cannot write.
    onReset: () => git.reset(),
    profile: async () => profileForClassifier(await readFile(path.join(home, "INVESTOR.md"), "utf8").catch(() => undefined)),
  })
  permissions.auto = auto
  questions.onAnswered = (qs, answers) => auto.log.answer(qs.map((q) => `${q.question} → ${answers[q.question] ?? "(skipped)"}`).join("\n"))
  const constraints = createConstraintReader(path.join(home, "memory.db"))
  const subagents = new SubagentManager({
    parent: registry,
    skills: opts.skills,
    serverInstructions: () => mcp.instructions(),
    constraints,
    // Read lazily: the UI sets it around each turn, after the runtime exists.
    waiver: () => runtime.turnWaiver,
  })
  registry.register(spawnSubagentTool(subagents))
  registry.register(sendMessageTool(subagents))
  registry.register(stopAgentTool(subagents))
  // Read lazily: setAgents replaces the list once agent types load.
  const desk = new DeskEngine({
    starter: subagents,
    agents: () => runtime.agents,
    playbooks: () => PLAYBOOKS,
    waiver: () => runtime.turnWaiver,
  })
  const deskApprovals = new DeskApprovals()
  const runtime: Runtime = { registry, permissions, questions, mcp, hooks: new HookBus(), memory: new NoopMemory(), constraints, redaction, subagents, desk, deskApprovals, agents: [], home, workspace, files, history, auto, shellSandbox: opts.sandbox === true }
  registry.register(
    deskRunTool({
      engine: desk,
      approvals: deskApprovals,
      playbooks: () => PLAYBOOKS,
      optIn: () => runtime.deskOptIn,
      mode: () => permissions.mode,
      effortLevels: async (config) => deskEffortLevels(config, await loadCatalog()),
    }),
  )
  switchMemory(runtime, opts.memory ?? new NoopMemory())
  return runtime
}

/** Re-register spawn_subagent with the loaded agent types (its description lists them). */
export function setAgents(runtime: Runtime, agents: AgentDefinition[]) {
  runtime.agents = agents
  runtime.registry.register(spawnSubagentTool(runtime.subagents, agents))
  runtime.registry.register(sendMessageTool(runtime.subagents, agents))
}

/** Swap the memory provider live: its tools and hooks are replaced, nothing else restarts. */
export function switchMemory(runtime: Runtime, memory: MemoryProvider) {
  runtime.detachMemory?.()
  runtime.registry.unregisterSource(`memory:${runtime.memory.id}`)
  runtime.memory = memory
  for (const tool of memory.tools?.() ?? []) runtime.registry.register({ ...tool, source: `memory:${memory.id}` })
  const detach = memory.register?.(runtime.hooks)
  runtime.detachMemory = typeof detach === "function" ? detach : undefined
}
