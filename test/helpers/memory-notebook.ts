import { Database } from "bun:sqlite"
import { mkdtemp } from "node:fs/promises"
import { removeTempDir } from "./temp"
import { tmpdir } from "node:os"
import path from "node:path"
import { afterEach, beforeEach } from "bun:test"
import { openNotebook, type NotebookOptions } from "../../src/core/memory/notebook/lifecycle"
import type { NotebookMemory } from "../../src/core/memory/notebook/provider"
import { openMemoryStore, type MemoryStore, type MemoryStoreOptions } from "../../src/core/memory/store/open"
import { testClock } from "./memory-store"

/** 20/10/2026 ở Việt Nam: ngày các luận điểm (thesis) của ví dụ được lưu. */
export const SAVED_AT = new Date("2026-10-20T03:00:00.000Z")

/**
 * Một thư mục dữ liệu tạm cho mỗi test. Notebook provider và mọi kết nối khác (một "cửa sổ thứ hai"
 * sửa store) đều được đóng trong afterEach trước khi thư mục bị xóa: Windows khóa một file SQLite đang mở.
 */
export function useNotebookDir() {
  let dir = ""
  const closers: (() => void)[] = []
  beforeEach(async () => {
    dir = await mkdtemp(path.join(tmpdir(), "ot-notebook-"))
  })
  afterEach(async () => {
    for (const close of closers.splice(0).reverse()) close()
    await removeTempDir(dir)
  })
  const file = () => path.join(dir, "memory.db")
  return {
    dir: () => dir,
    file,
    /** Kết nối của một cửa sổ khác, để tạo dữ liệu mẫu và sửa sau lưng provider. */
    store(opts: MemoryStoreOptions = {}): MemoryStore {
      const store = openMemoryStore(file(), { now: testClock(SAVED_AT).now, ...opts })
      closers.push(() => store.close())
      return store
    },
    notebook(opts: NotebookOptions = {}): NotebookMemory {
      const notebook = openNotebook(file(), opts)
      closers.push(() => notebook.close())
      return notebook
    },
    raw(): Database {
      const db = new Database(file(), { strict: true })
      closers.push(() => db.close(true))
      return db
    },
    /** Thứ khác mà test đã mở và phải được đóng trước khi thư mục bị xóa. */
    track(close: () => void) {
      closers.push(close)
    },
  }
}

export const DECISION_MARKER = "MARKER-quyet-dinh-7f3a"

/**
 * Ví dụ dùng chung của spec (§2): constraint #1 (version 2) và #4, style #2; ngành Thép (thesis
 * version 2); HPG (alias HPG, Hòa Phát; ngành Thép; thesis version 3); HSG (bị bác bỏ); VCB (không có thesis);
 * lesson #3 và #7; quyết định D1 có lý do mang một dấu đánh dấu duy nhất.
 */
export function seedExample(store: MemoryStore) {
  const w = store.writer
  w.addConstraint({ kind: "constraint", text: "Không dùng margin" })
  w.reviseConstraint(1, 1, { text: "Không dùng margin, kể cả T+0" })
  w.addConstraint({ kind: "style", text: "Trả lời ngắn, có bảng" })
  w.addConstraint({ kind: "constraint", text: "Tạm" })
  w.deleteConstraint(3, 1)
  w.addConstraint({ kind: "constraint", text: "Tối đa 20% danh mục cho một mã" })

  const steel = w.createSubject({ kind: "sector", alias: "Thép" }).id
  w.saveThesis(steel, null, { text: "Chu kỳ thép hồi phục", conditions: [] })
  w.saveThesis(steel, 1, { text: "Chu kỳ thép hồi phục năm 2026", conditions: ["Sai nếu giá thép giảm 20%"] })
  // Tên hiển thị là alias được thêm sau cùng: "HPG", như trong ví dụ của spec.
  const hpg = w.createSubject({ kind: "ticker", alias: "Hòa Phát", sectorId: steel }).id
  w.addAlias(hpg, "HPG")
  w.saveThesis(hpg, null, { text: "Bản 1", conditions: [] })
  w.saveThesis(hpg, 1, { text: "Bản 2", conditions: [] })
  w.saveThesis(hpg, 2, HPG_V3)
  const hsg = w.createSubject({ kind: "ticker", alias: "HSG", sectorId: steel }).id
  w.saveThesis(hsg, null, { text: "Xuất khẩu tôn hồi phục", conditions: [] })
  w.setThesisState(hsg, 1, "refuted")
  const vcb = w.createSubject({ kind: "ticker", alias: "VCB" }).id
  const banks = w.createSubject({ kind: "sector", alias: "Ngân hàng" }).id

  for (let i = 1; i <= 7; i++) {
    if (i === 3) w.addLesson({ title: "Quản trị rủi ro khi giải ngân", summary: "Giải ngân từng phần, không dồn một lần" })
    else if (i === 7) w.addLesson(LESSON_7(banks))
    else w.addLesson({ title: `Bài tạm ${i}`, summary: "Tạm" })
  }
  for (const id of [1, 2, 4, 5, 6]) w.deleteLesson(id, 1)

  w.addDecision({ subjectId: hpg, thesisVersion: 3, action: "Mua HPG", reason: `Biên gộp hồi phục ${DECISION_MARKER}` })
  return { steel, hpg, hsg, vcb, banks }
}

/** Chủ thể #9 của Spec 003: một mã có code đổi từ ABC sang XYZ (ABC đã ngừng dùng, nên có thể dùng lại). Không có thesis. */
export function seedRenamed(store: MemoryStore) {
  const w = store.writer
  const id = w.createSubject({ kind: "ticker", alias: "ABC" }).id
  w.addAlias(id, "XYZ")
  w.retireAlias(id, "ABC")
  return id
}

export const HPG_V3 = {
  text: "Hưởng lợi từ đầu tư công",
  detail: "Đầu tư công giải ngân mạnh năm 2026",
  conditions: ["Sai nếu biên gộp dưới 10% hai quý liền", "Sai nếu tồn kho tăng quá 30%"],
  reviewBy: "2026-12-31",
}

export const LESSON_7 = (banks: number) => ({
  title: "Định giá ngân hàng",
  summary: "Dùng P/B và ROE, không dùng P/E",
  appliesTo: [banks],
  exceptions: "Ngân hàng đang tái cơ cấu",
  detail: "So P/B với trung bình ngành",
  tags: ["định giá"],
})

export const HPG_BLOCK_V3 = [
  "[Memory · luận điểm · HPG · bản 3 · ghi 20/10/2026 · người dùng tự ghi]",
  "Trạng thái: đang theo dõi",
  "Luận điểm: Hưởng lợi từ đầu tư công",
  "Sai nếu: (1) biên gộp dưới 10% hai quý liền; (2) tồn kho tăng quá 30%",
  "Hạn xem lại: 31/12/2026",
  "Liên quan: luận điểm ngành Thép (bản 2), đọc bằng memory_read",
].join("\n")
