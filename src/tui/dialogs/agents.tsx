import { createMemo, createSignal, For, Show } from "solid-js"
import { agentRoots, loadAgents } from "../../core/agents/loader"
import { toolFilter, toolSummary } from "../../core/agents/resolve"
import type { AgentDefinition } from "../../core/agents/schema"
import { setAgents, type Runtime } from "../../core/runtime"
import { childTools } from "../../core/subagents/manager"
import { closeDialog, providerName, setState, state } from "../state"
import { color } from "../theme"
import { useKeys } from "../ui/keys"
import { truncate } from "../ui/text"
import { DialogFrame } from "./frame"
import { Picker } from "./picker"

const SOURCE: Record<string, string> = { bundled: "Có sẵn", user: "Người dùng", project: "Dự án" }
const ORDER = ["bundled", "user", "project"]

/** Nạp các loại agent và đăng ký lại spawn_subagent để mô tả của nó liệt kê chúng. */
export async function reloadAgents(runtime: Runtime) {
  const { agents, problems } = await loadAgents(agentRoots(runtime.mcp.cwd, { project: state.projectAllowed }))
  setState({ agentDefs: agents, agentProblems: problems })
  setAgents(runtime, agents)
  return agents.length
}

/** Các tool mà loại này sẽ nhận ngay lúc này: cùng phép kiểm tra mà childRegistry làm, rồi đến danh sách riêng của loại. */
export function resolvedTools(runtime: Runtime, def: AgentDefinition) {
  const all = runtime.registry.list()
  // Phiên bản chỉ đọc (shell cho số học) không nằm trong chính registry.
  return childTools(all, toolFilter(def)).map((t) => (all.includes(t) ? t.name : `${t.name} (chỉ tính toán)`))
}

/** Vì sao model riêng của loại này sẽ không được dùng (run sẽ fallback về model của session), nếu có. */
function modelProblem(def: AgentDefinition) {
  if (!def.model) return undefined
  const provider = def.provider ?? state.provider
  if (!provider || !state.connected.includes(provider)) return `provider "${provider ?? "?"}" chưa kết nối`
  const info = state.catalog[provider]?.models[def.model]
  if (state.catalog[provider] && !info) return `không có model "${def.model}" ở ${providerName(provider)}`
  if (info?.tool_call === false) return `model "${def.model}" không gọi được tool`
  return undefined
}

const modelOf = (def: AgentDefinition) =>
  def.model ? `${def.provider ? `${providerName(def.provider)} · ` : ""}${def.model}` : def.provider ? providerName(def.provider) : "model mặc định"

/**
  * /agents (danh sách agent của Claude Code): các loại theo nguồn, nguồn nào thắng khi trùng tên, và
  * một view chi tiết với các tool mà loại đó hiện được phân giải thành. File được sửa bằng tay.
 */
export function AgentsDialog(props: { runtime: Runtime }) {
  const [open, setOpen] = createSignal<string>()
  const [note, setNote] = createSignal("")
  const detail = createMemo(() => state.agentDefs.find((a) => a.name === open()))

  useKeys((evt) => {
    if (evt.eventType === "release") return
    if (evt.name === "escape") return open() ? setOpen(undefined) : closeDialog()
    if (evt.name === "r" && evt.ctrl) {
      evt.preventDefault()
      void reloadAgents(props.runtime).then((n) => setNote(`Đã nạp lại ${n} loại subagent.`))
    }
  })

  return (
    <Show
      when={detail()}
      fallback={
        <DialogFrame title={`Subagent · ${state.agentDefs.length} loại`} hint="enter xem chi tiết · ctrl+r nạp lại · esc đóng">
          <Picker
            items={[...state.agentDefs].sort((a, b) => ORDER.indexOf(a.source) - ORDER.indexOf(b.source)).map((a) => ({
              label: a.name,
              group: SOURCE[a.source],
              hint: `${a.overrides ? `ghi đè ${SOURCE[a.overrides]!.toLowerCase()} · ` : ""}${modelOf(a)}${modelProblem(a) ? " (△ không dùng được)" : ""} · tool: ${toolSummary(a)} · ${a.maxSteps ?? 8} bước · ${a.description}`,
              mark: "●",
              value: a.name,
            }))}
            onPick={(name) => setOpen(name)}
            rows={10}
          />
          <text fg={color.tx3} marginTop={1} wrapMode="word">
            Thêm loại mới: file .opentrading/agents/&lt;tên&gt;.md (dự án) hoặc ~/.opentrading/agents/&lt;tên&gt;.md, frontmatter name, description, tools, model, maxSteps; phần thân là chỉ dẫn riêng.
          </text>
          <Show when={note()}>
            <text fg={color.tang}>{note()}</text>
          </Show>
          <Show when={state.projectSkipped?.agents}>
            {(n) => <text fg={color.tham} marginTop={1} wrapMode="word">{`${n()} agent của thư mục (.opentrading/agents) chưa nạp. Thư mục chưa được tin cậy; mở lại OpenTrading ở đây để được hỏi lại.`}</text>}
          </Show>
          <Show when={state.agentProblems.length > 0}>
            <text fg={color.giam} marginTop={1}>{`Lỗi file agent (${state.agentProblems.length}):`}</text>
            <For each={state.agentProblems}>{(p) => <text fg={color.tx3} wrapMode="word">{`  ${p.file}: ${p.error}`}</text>}</For>
          </Show>
        </DialogFrame>
      }
    >
      {(def) => {
        const tools = () => resolvedTools(props.runtime, def())
        return (
          <DialogFrame title={`Subagent · ${def().name}`} hint="esc quay lại">
            <text fg={color.tx} wrapMode="word">
              {def().description}
            </text>
            <text fg={color.tx2} marginTop={1}>{`Nguồn: ${SOURCE[def().source]}${def().overrides ? ` (ghi đè bản ${SOURCE[def().overrides!]!.toLowerCase()})` : ""}`}</text>
            <text fg={color.tx2} wrapMode="none">{truncate(`File: ${def().file}`, 100)}</text>
            <text fg={color.tx2}>{`Model: ${modelOf(def())} · tối đa ${def().maxSteps ?? 8} bước`}</text>
            <Show when={modelProblem(def())}>
              <text fg={color.tham} wrapMode="word">{`△ ${modelProblem(def())}: subagent loại này sẽ dùng model của phiên.`}</text>
            </Show>
            <text fg={color.tx2} wrapMode="word">{`Tool khai báo: ${toolSummary(def())}`}</text>
            <text fg={color.tx2} wrapMode="word">{`Tool hiện có (${tools().length}): ${tools().join(", ") || "không có — subagent loại này sẽ không chạy được"}`}</text>
            <Show when={def().body}>
              <text fg={color.tham} marginTop={1}>
                Chỉ dẫn riêng:
              </text>
              <text fg={color.tx3} wrapMode="word">
                {def().body}
              </text>
            </Show>
          </DialogFrame>
        )
      }}
    </Show>
  )
}
