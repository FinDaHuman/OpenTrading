import { useKeyboard } from "@opentui/solid"
import { createResource, createSignal, For, Show } from "solid-js"
import type { CatalogProvider } from "../../core/catalog"
import { loadConfig, saveConfig, type Config } from "../../core/config"
import { deskSettings } from "../../core/desk/settings"
import { DESK_SIZES, type DeskSize } from "../../core/desk/types"
import { EFFORT_LEVELS, EFFORT_SYMBOL, effortChoices, savedEffort, stepEffort, supportedEfforts, withEffort, type Effort } from "../../core/effort"
import { say } from "../notify"
import { closeDialog, providerName, setState, state } from "../state"
import { color } from "../theme"
import { DialogFrame } from "./frame"

/**
  * /effort (người dùng đã chọn "/effort + ctrl+t", 22/10; giống /effort của Claude Code): mỗi loại
  * agent suy nghĩ kỹ đến mức nào, gom vào một chỗ thay vì nằm trong /config.
 *
 *   ❯ Phiên chính      ◂ ◐ medium ▸        model nhận: low · medium · high
  *     Subagent         ◂ theo model ▸      các mức của model subagent
 *     Ultradesk        ◂ ● high ▸          agent trong mỗi run
 *     Quy mô ultradesk ◂ small ▸           mặc định trên thẻ duyệt
 *
  * ←/→ đổi và lưu ngay lập tức; request kế tiếp sẽ dùng nó. Mỗi hàng chỉ đưa ra các mức của
  * model mà nó chạy trên đó; hàng chính được lưu cho model hiện tại (config `efforts`).
 */

type Row = "main" | "subagent" | "desk" | "deskSize"
const ROWS: Row[] = ["main", "subagent", "desk", "deskSize"]
/** Mọi mức: cho một hàng mà model của nó chỉ được biết lúc chạy (model subagent "auto"). */
const ANY_LEVEL: (Effort | undefined)[] = [undefined, ...EFFORT_LEVELS]

type Target = { provider: CatalogProvider; model: string }

/** Một provider + model theo dạng effort.ts cần; undefined khi không biết hoặc không có trong catalog. */
function targetOf(provider: string | undefined, model: string | undefined): Target | undefined {
  const p = provider ? (state.catalog[provider] as CatalogProvider | undefined) : undefined
  return p && model ? { provider: p, model } : undefined
}

/** Model hiện tại, theo dạng effort.ts cần; undefined trước khi một model được chọn. */
export function currentTarget(): Target | undefined {
  return targetOf(state.provider, state.model)
}

/** Mức đã lưu cho một model (savedEffort của effort.ts trên config được phản chiếu vào state). */
export function rememberedEffort(provider: string | undefined, model: string | undefined): Effort | undefined {
  const target = targetOf(provider, model)
  return target ? savedEffort(state.effortSettings, target) : undefined
}

/** Phản chiếu một config đã lưu vào state: map theo từng model, và mức của model hiện tại. */
export function syncEffort(config: Pick<Config, "effort" | "efforts">) {
  setState("effortSettings", { effort: config.effort, efforts: config.efforts })
  setState("effort", rememberedEffort(state.provider, state.model))
}

/** Ghi nhớ `level` (undefined = auto) cho `target`; ném UnsupportedEffort với một mức mà nó không có. */
export async function saveEffortFor(target: Target, level: Effort | undefined) {
  syncEffort(await saveConfig((c) => withEffort(c, target, level)))
}

/** "◐ medium", hoặc ý nghĩa của một mức chưa đặt. */
export const effortText = (e: Effort | undefined, unset: string) => (e ? `${EFFORT_SYMBOL[e]} ${e}` : unset)

/** Các mức mà model hiện tại nhận, cho hàng chính và thông báo ctrl+t. */
export function supportNote(): { text: string; fg: string } {
  const target = currentTarget()
  if (!target) return { text: "chưa chọn model", fg: color.tx3 }
  const levels = supportedEfforts(target)
  if (levels.length === 0) return { text: "model này không có mức effort", fg: color.tx3 }
  return { text: `model nhận: ${levels.join(" · ")} · lưu riêng cho model này`, fg: color.tx3 }
}

/**
  * Model mà mức của một hàng subagent hoặc desk áp dụng vào: model được cấu hình riêng của nó, nếu không thì model
  * ở cấp trên kế tiếp (desk → subagent → session). "auto" = được chọn lúc chạy (model-pick.ts).
 */
function rowTarget(r: "subagent" | "desk", c: Config | undefined): Target | "auto" | undefined {
  const sub = c?.subagents
  const own = r === "desk" && c?.desk?.model ? { provider: c.desk.provider, model: c.desk.model } : sub?.model ? { provider: sub.provider, model: sub.model } : undefined
  if (own?.model === "auto") return "auto"
  return own ? targetOf(own.provider ?? state.provider, own.model) : currentTarget()
}

/** Các lựa chọn của một hàng: auto và các mức của model mà nó chạy trên đó (mọi mức khi model chỉ được biết lúc chạy). */
function rowChoices(target: Target | "auto" | undefined): (Effort | undefined)[] {
  return target === "auto" ? ANY_LEVEL : target ? effortChoices(target) : [undefined]
}

