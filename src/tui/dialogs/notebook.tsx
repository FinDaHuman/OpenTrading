import { useKeys } from "../ui/keys"
import { createEffect, createMemo, createResource, createSignal, Match, Show, Switch, type JSX } from "solid-js"
import { cardsSwitchOn, loadConfig } from "../../core/config"
import type { NotebookAdmin, NotebookEntry, NotebookGroup, ThesisStateChoice } from "../../core/memory/notebook/admin"
import { formatDate, THESIS_STATE_LABEL } from "../../core/memory/notebook/render"
import { closeDialog } from "../state"
import { say } from "../notify"
import { redactOpen } from "../session"
import type { RedactionCheck } from "../../core/memory/redaction/check"
import { color } from "../theme"
import { DialogFrame } from "./frame"
import { Picker } from "./picker"
import { showNotebookForm } from "./notebook-form/open"
import type { NotebookFormRequest } from "../state"

const GROUPS: { group: NotebookGroup; name: string }[] = [
  { group: "constraint", name: "Ràng buộc" },
  { group: "style", name: "Cách trình bày" },
  { group: "thesis", name: "Luận điểm" },
  { group: "lesson", name: "Bài học" },
  { group: "decision", name: "Quyết định" },
]
const ONE: Record<NotebookGroup, string> = {
  constraint: "ràng buộc",
  style: "cách trình bày",
  thesis: "luận điểm",
  lesson: "bài học",
  decision: "quyết định",
}

const keyOf = (e: Pick<NotebookEntry, "group" | "id">) => `${e.group}:${e.id}`
const label = (e: NotebookEntry) => (e.group === "thesis" || e.group === "decision" ? e.title : `#${e.id} ${e.title}`)
const hint = (e: NotebookEntry) =>
  e.group === "decision" ? formatDate(e.createdAt) : [`bản ${e.version}`, e.state].filter(Boolean).join(" · ")

/**
  * /memory cho notebook: năm nhóm mà người dùng đã lưu, toàn văn của một mục, xoá nó, sửa nó
  * trong form của nó (quyết định được ghi thêm, không bao giờ sửa), trạng thái của một luận điểm, và xuất ra Markdown.
  * Xoá và đổi trạng thái sẽ hỏi trước và nêu phiên bản trên màn hình, nên một phiên bản được lưu trong lúc đó ở
  * cửa sổ khác không bao giờ bị thay đổi nhầm.
 */

const STATES: ThesisStateChoice[] = ["watching", "refuted", "closed"]

/** Form sửa một mục, được mở y hệt như lệnh notebook của nó sẽ mở. */
function editRequest(e: NotebookEntry): NotebookFormRequest | undefined {
  switch (e.group) {
    case "constraint":
    case "style":
      return { group: "constraint", edit: { id: e.id } }
    case "thesis":
      return { group: "thesis", alias: e.title }
    case "lesson":
      return { group: "lesson", edit: { id: e.id } }
    case "decision":
      return undefined
  }
}
/**
  * Tab Sổ ghi nhớ của /memory. `redaction`: phép kiểm tra của runtime, để một lần xoá che cuộc hội thoại đang mở
  * ngay lập tức. `header`: hàng tab; `onLock`: true khi một mục đang mở, để lúc đó ←/→ không chuyển tab được.
 */
