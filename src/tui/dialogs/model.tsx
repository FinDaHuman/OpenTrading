import { useKeys } from "../ui/keys"
import { createMemo, createSignal, Match, onCleanup, onMount, Show, Switch } from "solid-js"
import { catalogStatus, onCatalogChange, refreshCatalog, type CatalogProvider, type CatalogStatus } from "../../core/catalog"
import { saveConfig } from "../../core/config"
import { EFFORT_SYMBOL, effortDetail, supportedEfforts, withEffort, type Effort } from "../../core/effort"
import { rememberedEffort, syncEffort } from "./effort"
import { saveModelPrefs, sameModel, toggleFavorite, withRecent, type ModelRef } from "../../core/model-prefs"
import type { ProviderId } from "../../core/providers"
import { say, saySaveFailure } from "../notify"
import { blocked, closeDialog, NO_CACHE_USAGE, providerName, setState, state } from "../state"
import { color } from "../theme"
import { DialogFrame } from "./frame"
import { choiceKey, modelChoices, pickableAdded, type ModelChoice } from "./model-choices"
import { Picker } from "./picker"

type Choice = ModelChoice | "manual"

let saving = Promise.resolve()

/**
  * Ghi nhớ các tuỳ chọn; một lần ghi thất bại sẽ được báo, không ném lỗi (bản thân việc chuyển đã thành công).
  * Các lần ghi đi lần lượt: hai lần rename vào model.json cùng lúc có thể thất bại trên Windows.
 */
function persist() {
  saving = saving.then(async () => {
    try {
      await saveModelPrefs(state.modelPrefs)
    } catch (error) {
      say(`Không lưu được danh sách model yêu thích: ${error instanceof Error ? error.message : String(error)}`, "warning")
    }
  })
  return saving
}

/** Resolve khi mọi lần ghi tuỳ chọn đã bắt đầu cho đến giờ đều xong (các test dọn dẹp sau đó). */
export const modelPrefsSaved = () => saving

/** Một model theo dạng effort.ts cần; undefined khi provider của nó không có trong catalog. */
function targetOf(ref: ModelRef): { provider: CatalogProvider; model: string } | undefined {
  const provider = state.catalog[ref.provider] as CatalogProvider | undefined
  return provider ? { provider, model: ref.model } : undefined
}

type Level = Effort | "auto"

/** 12:45 cho hôm nay, 14/12 12:45 cho ngày khác. */
export function catalogTime(at: number, now = Date.now()) {
  const d = new Date(at)
  const two = (n: number) => String(n).padStart(2, "0")
  const time = `${two(d.getHours())}:${two(d.getMinutes())}`
  return new Date(now).toDateString() === d.toDateString() ? time : `${two(d.getDate())}/${two(d.getMonth() + 1)} ${time}`
}

/** Dòng dưới danh sách model: catalog đã cũ bao lâu, một lần tải đang chạy, hoặc vì sao nó thất bại. */
export function catalogLine(status: CatalogStatus, loading: boolean) {
  const when = status.fetchedAt !== undefined ? catalogTime(status.fetchedAt) : undefined
  if (loading) return "Đang tải danh mục model từ models.dev…"
  if (status.lastError) return `Không tải được danh mục (${status.lastError})${when ? ` · đang dùng bản ${when}` : ""} · ctrl+r thử lại`
  return `Danh mục models.dev${when ? ` · cập nhật ${when}` : ""} · ctrl+r tải lại`
}

/**
  * Bước effort của /model: auto và các mức mà model này nhận. Mức đã lưu cho model
  * này được tô sáng; enter trên nó trước khi di chuyển sẽ không lưu gì (picker của Claude Code chỉ ghi
  * khi người dùng đã di chuyển).
 */
function EffortStep(props: { model: ModelRef; onPick: (effort?: { level: Effort | undefined }) => void }) {
  const target = targetOf(props.model)!
  const levels = supportedEfforts(target)
  const preset: Level = rememberedEffort(props.model.provider, props.model.model) ?? "auto"
  let moved = false
  const now = (level: Level) => (level === preset ? "đã lưu cho model này" : undefined)
  const items = (["auto", ...levels] as Level[]).map((level) => ({
    label: level,
    mark: level === "auto" ? " " : EFFORT_SYMBOL[level],
    hint: [now(level), level === "auto" ? "để provider tự chọn" : level === "off" ? "tắt suy luận" : undefined, level === "xhigh" || level === "max" ? "tốn quota nhanh hơn" : undefined].filter(Boolean).join(" · "),
    right: level === "auto" ? "mặc định của model" : effortDetail(target, level),
    value: level,
  }))
  return (
    <DialogFrame title={`Effort cho ${props.model.model}`} hint="enter lưu model + effort · esc quay lại">
      <Picker<Level>
        items={items}
        onPick={(level) => props.onPick(!moved && level === preset ? undefined : { level: level === "auto" ? undefined : level })}
        onHighlight={() => (moved = true)}
        rows={6}
        placeholder="gõ để lọc…"
        itemKey={(item) => item.value}
        initialKey={preset}
      />
      <text fg={color.tx3} marginTop={1} wrapMode="word">
        Effort cao: model nghĩ lâu hơn, trả lời chậm hơn, tốn token/quota hơn. Đổi sau bằng /effort hoặc ctrl+t; tắt bước này trong /config.
      </text>
    </DialogFrame>
  )
}

