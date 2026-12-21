import { createMemo, createResource, createSignal, For, Match, Show, Switch } from "solid-js"
import { loadConfig, saveConfig, type Config } from "../../core/config"
import { MODE_LABEL, type PermissionMode } from "../../core/permission/mode"
import type { Workspace } from "../../core/fs/workspace"
import type { AutoReviewer, Denial } from "../../core/permission/auto"
import { closeDialog, state } from "../state"
import { say, saySaveFailure } from "../notify"
import { color } from "../theme"
import { useKeys } from "../ui/keys"
import { truncate } from "../ui/text"
import { DialogFrame } from "./frame"
import { Picker } from "./picker"
import { AUTO_EXPLAIN } from "./auto-optin"

/**
 * /permissions: chế độ, workspace và mọi quy tắc đã lưu — các câu trả lời "luôn cho phép" và
 * các quy tắc deny/ask ghi trong config — với `d` để xoá một quy tắc (giống /permissions của
 * Claude Code, tab Rules). Các phê duyệt "cho session này" không được lưu và không được liệt kê.
 */

type Kind = "allow" | "deny" | "ask"
interface Row {
  kind: Kind
  index: number
  tool: string
  scope?: string
  pattern?: string
}

const KIND: Record<Kind, string> = { allow: "luôn cho phép", deny: "chặn", ask: "luôn hỏi" }

function rowsOf(config: Config): Row[] {
  const p = config.permissions ?? {}
  return [
    ...(p.deny ?? []).map((r, index) => ({ kind: "deny" as const, index, tool: r.tool, pattern: r.pattern })),
    ...(p.ask ?? []).map((r, index) => ({ kind: "ask" as const, index, tool: r.tool, pattern: r.pattern })),
    ...(p.allow ?? []).map((r, index) => ({ kind: "allow" as const, index, tool: r.tool, scope: r.scope, pattern: r.pattern })),
  ]
}

const keyOf = (r: Row) => `${r.kind}:${r.index}`

/** Phạm vi của một quy tắc, diễn đạt bằng lời: định danh server hoặc tên miền của một câu trả lời "luôn", hoặc một mẫu. */
function coverage(r: Row) {
  const parts: string[] = []
  if (r.pattern) parts.push(`mẫu ${r.pattern}`)
  if (r.scope) {
    const [identity, part] = r.scope.split("#")
    if (part?.startsWith("domain:")) parts.push(`domain ${part.slice("domain:".length)}`)
    else if (identity && identity !== "native") parts.push(`server ${truncate(identity, 40)}`)
    else if (part) parts.push(part)
  }
  return parts.join(" · ")
}

