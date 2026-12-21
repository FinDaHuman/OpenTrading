import type { KeyEvent, ScrollBoxRenderable } from "@opentui/core"
import { useTerminalDimensions } from "@opentui/solid"
import { createEffect, createMemo, createSignal, For, Match, onCleanup, Show, Switch, type JSX } from "solid-js"
import type { FieldCount } from "../../../core/memory/notebook/form-model"
import { useKeys } from "../../ui/keys"
import { blocked, leaveNotebookForm, setState, state } from "../../state"
import { color } from "../../theme"
import { DialogFrame } from "../frame"
import { ButtonRow, ChoiceRow, FieldLabel, Lines, TextBox, type ChoiceOption } from "./fields"

/**
  * Khung mà mọi form notebook dùng chung: tiêu đề, "đang sửa từ bản N", các trường, số đếm, cảnh báo, nút, và
  * các câu hỏi mà một lần lưu có thể cần (cảnh báo cần chấp nhận, thay đổi cần xem lại, một xung đột). Phím: Tab / Shift+Tab
  * di chuyển, một chữ số chọn một tuỳ chọn hoặc một lựa chọn, Enter trên một nút sẽ bấm nó. Esc, và Ctrl+C (mà ứng dụng
  * biến thành `notebookFormAskLeave`), đóng ngay khi không có gì thay đổi và hỏi trước nếu ngược lại.
  * Các trường, ghi chú và thông báo cuộn được; tiêu đề và các nút luôn ở trên màn hình, và trường đang
  * focus được cuộn vào tầm nhìn, nên một form dài vẫn dùng được trong một terminal thấp.
 */

export interface FormField {
  id: string
  label: string
  kind: "line" | "text" | "choice"
  /** Các trường text: giá trị lúc mount (form mount lại các trường để nạp một phiên bản khác). */
  initial?: string
  onChange?: (value: string) => void
  placeholder?: string
  /** Enter trong một trường một dòng; mặc định nó chuyển sang trường kế tiếp. */
  onEnter?: () => void
  options?: readonly ChoiceOption[]
  value?: string
  onPick?: (value: string) => void
  /** Được hiển thị, không focus được (mục của một entry đang được sửa). */
  locked?: boolean
  showHints?: boolean
  count?: FieldCount
  hint?: string
}

export interface FormButton {
  id: string
  label: string
  enabled: boolean
  run: () => void
}

export interface StepChoice {
  label: string
  /** Bỏ qua: quay lại form. */
  run?: () => void
}

/** Một câu hỏi chiếm khung cho đến khi được trả lời; bản nháp vẫn giữ nguyên. */
export interface FormStep {
  title: string
  lines?: readonly string[]
  body?: () => JSX.Element
  choices: readonly StepChoice[]
  /** Lựa chọn mà Enter chọn (chỉ số); mặc định là lựa chọn đầu tiên. */
  enterPicks?: number
  accent?: string
}

export function createFormUi() {
  const [step, setStep] = createSignal<FormStep>()
  const [error, setError] = createSignal<string>()
  const [generation, setGeneration] = createSignal(0)
  return {
    step,
    setStep,
    error,
    setError,
    generation,
    /** Mount lại các trường text, sau khi bản nháp đã bị thay (một phiên bản khác được nạp). */
    reload: () => setGeneration((g) => g + 1),
  }
}
export type FormUi = ReturnType<typeof createFormUi>

/**
  * Số hàng mà phần cuộn để lại cho mọi thứ khác trên màn hình: các dòng trạng thái của ứng dụng, đường kẻ của hộp thoại,
  * tiêu đề, phụ đề, gợi ý và lề, và hàng nút.
 */
const CHROME_ROWS = 16

const isEnter = (evt: KeyEvent) => evt.name === "return" || evt.name === "kpenter"
const digit = (evt: KeyEvent) => (/^[1-9]$/.test(evt.sequence ?? "") && !evt.ctrl && !evt.meta ? Number(evt.sequence) : 0)