/**
  * /model, theo hộp thoại model của opencode: ★ yêu thích, model gần đây, rồi mỗi
  * provider đã kết nối dưới tiêu đề riêng của nó. ctrl+f gắn sao cho model đang tô sáng, ←/→ nhảy giữa
  * các nhóm, gõ phím để lọc trên tất cả các nhóm (trong lúc đó các nhóm lối tắt bị ẩn). Enter trên một
  * model có các mức effort sẽ chuyển sang {@link EffortStep}; esc ở đó quay lại danh sách.
 */
export function ModelDialog() {
  const [manual, setManual] = createSignal(false)
  const [status, setStatus] = createSignal(catalogStatus())
  const [loading, setLoading] = createSignal(false)
  const initialFilter = state.modelFilter
  setState("modelFilter", "")

  const current = () => (state.provider && state.model ? { provider: state.provider, model: state.model } : undefined)
  const items = createMemo(() => modelChoices({ prefs: state.modelPrefs, current: current() }))

  // Danh sách như lúc một model chuyển sang bước effort: esc ở đó quay lại nó.
  let listFilter = initialFilter
  let listKey: string | undefined
  const [effortFor, setEffortFor] = createSignal<ModelRef>()

  /**
    * Một model có nhiều hơn một mức effort sẽ chuyển sang bước effort trước (giống popup
    * reasoning của Codex; config `ui.askEffort` tắt nó đi); không gì được lưu cho đến lúc đó.
   */
  function choose(choice: Choice) {
    if (choice === "manual") return setManual(true)
    if (choice.unavailable) {
      const reload = choice.unavailable === "không còn trong danh mục" ? " ctrl+r để tải lại danh mục," : ""
      return say(`Không dùng được ${choice.model}: ${choice.unavailable}.${reload} ctrl+f để bỏ khỏi yêu thích.`, "error")
    }
    const ref: ModelRef = { provider: choice.provider, model: choice.model }
    const target = targetOf(ref)
    if (state.askEffort && target && supportedEfforts(target).length > 1) return setEffortFor(ref)
    return apply(ref)
  }

  /**
    * Chuyển sang `ref`; `effort` chỉ khi người dùng đã chọn một mức (undefined = auto), được lưu cho
    * model đó. Nếu không có, model chạy ở mức nó đã lưu sẵn.
   */
  async function apply(ref: ModelRef, effort?: { level: Effort | undefined }) {
    const target = targetOf(ref)
    const saved = await saveConfig((c) => ({ ...ref, ...(effort && target ? withEffort(c, target, effort.level) : {}) }))
    // Một model khác chưa cache gì của cuộc hội thoại này.
    const changed = ref.provider !== state.provider || ref.model !== state.model
    setState({ provider: ref.provider, model: ref.model, modelPrefs: withRecent(state.modelPrefs, ref), ...(changed ? NO_CACHE_USAGE : {}) })
    syncEffort(saved)
    void persist()
    const levels = target ? supportedEfforts(target) : []
    const runs = target && levels.length > 0 ? ` · effort ${state.effort ?? "auto"}` : ""
    say(`Model: ${providerName(ref.provider)} · ${ref.model}${runs}`, "success")
    closeDialog()
  }

  /**
    * Cập nhật catalog: khi mở chỉ khi bản sao đã cũ một giờ (hoặc một `ot` khác
    * đã ghi bản mới hơn), khi bấm ctrl+r thì luôn luôn. Danh sách cập nhật theo qua onCatalogChange của app.tsx;
    * phần này cho biết kết quả ra sao.
   */
  async function reloadCatalog(force: boolean) {
    // Khi mở, phần lớn các lần làm mới không tải gì: "Đang tải…" chỉ hiện khi một lần mất chút thời gian.
    const shown = setTimeout(() => setLoading(true), force ? 0 : 150)
    const result = await refreshCatalog({ force })
    clearTimeout(shown)
    setLoading(false)
    setStatus(catalogStatus())
    if (!result.ok) {
      if (force) say(`Không tải được danh mục model: ${result.reason}. Vẫn dùng bản đang có.`, "warning")
      return
    }
    const added = pickableAdded(result.added)
    if (added.length > 0) {
      const names = added.slice(0, 3).map((a) => state.catalog[a.provider]?.models[a.model]?.name ?? a.model)
      const more = added.length > 3 ? `, và ${added.length - 3} model khác` : ""
      say(`Danh mục đã cập nhật: +${added.length} model mới (${names.join(", ")}${more})`, "success", 6000)
    } else if (force) say(result.changed ? "Đã tải lại danh mục, không có model mới." : "Danh mục model đã mới nhất.", "success", 2500)
  }
  onMount(() => void reloadCatalog(false))
  // Một lần tải do một lượt khởi động có thể xong khi danh sách đang mở: dòng này hiển thị thời gian mới.
  onCleanup(onCatalogChange(() => setStatus(catalogStatus())))

  function star(ref: ModelRef) {
    const on = !state.modelPrefs.favorite.some((f) => sameModel(f, ref))
    setState("modelPrefs", toggleFavorite(state.modelPrefs, ref))
    void persist()
    say(on ? `Đã thêm ${ref.model} vào yêu thích` : `Đã bỏ ${ref.model} khỏi yêu thích`, "success", 2500)
  }

  const [manualError, setManualError] = createSignal<string>()

  /**
    * Nhập tay là `provider/model-id`, hoặc chỉ `model-id` cho provider hiện tại. Input
    * không có model id giữ hộp thoại mở kèm lý do; không gì được lưu.
   */
  function chooseManual(text: string) {
    const value = text.trim()
    if (!value) return setManualError("Nhập model id.")
    const slash = value.indexOf("/")
    const head = slash > 0 ? value.slice(0, slash).trim() : ""
    const connected = head && state.connected.includes(head)
    const model = (connected ? value.slice(slash + 1) : value).trim()
    // "groq/", "/" hoặc "a/": không còn model id nào để lưu.
    if (!model || model.startsWith("/") || model.endsWith("/")) {
      return setManualError(`Thiếu model id${connected ? ` sau "${head}/"` : ""}. Dạng provider/model-id.`)
    }
    setManualError(undefined)
    if (connected) return choose({ provider: head as ProviderId, model })
    if (state.provider) return choose({ provider: state.provider, model })
    setManualError(`Provider "${head || value}" chưa kết nối. Gõ /connect trước, hoặc dùng ${state.connected.join(", ")}.`)
  }

  useKeys((evt) => {
    if (evt.eventType === "release" || evt.name !== "escape") return
    if (effortFor()) setEffortFor(undefined)
    else if (manual()) setManual(false)
    else closeDialog()
  })

  return (
    <Switch>
      <Match when={state.connected.length === 0}>
        <DialogFrame title="Chọn model" hint="esc đóng">
          <text fg={color.tham}>Chưa kết nối provider nào. Gõ /connect trước.</text>
        </DialogFrame>
      </Match>
      <Match when={effortFor()}>
        {(ref) => <EffortStep model={ref()} onPick={(effort) => saySaveFailure(apply(ref(), effort))} />}
      </Match>
      <Match when={manual()}>
        <DialogFrame title="Nhập model id" hint="enter lưu · esc quay lại">
          <text fg={color.tx3}>{`Dạng provider/model, ví dụ ${state.connected[0]}/<model-id>`}</text>
          <input
            focused={!blocked()}
            placeholder="provider/model-id"
            textColor={color.tx}
            focusedTextColor={color.tx}
            backgroundColor={color.panel2}
            focusedBackgroundColor={color.panel2}
            onSubmit={(v: unknown) => typeof v === "string" && saySaveFailure(Promise.resolve(chooseManual(v)))}
          />
          <Show when={manualError()}>
            <text fg={color.giam} marginTop={1} wrapMode="word">
              {manualError()}
            </text>
          </Show>
        </DialogFrame>
      </Match>
      <Match when={true}>
        <DialogFrame title={`Chọn model · ${state.connected.length} provider`} hint="ctrl+f yêu thích · ←/→ nhảy nhóm · enter chọn · esc đóng">
          <Picker<Choice>
            items={[...items(), { label: "+ Nhập model id thủ công", group: "Khác", value: "manual" as Choice }]}
            onPick={(c) => {
              const item = items().find((i) => i.value === c)
              listKey = item ? choiceKey(item) : "manual"
              saySaveFailure(Promise.resolve(choose(c)))
            }}
            rows={14}
            initialFilter={listFilter}
            onFilter={(text) => (listFilter = text)}
            initialKey={listKey}
            placeholder="gõ tên model hoặc provider để lọc…"
            itemKey={(item) => (item.value === "manual" ? "manual" : choiceKey(item as never))}
            groupJump
            onKey={(evt, highlighted) => {
              if (evt.eventType === "release" || !evt.ctrl) return false
              if (evt.name === "r") {
                evt.preventDefault()
                if (!loading()) void reloadCatalog(true)
                return true
              }
              // ctrl+f sẽ di chuyển con trỏ của bộ lọc (emacs forward-char): thay vào đó nó gắn sao.
              if (evt.name !== "f") return false
              evt.preventDefault()
              if (highlighted && highlighted !== "manual") star({ provider: highlighted.provider, model: highlighted.model })
              return true
            }}
          />
          <text fg={status().lastError && !loading() ? color.tham : color.tx3} marginTop={1} wrapMode="word">
            {catalogLine(status(), loading())}
          </text>
        </DialogFrame>
      </Match>
    </Switch>
  )
}
