import { createResource, createSignal, type JSX } from "solid-js"
import { cardsAutoSave, cardsSwitchOn, loadConfig, memoryChoiceOf, saveConfig } from "../../core/config"
import { stillApplyLine } from "../../core/memory/binding/render"
import { closeMemory, createMemory, switchMemory, type MemoryChoice, type Runtime } from "../../core/runtime"
import { say } from "../notify"
import { color } from "../theme"
import { DialogFrame } from "./frame"
import { Picker } from "./picker"

/** Các lựa chọn memory, theo thứ tự liệt kê; label là thứ người dùng dùng để chọn. */
export const MEMORY_CHOICES: { value: MemoryChoice; label: string; hint: string; said: string }[] = [
  { value: "none", label: "Tắt", hint: "không dùng memory", said: "Đã tắt memory. Dữ liệu đã lưu vẫn còn trên đĩa và sẽ dùng lại khi bật." },
  {
    value: "notebook",
    label: "Sổ ghi nhớ",
    hint: "ràng buộc, luận điểm, bài học trong memory.db; xem, xoá bằng /memory",
    said: "Đã bật sổ ghi nhớ (memory.db trong thư mục dữ liệu). Xem, xoá bằng /memory; model đọc bằng memory_read.",
  },
]

/**
  * Chọn lại notebook chỉ mở lại nó khi nó đã mở thất bại (đường retry): một notebook đang khoẻ được
  * giữ nguyên, vì một provider mới sẽ quên những gì session này đã gửi cho model. True khi nó đã thay đổi.
 */
export async function saveMemoryChoice(runtime: Runtime, choice: MemoryChoice): Promise<boolean> {
  await saveConfig((current) => ({ memory: { ...current.memory, provider: choice } }))
  if (choice === runtime.memory.id && !(runtime.memory.problems?.() ?? []).length) {
    say(`Đang chọn «${MEMORY_CHOICES.find((c) => c.value === choice)!.label}»; không đổi gì.`, "info")
    return false
  }
  // Store cũ được đóng trước khi store mới mở: không bao giờ có hai kết nối của cửa sổ này vào memory.db.
  closeMemory(runtime)
  switchMemory(runtime, createMemory(choice, runtime.home))
  const problem = runtime.memory.problems?.()[0]
  if (choice === "notebook" && problem) say(problem, "error", 15000)
  else say(MEMORY_CHOICES.find((c) => c.value === choice)!.said, "success", 8000)
  return true
}

/** Theo từng runtime, các lựa chọn từ danh sách vẫn đang được áp dụng: danh sách khởi động chúng và không chờ. */
const applying = new WeakMap<Runtime, Promise<void>>()

/**
  * Resolve khi mọi lựa chọn đã thực hiện cho đến giờ với `runtime` đã được áp dụng (config đã lưu, store đã mở hoặc
  * đã đóng). Dùng cho teardown: một lựa chọn vẫn đang chạy khi memory của runtime bị đóng sẽ mở memory.db
  * sau đó, và sẽ không có gì đóng nó.
 */
export function memorySettingsSettled(runtime: Runtime): Promise<void> {
  return applying.get(runtime) ?? Promise.resolve()
}

function track(runtime: Runtime, run: Promise<void>) {
  // `finally` chuyển một lỗi sang một promise không ai xử lý, nên nó vẫn được báo như trước
  // (`void pick(…)`); bản thân `done` chỉ cho biết lựa chọn đã xong.
  const done = new Promise<void>((resolve) => void run.finally(resolve))
  applying.set(runtime, Promise.all([memorySettingsSettled(runtime), done]).then(() => {}))
}

/** Thẻ gợi ý (spec 007): một công tắc riêng của notebook, giống "Generate memories" của Codex. */
export async function toggleCardsSwitch() {
  let on = false
  await saveConfig((current) => {
    on = current.memory?.cards === false
    return { memory: { ...current.memory, cards: on } }
  })
  say(
    on
      ? "Đã bật thẻ gợi ý: model có thể đề xuất lưu một ràng buộc, cách trình bày hay bài học; chỉ lưu khi bạn xác nhận trong form."
      : "Đã tắt thẻ gợi ý. Sổ ghi nhớ vẫn dùng như cũ.",
    "success",
    8000,
  )
}

/** `memory.cardsAutoSave` (issue #307): một thẻ quy tắc hoặc phong cách trích lời của chính người dùng được lưu mà không qua form. */
export async function toggleCardsAutoSave() {
  let on = false
  await saveConfig((current) => {
    on = current.memory?.cardsAutoSave !== true
    return { memory: { ...current.memory, cardsAutoSave: on } }
  })
  say(
    on
      ? "Đã bật tự lưu thẻ gợi ý: ràng buộc hay cách trình bày có nội dung đúng nguyên văn lời bạn gõ ở tin nhắn đó được lưu ngay; thẻ model diễn đạt lại và bài học vẫn chờ bạn xác nhận. Xoá bằng /memory."
      : "Đã tắt tự lưu thẻ gợi ý: mọi thẻ chờ bạn xác nhận trong form.",
    "success",
    8000,
  )
}