export function PermissionsDialog(props: { mode: PermissionMode; workspace: Workspace; auto?: AutoReviewer; onChanged?: () => Promise<void> }) {
  const [config, { refetch }] = createResource(loadConfig)
  const [open, setOpen] = createSignal<string>()
  const rows = createMemo(() => (config() ? rowsOf(config()!) : []))
  const selected = createMemo(() => rows().find((r) => keyOf(r) === open()))
  /** Các lần chặn gần đây của auto mode ▸▸, mới nhất trước (là một snapshot: mở lại dialog để làm mới). */
  const denials: Denial[] = [...(props.auto?.recent ?? [])]
  const denial = createMemo(() => (open()?.startsWith("blocked:") ? denials[Number(open()!.slice("blocked:".length))] : undefined))

  function retry(d: Denial) {
    props.auto?.grantRetry(d)
    say(`Đã cho phép thử lại một lần: ${d.tool} ${truncate(d.summary, 60)}. Nhắn model gọi lại (ví dụ "thử lại đi").`, "success", 10_000)
    setOpen(undefined)
  }

  async function remove(row: Row) {
    // So với các quy tắc như lúc được ghi, và so theo giá trị: một quy tắc được thêm trong lúc đó
    // ("Luôn cho phép" từ một subagent) vẫn được giữ, và chỉ số bị lệch không thể xoá nhầm quy tắc.
    const same = (r: { tool: string; scope?: string; pattern?: string }) => r.tool === row.tool && r.scope === row.scope && r.pattern === row.pattern
    await saveConfig((current) => {
      const p = { ...current.permissions }
      const without = <T extends { tool: string; scope?: string; pattern?: string }>(list: T[] | undefined) => {
        const i = (list ?? []).findIndex(same)
        return i < 0 ? list : list!.filter((_, j) => j !== i)
      }
      if (row.kind === "allow") p.allow = without(p.allow)
      if (row.kind === "deny") p.deny = without(p.deny)
      if (row.kind === "ask") p.ask = without(p.ask)
      return { permissions: p }
    })
    await props.onChanged?.()
    say(`Đã xoá quy tắc ${KIND[row.kind]}: ${row.tool}${coverage(row) ? ` (${coverage(row)})` : ""}`, "success")
    setOpen(undefined)
    await refetch()
  }

  useKeys((evt) => {
    if (evt.eventType === "release") return
    if (evt.name === "escape") return open() ? setOpen(undefined) : closeDialog()
    const row = selected()
    if (row && evt.name === "d") saySaveFailure(remove(row))
    // ctrl+r, như trong /agents: lần retry đưa danh sách về ngay, và bộ lọc của nó sẽ nuốt phím r thường.
    const d = denial()
    if (d && evt.ctrl && !evt.meta && evt.name === "r") {
      evt.preventDefault()
      retry(d)
    }
  })

  const autoLine = () => {
    const model = config()?.autoMode?.model
    const a = props.auto
    return `Auto mode: model duyệt ${model?.model ? `${model.provider ?? "?"} · ${model.model}` : "theo model của phiên"} · ${a?.requests ?? 0} request duyệt · chặn ${a?.recent.length ?? 0} lần gần đây (/config để đổi model; luật trong config.json → autoMode)`
  }
  const header = () => [`Chế độ: ${MODE_LABEL[state.permissionMode ?? props.mode]} (shift+tab để đổi)`, `Workspace: ${props.workspace.roots().join(" · ")}`, autoLine()]

  return (
    <Switch>
      <Match when={denial()}>
        {(d) => (
          <DialogFrame title={`Auto mode đã chặn${d().label ? ` · ${d().label}` : ""}`} hint="ctrl+r cho thử lại một lần · esc quay lại">
            <text fg={color.tx}>{`${d().tool}  ${truncate(d().summary, 90)}`}</text>
            <text fg={color.tx2} wrapMode="word" marginTop={1}>
              {d().reason}
            </text>
            <text fg={color.tx3} marginTop={1} wrapMode="word">
              {d().hard
                ? "Luật chặn tuyệt đối: nói rõ trong tin nhắn hay thêm autoMode.allow đều không gỡ được. ctrl+r: bạn tự cho đúng lời gọi này chạy một lần."
                : "ctrl+r: lần sau model gọi đúng lời gọi này thì chạy luôn (một lần). Muốn cho phép lâu dài: nói rõ trong tin nhắn, hoặc thêm luật autoMode.allow trong config.json."}
            </text>
          </DialogFrame>
        )}
      </Match>
      <Match when={selected()}>
        {(row) => (
          <DialogFrame title={`Quy tắc · ${KIND[row().kind]}`} hint="d xoá · esc quay lại">
            <text fg={color.tx}>{row().tool}</text>
            <Show when={coverage(row())}>
              <text fg={color.tx2}>{coverage(row())}</text>
            </Show>
            <text fg={color.tx3} marginTop={1} wrapMode="word">
              {row().kind === "allow"
                ? "Tool này chạy không hỏi (trừ ở chế độ ‖ chỉ đọc với ghi file/chạy lệnh). Xoá thì lần sau sẽ hỏi lại."
                : row().kind === "deny"
                  ? "Lời gọi khớp quy tắc này luôn bị chặn, kể cả khi bạn đã cho phép trước đó."
                  : "Lời gọi khớp quy tắc này luôn hỏi bạn, kể cả khi đã có quy tắc cho phép."}
            </text>
          </DialogFrame>
        )}
      </Match>
      <Match when={true}>
        <DialogFrame title={`Quyền · ${rows().length} quy tắc${denials.length > 0 ? ` · ${denials.length} lần auto mode chặn` : ""}`} hint="enter xem · esc đóng">
          {header().map((line) => (
            <text fg={color.tx2} wrapMode="none">
              {truncate(line, 100)}
            </text>
          ))}
          {/* Lời giải thích đã hiện ở lần đầu chuyển sang ▸▸, để xem lại khi chế độ đang bật. */}
          <Show when={(state.permissionMode ?? props.mode) === "auto"}>
            <box marginTop={1} flexDirection="column" flexShrink={0}>
              <For each={AUTO_EXPLAIN}>
                {(line) => (
                  <text fg={color.tx3} wrapMode="word">
                    {line}
                  </text>
                )}
              </For>
            </box>
          </Show>
          <box marginTop={1} flexDirection="column">
            <Show
              when={rows().length > 0 || denials.length > 0}
              fallback={
                <text fg={color.tx3} wrapMode="word">
                  {`Chưa có quy tắc nào. "Luôn cho phép" trong hộp thoại xác nhận sẽ lưu ở đây; quy tắc chặn/luôn hỏi viết trong ~/.opentrading/config.json (permissions.deny, permissions.ask: {"tool": "read_file", "pattern": "*rieng*"}); sửa tay xong thì mở lại /permissions để áp dụng.`}
                </text>
              }
            >
              <Picker
                items={[
                  ...rows().map((r) => ({
                    label: truncate(r.tool, 50),
                    hint: [KIND[r.kind], coverage(r)].filter(Boolean).join(" · "),
                    mark: r.kind === "deny" ? "✘" : r.kind === "ask" ? "?" : "✓",
                    value: keyOf(r),
                    group: "Quy tắc",
                  })),
                  ...denials.map((d, i) => ({
                    label: truncate(`${d.tool} ${d.summary}`, 50),
                    hint: `${d.label ? `[${d.label}] ` : ""}${d.reason}`,
                    mark: "▸",
                    value: `blocked:${i}`,
                    group: "Auto mode chặn gần đây",
                  })),
                ]}
                onPick={setOpen}
                rows={10}
              />
            </Show>
          </box>
        </DialogFrame>
      </Match>
    </Switch>
  )
}
