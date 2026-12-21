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
  /** Các prompt xin phê duyệt cho tool có tác dụng phụ; TUI trả lời chúng. */
  permissions: PermissionGate
  /** Câu hỏi từ model (ask_user); TUI trả lời chúng. */
  questions: AskBroker
  mcp: McpManager
  hooks: HookBus
  /** Memory provider hiện tại; được thay tại chỗ bởi switchMemory (nơi gọi đọc nó ở mỗi lượt). */
  memory: MemoryProvider
  /** Gỡ các đăng ký hook của provider hiện tại. */
  detachMemory?: () => void
  /** Các subagent được khởi chạy bởi spawn_subagent: tiến độ, giới hạn, dừng. */
  subagents: SubagentManager
  /** Các lượt chạy ultradesk (playbook gồm nhiều subagent). */
  desk: DeskEngine
  /** Các thẻ phê duyệt trước một lượt chạy desk; TUI trả lời chúng. */
  deskApprovals: DeskApprovals
  /** Cách request đang được trả lời đã chọn tham gia các lượt chạy desk (UI đặt mỗi lượt). */
  deskOptIn?: DeskOptIn
  /**
   * Các ràng buộc của người dùng trong <home>/memory.db, được đọc khi bắt đầu mọi lượt của mọi agent,
   * bất kể `memory` là gì. Nó không giữ kết nối giữa các lần đọc, nên không có gì để đóng khi thoát hay chuyển đổi.
   */
  constraints: ConstraintReader
  /**
   * Kiểm tra các khối memory trong lịch sử session đối chiếu với <home>/memory.db (chỉ đọc, không giữ kết nối),
   * bất kể `memory` là gì: các lượt của agent chính, resume, /export và các tool lịch sử session dùng nó để che.
   */
  redaction: RedactionCheck
  /** Sự miễn trừ của lượt chính đang chạy (UI đặt mỗi lượt, giống deskOptIn). */
  turnWaiver?: Waiver
  /** Các loại agent được nạp bởi setAgents (desk agent tra loại của mình tại đây). */
  agents: AgentDefinition[]
  /** Thư mục dữ liệu mà runtime này đọc và ghi (OPENTRADING_HOME hoặc thư mục tạm của test). */
  home: string
  /** Các thư mục mà tool file làm việc trong đó (cwd, hoặc <home>/workspace khi cwd quá rộng, cộng thêm /add-dir). */
  workspace: Workspace
  /** Các file đã đọc trong session này (tool chỉnh sửa yêu cầu phải đọc trước). */
  files: FileState
  /** Các bản sao được tạo trước khi write_file/edit_file thay đổi một file (/undo). */
  history: FileHistory
  /** Bộ duyệt của auto mode ▸▸; đồng thời là nhật ký lời của người dùng và hành động của agent. */
  auto: AutoReviewer
  /** Tool shell chạy trong sandbox của OS (tools/shell/sandbox.ts): cố định trong suốt session. */
  shellSandbox: boolean
}

export type MemoryChoice = "none" | "notebook"

/**
 * Chọn cài đặt memory được nêu trong config (`memory.provider`). Mặc định: tắt. Notebook mở
 * <home>/memory.db ngay; một store mở thất bại vẫn tạo ra một provider cho biết lý do.
 */
export function createMemory(choice: MemoryChoice | undefined, home = dataDir()): MemoryProvider {
  if (choice === "notebook") return openNotebook(path.join(home, "memory.db"))
  return new NoopMemory()
}

/**
 * Chạy phần dọn dẹp của provider hiện tại (gỡ hook của nó; notebook còn đóng store của nó, thứ mà Windows
 * khóa lại khi đang mở). Dùng cho đường thoát: session-end cũng được kích hoạt khi /clear, nên nó không thể đóng store.
 */
export function closeMemory(runtime: Runtime) {
  runtime.detachMemory?.()
  runtime.detachMemory = undefined
}

/**
 * Dựng registry tool, hook, memory và trình quản lý MCP. Được entry point gọi tường minh
 * (không bao giờ khi import), để test có thể dựng runtime riêng trên các thư mục tạm. Đây
 * là điểm nối nơi một daemon sẽ nằm sau này.
 */
export function initRuntime(opts: {
  cwd?: string
  home?: string
  skills: () => Skill[]
  memory?: MemoryProvider
  workspaceDirs?: string[]
  /** Thư mục tạm của session (scratch.ts): TUI bật nó; test và eval để tắt. */
  scratchpad?: ScratchOptions | false
  /**
   * Config `results.exportDir`: một thư mục bên trong workspace, nơi các kết quả dữ liệu cũng được ghi thành
   * `<ref>.json` cho script (refs.ts). Không có nó thì chúng được ghi vào thư mục tạm của session, nếu có.
   */
  resultFiles?: string
  /** Xem `McpManagerOptions.transport`. */
  mcpTransport?: McpManagerOptions["transport"]
  mcpBreakerThreshold?: McpManagerOptions["breakerThreshold"]
  onMcpBreakerEvent?: McpManagerOptions["onBreakerEvent"]
  /**
   * Chạy tool shell trong sandbox của OS (`--sandbox`, hoặc config `shell.sandbox`; tools/shell/sandbox.ts).
   * Chỉ đọc một lần ở đây: không lệnh nào có thể tắt nó trong suốt session.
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
  // Issue #309 A2: kết quả dữ liệu dưới dạng file mà script đọc được. Thư mục được cấu hình phải nằm trong workspace
  // và luôn được dùng (host đã chọn nó). Không có thư mục đó, thư mục tạm của session chỉ được dùng ở chế độ ▸▸▸
  // bypass: ở ‖ và ▸, một script mở file luôn hỏi người dùng, trong khi một lệnh số học được gõ
  // chạy mà không hỏi, nên chỉ model tới các file ở đó sẽ biến mọi phép cộng chuỗi số thành một prompt
  // (#311 review F2). Dòng nhắc nhở cũng theo cùng thư mục đó (agent.ts fileAccessNote).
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
  // Output shell đã lưu có thể chứa bất cứ thứ gì một lệnh được phê duyệt đã in ra: giữ một tuần (opencode).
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
    // INVESTOR.md nằm trong thư mục dữ liệu (profile.ts), nơi agent không thể ghi.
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
    // Đọc lười: UI đặt nó quanh mỗi lượt, sau khi runtime đã tồn tại.
    waiver: () => runtime.turnWaiver,
  })
  registry.register(spawnSubagentTool(subagents))
  registry.register(sendMessageTool(subagents))
  registry.register(stopAgentTool(subagents))
  // Đọc lười: setAgents thay danh sách một lần khi các loại agent được nạp.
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

/** Đăng ký lại spawn_subagent với các loại agent đã nạp (mô tả của nó liệt kê chúng). */
export function setAgents(runtime: Runtime, agents: AgentDefinition[]) {
  runtime.agents = agents
  runtime.registry.register(spawnSubagentTool(runtime.subagents, agents))
  runtime.registry.register(sendMessageTool(runtime.subagents, agents))
}

/** Đổi memory provider khi đang chạy: tool và hook của nó được thay, không gì khác khởi động lại. */
export function switchMemory(runtime: Runtime, memory: MemoryProvider) {
  runtime.detachMemory?.()
  runtime.registry.unregisterSource(`memory:${runtime.memory.id}`)
  runtime.memory = memory
  for (const tool of memory.tools?.() ?? []) runtime.registry.register({ ...tool, source: `memory:${memory.id}` })
  const detach = memory.register?.(runtime.hooks)
  runtime.detachMemory = typeof detach === "function" ? detach : undefined
}