export function NotebookDialog(props: {
  admin: NotebookAdmin
  redaction?: RedactionCheck
  header?: JSX.Element
  onLock?: (locked: boolean) => void
}) {
  const [entries, setEntries] = createSignal(props.admin.entries())
  // Công tắc thẻ gợi ý (spec 007) nằm trong /config; hiển thị ở đây giống nút bật/tắt auto-memory của Claude Code.
  const [config] = createResource(loadConfig)
  // Đọc ngay sau mỗi lần liệt kê: một store không đọc được phải hiển thị đúng như vậy, không bao giờ như một notebook rỗng.
  const [problem, setProblem] = createSignal(props.admin.problem())
  const reload = () => {
    setEntries(props.admin.entries())
    setProblem(props.admin.problem())
  }
  const [open, setOpen] = createSignal<string>()
  const [confirming, setConfirming] = createSignal(false)
  // Đổi trạng thái luận điểm: chọn một trong ba, rồi xác nhận.
  const [stating, setStating] = createSignal(false)
  const [nextState, setNextState] = createSignal<ThesisStateChoice>()
  const selected = createMemo(() => entries().find((e) => keyOf(e) === open()))
  createEffect(() => props.onLock?.(selected() !== undefined))

  function remove(entry: NotebookEntry) {
    const result = props.admin.remove(entry.group, { id: entry.id, version: entry.version })
    say(result.message, result.ok ? "success" : "error", result.ok ? 12000 : 8000)
    // Che cuộc hội thoại đang mở ngay bây giờ; redactOpen để việc đó cho lượt kế tiếp khi một lượt hoặc compaction đang chạy.
    if (result.ok && (entry.group === "lesson" || entry.group === "thesis")) void redactOpen(props.redaction)
    setConfirming(false)
    if (result.ok || result.reason === "deleted") setOpen(undefined)
    reload()
  }

  function changeState(entry: NotebookEntry, to: ThesisStateChoice) {
    const result = props.admin.setThesisState(entry.id, entry.version!, to)
    say(result.message, result.ok ? "success" : "error")
    setNextState(undefined)
    if (result.ok || (!result.ok && result.reason === "deleted")) setOpen(undefined)
    reload()
  }

  useKeys((evt) => {
    if (evt.eventType === "release") return
    if (evt.name === "escape") {
      if (confirming()) return setConfirming(false)
      if (nextState()) return setNextState(undefined)
      if (stating()) return setStating(false)
      return open() ? setOpen(undefined) : closeDialog()
    }
    const entry = selected()
    if (!entry) {
      // Bộ lọc của danh sách nhận các chữ cái được gõ, nên xuất ra nằm ở Ctrl+X.
      if (evt.ctrl && evt.name === "x") {
        evt.preventDefault()
        showNotebookForm({ group: "export" }, true)
      }
      return
    }
    const to = nextState()
    if (to) {
      if (evt.name === "return") {
        // Danh sách quay lại dưới lần bấm phím này: bộ lọc của nó không được nhận cùng Enter đó.
        evt.preventDefault()
        changeState(entry, to)
      }
      return
    }
    if (stating()) {
      const pick = STATES[Number(evt.sequence) - 1]
      if (pick) {
        setStating(false)
        setNextState(pick)
      }
      return
    }
    if (confirming() && evt.name === "return") remove(entry)
    else if (confirming()) return
    else if (evt.name === "d") setConfirming(true)
    else if (evt.name === "s") {
      const request = editRequest(entry)
      if (!request) return
      // Trường đầu tiên của form nhận focus dưới lần bấm phím này: nó không được nhận luôn cả chữ "s".
      evt.preventDefault()
      showNotebookForm(request, true)
    } else if (evt.name === "t" && entry.group === "thesis") setStating(true)
  })

  const detailHint = (e: NotebookEntry) =>
    confirming() || nextState()
      ? "enter xác nhận · esc huỷ"
      : stating()
        ? "số để chọn · esc huỷ"
        : e.group === "decision"
          ? "d xoá · esc quay lại"
          : e.group === "thesis"
            ? "s sửa · t đổi trạng thái · d xoá · esc quay lại"
            : "s sửa · d xoá · esc quay lại"

  const items = () =>
    GROUPS.flatMap(({ group, name }) => {
      const of = entries().filter((e) => e.group === group)
      const heading = `${name} (${of.length})`
      return of.map((e) => ({ label: label(e), hint: hint(e), mark: "●", group: heading, value: keyOf(e) }))
    })

  return (
    <Switch>
      <Match when={selected()}>
        {(entry) => (
          <DialogFrame
            title={`Sổ ghi nhớ · ${ONE[entry().group]} · ${label(entry())}`}
            hint={detailHint(entry())}
          >
            <text fg={color.tx} wrapMode="word">
              {entry().detail}
            </text>
            <Show when={stating()}>
              <text fg={color.tham} marginTop={1} wrapMode="word">
                {`Đổi trạng thái luận điểm ${entry().title} (đang xem bản ${entry().version}): ` +
                  STATES.map((st, i) => `[${i + 1}] ${THESIS_STATE_LABEL[st]}`).join("   ")}
              </text>
            </Show>
            <Show when={nextState()}>
              {(to) => (
                <text fg={color.tham} marginTop={1} wrapMode="word">
                  {`Đổi trạng thái sang «${THESIS_STATE_LABEL[to()]}»? Không tạo bản mới. ` +
                    "Nếu nơi khác vừa lưu bản mới hơn thì không đổi."}
                </text>
              )}
            </Show>
            <Show when={confirming()}>
              <text fg={color.tham} marginTop={1} wrapMode="word">
                {entry().version === undefined
                  ? `Xoá ${ONE[entry().group]} này khỏi ứng dụng?`
                  : `Xoá ${ONE[entry().group]} này (đang xem bản ${entry().version})? Nếu nơi khác vừa lưu bản mới hơn thì không xoá.`}
              </text>
            </Show>
          </DialogFrame>
        )}
      </Match>
      <Match when={true}>
        <DialogFrame
          title={`Sổ ghi nhớ · ${entries().length}`}
          header={props.header}
          hint={`enter xem · ctrl+x xuất Markdown${props.header ? " · ←/→ đổi tab" : ""} · esc đóng`}
        >
          <Show when={config()}>
            {(c) => (
              <text fg={color.tx3} marginBottom={1}>
                {`${entries().length} mục · thẻ gợi ý: ${cardsSwitchOn(c()) ? "bật" : "tắt"} · đổi ở tab Cài đặt`}
              </text>
            )}
          </Show>
          <Show when={problem()}>
            <text fg={color.tham} wrapMode="word" marginBottom={1}>
              {`△ ${problem()}`}
            </text>
          </Show>
          <Show
            when={entries().length > 0 || problem()}
            fallback={
              <text fg={color.tx2} wrapMode="word">
                Sổ ghi nhớ còn trống. Ghi bằng /nho (ràng buộc, cách trình bày), /luandiem {"<mã>"}, /baihoc, /quyetdinh {"<mã>"}.
              </text>
            }
          >
            <Picker items={items()} onPick={setOpen} rows={14} />
          </Show>
        </DialogFrame>
      </Match>
    </Switch>
  )
}