/** Ghi chú của một hàng subagent hoặc desk: nó đưa ra các mức của model nào, và một mức đã lưu mà model đó không có. */
function rowNote(target: Target | "auto" | undefined, value: Effort | undefined, base: string): { text: string; fg: string } {
  if (target === "auto") return { text: `${base}; model chọn lúc chạy, mức nó thiếu sẽ hạ`, fg: color.tx3 }
  if (!target) return { text: base, fg: color.tx3 }
  const levels = supportedEfforts(target)
  if (value && !levels.includes(value)) return { text: `${target.model} không có ${value}: ←→ chọn lại (${levels.join(" · ") || "không có mức nào"})`, fg: color.tham }
  return { text: levels.length ? `mức của ${target.model}: ${levels.join(" · ")}` : `${target.model} không có mức effort`, fg: color.tx3 }
}

export function EffortDialog() {
  const [config, { refetch }] = createResource(loadConfig)
  const [row, setRow] = createSignal<Row>("main")

  const value = (r: Row, c: Config | undefined): Effort | DeskSize | undefined =>
    r === "main" ? state.effort : r === "subagent" ? c?.subagents?.effort : r === "desk" ? c?.desk?.effort : deskSettings(c ?? {}).size

  async function change(r: Row, dir: 1 | -1) {
    // Bước từ config như nó đang ở bên trong lock của lần lưu: bản sao của hộp thoại có thể đã cũ.
    if (r === "deskSize") {
      const list = DESK_SIZES
      await saveConfig((c) => ({ desk: { ...c.desk, size: list[(list.indexOf(deskSettings(c).size) + dir + list.length) % list.length]! } }))
    } else if (r === "main") {
      const target = currentTarget()
      if (!target || supportedEfforts(target).length === 0) return
      await saveEffortFor(target, stepEffort(state.effort, effortChoices(target), dir))
    } else {
      const step = (c: Config) => stepEffort(value(r, c) as Effort | undefined, rowChoices(rowTarget(r, c)), dir)
      if (r === "subagent") await saveConfig((c) => ({ subagents: { ...c.subagents, effort: step(c) } }))
      else await saveConfig((c) => ({ desk: { ...c.desk, effort: step(c) } }))
    }
    await refetch()
  }

  useKeyboard((evt) => {
    if (evt.eventType === "release") return
    evt.preventDefault()
    const at = ROWS.indexOf(row())
    if (evt.name === "up") return setRow(ROWS[(at + ROWS.length - 1) % ROWS.length]!)
    if (evt.name === "down" || evt.name === "tab") return setRow(ROWS[(at + 1) % ROWS.length]!)
    if (evt.name === "left" || evt.name === "right") {
      void change(row(), evt.name === "left" ? -1 : 1).catch((error) => say(`Không lưu được: ${error instanceof Error ? error.message : String(error)}`, "error"))
      return
    }
    if (evt.name === "escape" || evt.name === "return") closeDialog()
  })

  const lines = (): { row: Row; label: string; value: string; note: { text: string; fg: string } }[] => {
    const c = config()
    return [
      { row: "main", label: "Phiên chính", value: effortText(state.effort, "auto"), note: supportNote() },
      { row: "subagent", label: "Subagent", value: effortText(c?.subagents?.effort, "theo model"), note: rowNote(rowTarget("subagent", c), c?.subagents?.effort, "loại agent có effort riêng thì dùng của nó") },
      { row: "desk", label: "Ultradesk", value: effortText(c?.desk?.effort, "như subagent"), note: rowNote(rowTarget("desk", c), c?.desk?.effort, "đổi riêng từng run trên thẻ duyệt") },
      { row: "deskSize", label: "Quy mô ultradesk", value: deskSettings(c ?? {}).size, note: { text: "mặc định trên thẻ duyệt (small → unrestricted)", fg: color.tx3 } },
    ]
  }
  const model = () => (state.provider && state.model ? `${providerName(state.provider)} · ${state.model}` : "chưa chọn model")

  return (
    <DialogFrame title={`Effort · ${model()}`} hint="↑↓ chọn · ←→ đổi (lưu ngay) · enter/esc đóng · ctrl+t đổi nhanh effort phiên chính">
      <Show when={config()} fallback={<text fg={color.tx3}>Đang đọc cấu hình…</text>}>
        <For each={lines()}>
          {(l) => (
            <box flexDirection="row" height={1} flexShrink={0}>
              <text wrapMode="none" flexShrink={0} fg={row() === l.row ? color.tang : color.tx}>
                {`${row() === l.row ? "❯ " : "  "}${l.label.padEnd(17)}`}
              </text>
              <text wrapMode="none" flexShrink={0} fg={row() === l.row ? color.tx : color.tx2}>
                <span style={{ bold: row() === l.row }}>{`◂ ${l.value} ▸`.padEnd(18)}</span>
              </text>
              <text wrapMode="none" flexShrink={1} fg={l.note.fg}>
                {`  ${l.note.text}`}
              </text>
            </box>
          )}
        </For>
        <text fg={color.tx3} marginTop={1} wrapMode="word">
          {`Effort cao: model nghĩ lâu hơn, trả lời chậm hơn và tốn token/quota hơn. auto = mặc định của provider. Mỗi model nhớ mức riêng và chỉ hiện các mức nó có. Ký hiệu: ${EFFORT_LEVELS.map((e) => `${EFFORT_SYMBOL[e]} ${e}`).join(" · ")}. off tắt suy luận; model nhỏ có thể bỏ công cụ và đoán số liệu.`}
        </text>
      </Show>
    </DialogFrame>
  )
}