export function FormFrame(props: {
  ui: FormUi
  title: string
  subtitle?: string
  /** Các dòng cố định phía trên các trường (nơi một quyết định được giữ, một mã đã đổi tên). */
  notes?: readonly string[]
  fields: readonly FormField[]
  /** Các dòng dưới các trường: danh sách, giới hạn đang áp dụng, lý do nút xác nhận bị tắt. */
  info?: readonly string[]
  /** Các dòng đỏ: vì sao form không thể xác nhận lúc này. */
  problems?: readonly string[]
  /** Các dòng vàng: cảnh báo không chặn. */
  warnings?: readonly string[]
  buttons: readonly FormButton[]
  dirty: boolean
}) {
  const [focus, setFocus] = createSignal<string>()
  const [asking, setAsking] = createSignal(false)
  const focusable = createMemo(() => [
    ...props.fields.filter((f) => !f.locked).map((f) => f.id),
    ...props.buttons.map((b) => b.id),
  ])
  const focused = createMemo(() => {
    const ids = focusable()
    const at = focus()
    return at !== undefined && ids.includes(at) ? at : ids[0]
  })
  const move = (by: number) => {
    const ids = focusable()
    const at = Math.max(0, ids.indexOf(focused() ?? ""))
    setFocus(ids[(at + by + ids.length) % ids.length])
  }
  const typing = () => !props.ui.step() && !asking() && !blocked()
  const fieldIds = createMemo(() => props.fields.map((f) => f.id))
  const field = (id: string) => props.fields.find((f) => f.id === id)

  const dims = useTerminalDimensions()
  let scroll: ScrollBoxRenderable | undefined
  const rowId = (id: string) => `notebook-field-${id}`
  // Sau layout (vị trí chỉ biết được khi khung đã được bố trí): đưa trường đang focus vào tầm nhìn.
  createEffect(() => {
    const at = focused()
    props.ui.generation()
    setTimeout(() => {
      if (!scroll || scroll.isDestroyed || !at) return
      if (props.fields.some((f) => f.id === at)) scroll.scrollChildIntoView(rowId(at))
    }, 0)
  })

  createEffect(() => setState("notebookFormDirty", props.dirty))
  // Ctrl+C đến ứng dụng trước: trên một form đã thay đổi nó đặt flag này thay vì đóng.
  createEffect(() => {
    if (!state.notebookFormAskLeave) return
    setState("notebookFormAskLeave", false)
    setAsking(true)
  })
  onCleanup(() => setState({ notebookFormDirty: false, notebookFormAskLeave: false }))

  const leave = () => (props.dirty ? setAsking(true) : leaveNotebookForm())

  useKeys((evt) => {
    if (evt.eventType === "release") return
    if (asking()) {
      evt.preventDefault()
      // Enter giữ lại bản nháp: bỏ nó cần bấm rõ ràng "1".
      if (digit(evt) === 1) return leaveNotebookForm()
      if (digit(evt) === 2 || isEnter(evt) || evt.name === "escape") return setAsking(false)
      return
    }
    const step = props.ui.step()
    if (step) {
      const n = digit(evt) || (isEnter(evt) ? (step.enterPicks ?? 0) + 1 : 0)
      if (n > 0 || evt.name === "escape") evt.preventDefault()
      const choice = evt.name === "escape" ? step.choices.at(-1) : step.choices[n - 1]
      if (!choice) return
      props.ui.setStep(undefined)
      return choice.run?.()
    }
    if (evt.name === "tab") {
      evt.preventDefault()
      return move(evt.shift ? -1 : 1)
    }
    if (evt.name === "escape") {
      evt.preventDefault()
      return leave()
    }
    const at = focused()
    const f = at ? field(at) : undefined
    if (f?.kind === "choice" && f.options && !f.locked) {
      const opts = f.options
      const now = opts.findIndex((o) => o.value === f.value)
      let pick = -1
      if (digit(evt) > 0 && digit(evt) <= opts.length) pick = digit(evt) - 1
      else if (evt.name === "right" || evt.name === "space") pick = (now + 1) % opts.length
      else if (evt.name === "left") pick = now <= 0 ? opts.length - 1 : now - 1
      if (pick >= 0) {
        evt.preventDefault()
        f.onPick?.(opts[pick]!.value)
      }
      return
    }
    const button = props.buttons.find((b) => b.id === at)
    if (button && isEnter(evt)) {
      evt.preventDefault()
      if (button.enabled) {
        props.ui.setError(undefined)
        button.run()
      }
    }
  })

  return (
    <DialogFrame
      title={props.title}
      subtitle={props.subtitle}
      accent={props.ui.step()?.accent}
      hint={
        asking() || props.ui.step()
          ? "số để chọn · esc: lựa chọn cuối"
          : "tab/shift+tab chuyển ô · số chọn ngăn · enter trên nút để bấm · esc đóng"
      }
    >
      <Switch>
        <Match when={asking()}>
          <text fg={color.tham}>Bỏ nội dung đang sửa?</text>
          <text fg={color.tx}>{"[1] Bỏ   [2] Sửa tiếp"}</text>
        </Match>
        <Match when={props.ui.step()}>
          {(step) => (
            <box flexDirection="column">
              <text fg={step().accent ?? color.tx} wrapMode="word">
                {step().title}
              </text>
              <Lines lines={step().lines ?? []} fg={color.tham} />
              {step().body?.()}
              <text fg={color.tx} marginTop={1} wrapMode="word">
                {step()
                  .choices.map((c, i) => `[${i + 1}] ${c.label}`)
                  .join("   ")}
              </text>
            </box>
          )}
        </Match>
        <Match when={true}>
          <scrollbox
            ref={(r: ScrollBoxRenderable) => (scroll = r)}
            // Một giới hạn cố định thay vì co lại: một phần tử con co lại cũng sẽ ép các hàng tiêu đề của khung.
            flexShrink={0}
            maxHeight={Math.max(4, dims().height - CHROME_ROWS)}
            scrollY
            backgroundColor={color.panel}
          >
          <Lines lines={props.notes ?? []} fg={color.tham} />
          <Show when={props.ui.generation() + 1} keyed>
            <For each={fieldIds()}>
              {(id) => {
                const f = () => field(id)
                return (
                  <Show when={f()}>
                    {(get) => (
                      <box id={rowId(id)} flexDirection="column" marginTop={get().kind === "choice" ? 1 : 0}>
                        <Show
                          when={get().kind === "choice"}
                          fallback={
                            <>
                              <FieldLabel label={get().label} focused={focused() === id} count={get().count} hint={get().hint} />
                              <box paddingLeft={4}>
                                <TextBox
                                  initial={get().initial ?? ""}
                                  multiline={get().kind === "text"}
                                  focused={typing() && focused() === id}
                                  placeholder={get().placeholder}
                                  onChange={(v) => get().onChange?.(v)}
                                  onEnter={() => (get().onEnter ? get().onEnter!() : move(1))}
                                />
                              </box>
                            </>
                          }
                        >
                          <ChoiceRow
                            label={get().label}
                            focused={focused() === id}
                            options={get().options ?? []}
                            value={get().value}
                            locked={get().locked}
                            showHints={get().showHints}
                          />
                        </Show>
                      </box>
                    )}
                  </Show>
                )
              }}
            </For>
          </Show>
          <box flexDirection="column" marginTop={1}>
            <Lines lines={props.info ?? []} />
            <Lines lines={props.problems ?? []} fg={color.giam} />
            <Lines lines={props.warnings ?? []} fg={color.tham} />
            <Show when={props.ui.error()}>{(e) => <Lines lines={[e()]} fg={color.giam} />}</Show>
          </box>
          </scrollbox>
          <box marginTop={1} flexShrink={0}>
            <ButtonRow buttons={props.buttons} focused={focused()} />
          </box>
        </Match>
      </Switch>
    </DialogFrame>
  )
}