/**
  * Memory bật hoặc tắt và công tắc thẻ gợi ý: /config › Memory và tab Cài đặt của /memory.
  * `header` thay cho tiêu đề (hàng tab); `onChanged` chạy sau khi một lựa chọn đã được lưu.
 */
export function MemorySettings(props: {
  runtime: Runtime
  hint: string
  header?: JSX.Element
  onChanged?: (what: MemoryChoice | "cards" | "cardsAutoSave") => void
}) {
  const [config, { refetch }] = createResource(loadConfig)
  // Memory của runtime được thay tại chỗ và không reactive: `changed` khiến view đọc lại nó.
  const [changed, setChanged] = createSignal(0)
  const running = () => (changed(), props.runtime.memory.id)
  const memoryChoice = (): MemoryChoice => (config() ? memoryChoiceOf(config()!) : (running() as MemoryChoice))
  const memoryProblem = () => (running() === "notebook" ? props.runtime.memory.problems?.()[0] : undefined)
  /**
    * Khi notebook tắt, các ràng buộc trong store vẫn đến được mọi agent: hãy nói rõ điều đó, và cách quản lý
    * chúng. Được đọc lại với mỗi lựa chọn (một đối tượng nguồn mới), và chỉ hiển thị khi lựa chọn hiện tại, một
    * giá trị reactive, không phải notebook: một resource giữ giá trị cuối của nó khi nguồn của nó trở nên rỗng.
   */
  const [stillApplies] = createResource(
    () => (memoryChoice() !== "notebook" ? { choice: memoryChoice() } : undefined),
    async () => {
      const read = await props.runtime.constraints.read("main_agent")
      if (read.state === "failed") return `Không đọc được ràng buộc trong kho memory (${read.failure.file}): ${read.failure.reason}.`
      return read.state === "loaded" && read.lines.length > 0 ? stillApplyLine(read.lines.length) : undefined
    },
  )

  async function pick(value: MemoryChoice | "cards" | "cardsAutoSave") {
    if (value === "cards") await toggleCardsSwitch()
    else if (value === "cardsAutoSave") await toggleCardsAutoSave()
    else await saveMemoryChoice(props.runtime, value)
    setChanged((n) => n + 1)
    await refetch()
    props.onChanged?.(value)
  }

  return (
    <DialogFrame title="Memory" header={props.header} hint={props.hint}>
      <text fg={color.tx3} wrapMode="word">
        Có hiệu lực ngay, không cần mở lại OpenTrading. Dữ liệu của lựa chọn khác vẫn giữ nguyên trên đĩa.
      </text>
      {memoryProblem() && (
        <text fg={color.tham} wrapMode="word">
          {memoryProblem()}
        </text>
      )}
      {memoryChoice() !== "notebook" && stillApplies() && (
        <text fg={color.tham} wrapMode="word">
          {stillApplies()}
        </text>
      )}
      <Picker
        items={[
          ...MEMORY_CHOICES.map((c) => ({
            label: c.label,
            hint: c.hint,
            mark: running() === c.value ? "●" : " ",
            value: c.value as MemoryChoice | "cards" | "cardsAutoSave",
          })),
          // Công tắc thuộc về notebook đang chạy, không phải thứ mà file config ghi.
          ...(running() === "notebook"
            ? [
                {
                  label: "Cho phép thẻ gợi ý",
                  hint: cardsSwitchOn(config() ?? {})
                    ? "bật · model đề xuất lưu, bạn xác nhận trong form · enter để tắt"
                    : "tắt · enter để bật",
                  mark: cardsSwitchOn(config() ?? {}) ? "●" : "○",
                  value: "cards" as const,
                },
                ...(cardsSwitchOn(config() ?? {})
                  ? [
                      {
                        label: "Tự lưu thẻ ràng buộc và cách trình bày",
                        hint: cardsAutoSave(config() ?? {})
                          ? "bật · thẻ có nội dung đúng nguyên văn lời bạn được lưu ngay, thẻ khác chờ xác nhận · enter để tắt"
                          : "tắt · mọi thẻ chờ bạn xác nhận · enter để bật",
                        mark: cardsAutoSave(config() ?? {}) ? "●" : "○",
                        value: "cardsAutoSave" as const,
                      },
                    ]
                  : []),
              ]
            : []),
        ]}
        onPick={(c) => track(props.runtime, pick(c))}
      />
    </DialogFrame>
  )
}
