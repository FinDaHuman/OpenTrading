import { useKeyboard, usePaste } from "@opentui/solid"
import { blocked } from "../state"

type KeyHandler = Parameters<typeof useKeyboard>[0]
type PasteHandler = Parameters<typeof usePaste>[0]

/**
 * useKeyboard cho các panel và dialog: bỏ qua phím khi có một yêu cầu phê duyệt hoặc một câu hỏi che
 * lên chúng, để chúng có thể vẫn được mount (giữ nguyên state) bên dưới prompt.
 */
export function useKeys(handler: KeyHandler, isBlocked: () => boolean = blocked) {
  useKeyboard((evt) => {
    if (isBlocked()) return
    handler(evt)
  })
}

export function usePasteWhenFree(handler: PasteHandler, isBlocked: () => boolean = blocked) {
  usePaste((evt) => {
    if (isBlocked()) return
    handler(evt)
  })
}
