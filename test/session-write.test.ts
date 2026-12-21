import { afterAll, afterEach, expect, spyOn, test } from "bun:test"
import { appendFile, mkdir, mkdtemp, readFile, rm, stat, truncate, writeFile } from "node:fs/promises"
import { existsSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import type { ModelMessage } from "ai"

// Thư mục state riêng biệt trước khi các module core đọc nó.
const home = await mkdtemp(path.join(os.tmpdir(), "ot-session-write-"))
const previous = process.env.OPENTRADING_HOME
process.env.OPENTRADING_HOME = home

// Import theo namespace: điểm nối (sessionFiles) được spy dưới dạng một thuộc tính của object module.
const store = await import("../src/core/session/store")
const { listSessions, loadSession, Session, sessionsDir } = store

afterAll(async () => {
  if (previous === undefined) delete process.env.OPENTRADING_HOME
  else process.env.OPENTRADING_HOME = previous
  await rm(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
})

const spies: { mockRestore(): void }[] = []
afterEach(() => {
  for (const spy of spies.splice(0)) spy.mockRestore()
})
function spy<K extends keyof typeof store.sessionFiles>(name: K) {
  const s = spyOn(store.sessionFiles, name)
  spies.push(s)
  return s
}

const info = { cwd: "/w", provider: "groq", model: "m1" }
const turn = (n: number): ModelMessage[] => [
  { role: "user", content: `câu ${n}` },
  { role: "assistant", content: `đáp ${n}` },
]
const fail = (message: string, code: string) => Object.assign(new Error(message), { code })
const fileOf = (s: import("../src/core/session/store").Session) => path.join(sessionsDir(), s.file!)
const lines = async (file: string) => (await readFile(file, "utf8")).split("\n").filter((l) => l.trim())
/**
 * Các dòng của báo cáo lúc thoát chỉ về những session này. settleForExit báo cáo mọi session mà tiến trình
 * này để lại, và các test chạy trước test này (theo thứ tự bất kỳ) cũng để lại session của chúng.
 */
const about = (report: string | undefined, ...sessions: import("../src/core/session/store").Session[]) =>
  report
    ?.split("\n")
    .filter((line) => sessions.some((s) => line.startsWith(`Phiên "${s.title || s.id}"`)))
    .join("\n") || undefined

/** Một session có sẵn `n` lượt trên đĩa. */
async function sessionWith(n: number) {
  const s = Session.create()
  for (let i = 1; i <= n; i++) expect((await s.appendTurn(turn(i), info)).saved).toEqual([i])
  return s
}

test("TC-001: a first turn that cannot be written is retried with the next one; the meta line comes first", async () => {
  // Một năm chưa có thư mục (các test khác ghi session mang ngày hiện tại), đã qua lâu nên session của nó không bao giờ
  // hiện là mới nhất trong danh sách của một test khác.
  let year0 = 2001
  while (existsSync(path.join(sessionsDir(), String(year0)))) year0++
  const s = Session.create(new Date(`${year0}-10-29T08:00:00Z`))
  // Thư mục năm mà session sẽ đi vào, theo chính ngày của session, bị một file chặn.
  const year = path.relative(sessionsDir(), s.dir).split(path.sep)[0]!
  const blocker = path.join(sessionsDir(), year)
  await mkdir(sessionsDir(), { recursive: true })
  await writeFile(blocker, "chặn")

  const r1 = await s.appendTurn(turn(1), info)
  expect(r1).toMatchObject({ saved: [], pending: [1], stopped: false })
  expect(r1.error).toBeInstanceOf(Error)
  expect(s.path).toBeUndefined()

  await rm(blocker)
  const r2 = await s.appendTurn(turn(2), info)
  expect(r2).toMatchObject({ saved: [1, 2], pending: [], indexPending: false })
  expect(r2.error).toBeUndefined()
  expect((await s.appendTurn(turn(3), info)).saved).toEqual([3])

  const entries = (await lines(s.path!)).map((l) => JSON.parse(l))
  expect(entries[0]).toMatchObject({ type: "meta", id: s.id })
  expect(entries.filter((e) => e.type === "meta")).toHaveLength(1)
  expect((await loadSession(s.id)).messages).toEqual([...turn(1), ...turn(2), ...turn(3)])
  expect((await listSessions()).find((x) => x.id === s.id)).toMatchObject({ turns: 3 })
})

test("a later failure carries the latest attempt's error, not the first one (scenario 3)", async () => {
  const s = await sessionWith(2)
  spy("append")
    .mockImplementationOnce(async () => {
      throw fail("lỗi thứ nhất", "EIO")
    })
    .mockImplementationOnce(async () => {
      throw fail("lỗi thứ hai", "EIO")
    })
  const r3 = await s.appendTurn(turn(3), info)
  expect(r3.pending).toEqual([3])
  expect(r3.error?.message).toBe("lỗi thứ nhất")
  const r4 = await s.appendTurn(turn(4), info)
  expect(r4.pending).toEqual([3, 4])
  expect(r4.error?.message).toBe("lỗi thứ hai")
  expect(await s.flush()).toMatchObject({ saved: [3, 4], pending: [] })
  expect((await loadSession(s.id)).messages).toEqual([1, 2, 3, 4].flatMap(turn))
})

test("a compaction that failed is written before the next turn; resume starts from it (scenario 4)", async () => {
  const s = await sessionWith(1)
  spy("append").mockImplementationOnce(async () => {
    throw fail("đĩa bận", "EBUSY")
  })
  const summary: ModelMessage[] = [{ role: "user", content: "TÓM TẮT" }]
  const rc = await s.appendCompact({ trigger: "manual", before: 2, after: 1, messages: summary })
  expect(rc.pendingCompactions).toBe(1)
  const r2 = await s.appendTurn(turn(2), info)
  expect(r2).toMatchObject({ saved: [2], pendingCompactions: 0, pending: [] })
  expect((await loadSession(s.id)).messages).toEqual([...summary, ...turn(2)])
})

/** Ghi thật hai dòng trọn vẹn và một nửa dòng thứ ba, rồi thất bại như khi đầy đĩa. */
const partialAppend = async (file: string, text: string) => {
  const parts = text.split("\n")
  await appendFile(file, `${parts[0]}\n${parts[1]}\n${parts[2]!.slice(0, 10)}`)
  throw fail("no space left on device", "ENOSPC")
}

test("TC-002: a write cut halfway is truncated back, then caught up once", async () => {
  const s = await sessionWith(1)
  const before = (await stat(fileOf(s))).size
  spy("append").mockImplementationOnce(partialAppend)
  const r2 = await s.appendTurn([...turn(2), { role: "assistant", content: "thêm" }], info)
  expect(r2).toMatchObject({ pending: [2], stopped: false })
  expect((await stat(fileOf(s))).size).toBe(before)
  expect((await s.appendTurn(turn(3), info)).saved).toEqual([2, 3])
  expect((await loadSession(s.id)).messages).toEqual([...turn(1), ...turn(2), { role: "assistant", content: "thêm" }, ...turn(3)])
})

test("YC-018: when truncating fails too, nothing more goes into that file", async () => {
  const s = await sessionWith(1)
  const append = spy("append").mockImplementationOnce(partialAppend)
  spy("truncate").mockImplementationOnce(async () => {
    throw fail("resource busy or locked", "EBUSY")
  })
  const r2 = await s.appendTurn([...turn(2), { role: "assistant", content: "thêm" }], info)
  expect(r2).toMatchObject({ stopped: true, pending: [2] })
  expect((r2.error as { code?: string }).code).toBe("EBUSY")
  const onDisk = await readFile(fileOf(s), "utf8")
  const calls = append.mock.calls.length
  const r3 = await s.appendTurn(turn(3), info)
  expect(r3).toMatchObject({ stopped: true, pending: [2, 3], saved: [] })
  expect(append.mock.calls.length).toBe(calls)
  expect(await readFile(fileOf(s), "utf8")).toBe(onDisk)
})

test("YC-005: an index line that failed is written with the next turn", async () => {
  const realAppend = store.sessionFiles.append
  let failIndex = true
  spy("append").mockImplementation(async (file: string, text: string) => {
    if (failIndex && file.endsWith("index.jsonl")) {
      failIndex = false
      throw fail("index bị khoá", "EBUSY")
    }
    return realAppend(file, text)
  })
  const s = Session.create()
  const r1 = await s.appendTurn(turn(1), info)
  expect(r1).toMatchObject({ saved: [1], indexPending: true })
  expect(r1.error?.message).toBe("index bị khoá")
  const r2 = await s.appendTurn(turn(2), info)
  expect(r2).toMatchObject({ saved: [2], indexPending: false })
  expect((await listSessions()).find((x) => x.id === s.id)).toMatchObject({ turns: 2 })
})

test("TC-003: a session file cut mid-line by a crash keeps the next turn whole", async () => {
  const s = await sessionWith(2)
  const file = fileOf(s)
  await truncate(file, (await stat(file)).size - 25)
  const resumed = Session.continue((await listSessions()).find((x) => x.id === s.id)!)
  expect((await resumed.appendTurn(turn(3), info)).saved).toEqual([3])
  const messages = (await loadSession(s.id)).messages
  expect(messages).toContainEqual({ role: "user", content: "câu 3" })
  expect(messages).toContainEqual({ role: "assistant", content: "đáp 3" })
})

test("a torn last index line does not swallow the next session's line", async () => {
  await mkdir(sessionsDir(), { recursive: true })
  await appendFile(path.join(sessionsDir(), "index.jsonl"), '{"id":"cut","file":"x')
  const s = await sessionWith(1)
  expect((await listSessions()).map((x) => x.id)).toContain(s.id)
})

test("TC-004 (core): flush resolves only once turns not awaited are on disk", async () => {
  const s = Session.create()
  void s.appendTurn(turn(1), info)
  void s.appendTurn(turn(2), info)
  const r = await s.flush()
  expect(r).toMatchObject({ pending: [], pendingCompactions: 0, indexPending: false, stopped: false })
  expect((await loadSession(s.id)).messages).toEqual([...turn(1), ...turn(2)])
})

test("TC-008: a session file in today's format reads back the same and takes new turns", async () => {
  const id = "20260915-090000-tc08"
  const rel = "2026/09/" + id + ".jsonl"
  const ts = "2026-09-15T09:00:00.000Z"
  const handwritten = [
    { type: "meta", format: 1, id, createdAt: ts, cwd: "/w" },
    { type: "message", ts, message: { role: "user", content: "Giá FPT?" } },
    { type: "message", ts, message: { role: "assistant", content: "Cần tra tool." } },
    { type: "turn_end", ts, provider: "groq", model: "m1", contextTokens: 120 },
  ]
  await mkdir(path.join(sessionsDir(), "2026", "09"), { recursive: true })
  await writeFile(path.join(sessionsDir(), rel), handwritten.map((e) => JSON.stringify(e)).join("\n") + "\n")
  const summary = { id, file: rel, title: "Giá FPT?", createdAt: ts, updatedAt: ts, turns: 1, cwd: "/w" }
  await appendFile(path.join(sessionsDir(), "index.jsonl"), "\n" + JSON.stringify(summary) + "\n")
  const loaded = await loadSession(id)
  expect(loaded.messages).toEqual([
    { role: "user", content: "Giá FPT?" },
    { role: "assistant", content: "Cần tra tool." },
  ])
  expect(loaded.contextTokens).toBe(120)
  const resumed = Session.continue(loaded.summary)
  expect((await resumed.appendTurn(turn(2), info)).saved).toEqual([2])
  expect((await loadSession(id)).messages).toHaveLength(4)
})

test("R18: two turns written by one drain are each the writer's own: nothing is reported as caught up", async () => {
  const s = await sessionWith(1)
  // Xếp hàng liền nhau: lần drain đầu tiên ghi cả hai.
  const [r2, r3] = await Promise.all([s.appendTurn(turn(2), info), s.appendTurn(turn(3), info)])
  expect(r2.saved).toEqual([2, 3])
  expect(tui.receiptLines(s, r2)).toEqual([])
  expect(tui.receiptLines(s, r3)).toEqual([])
})

test("R23: another writer's line that landed between our size check and our failed write is not cut", async () => {
  const s = await sessionWith(1)
  const file = fileOf(s)
  const theirs = JSON.stringify({ type: "message", ts: "x", message: { role: "user", content: "của B" } }) + "\n"
  spy("append").mockImplementationOnce(async (f: string, text: string) => {
    await appendFile(f, theirs) // một cửa sổ thứ hai trên cùng session
    await appendFile(f, text.slice(0, 20))
    throw fail("no space left on device", "ENOSPC")
  })
  const cut = spy("truncate")
  const r2 = await s.appendTurn(turn(2), info)
  expect(r2).toMatchObject({ stopped: true, pending: [2] })
  expect(cut).not.toHaveBeenCalled()
  expect(await readFile(file, "utf8")).toContain(theirs)
  expect((await loadSession(s.id)).messages).toContainEqual({ role: "user", content: "của B" })
})

// Phía TUI: những gì người dùng được báo từ một biên nhận, và các lần chờ có giới hạn khi chuyển và thoát.
const tui = await import("../src/tui/session")
const { ToolRegistry } = await import("../src/core/tools/registry")
type Receipt = import("../src/core/session/store").SaveReceipt
const receipt = (r: Partial<Receipt>): Receipt => ({ saved: [], pending: [], pendingCompactions: 0, pendingRedactions: 0, indexPending: false, stopped: false, ...r })
const texts = (lines: { text?: string }[]) => lines.map((l) => l.text)

test("the TUI words each receipt: pending, caught up (once), stopped (once), index; another session by name", () => {
  const disk = new Error("ổ đầy")
  // Session hiện tại không được nêu tên. Một biên nhận không để lại state nào: các file test khác dùng chung session này.
  const index = receipt({ saved: [2], indexPending: true, error: new Error("index bị khoá") })
  expect(texts(tui.receiptLines(tui.currentSession(), index))).toEqual([
    "Đã lưu lượt nhưng chưa cập nhật được danh sách phiên: index bị khoá. Sẽ thử lại.",
  ])
  const s = Session.create()
  s.title = "Định giá HPG"
  expect(texts(tui.receiptLines(s, receipt({ pending: [3, 4], error: disk })))).toEqual([
    'Phiên "Định giá HPG": chưa lưu được lượt 3–4: ổ đầy. Sẽ thử lại khi thoát hoặc khi mở lại phiên này.',
  ])
  // Đã bắt kịp: chỉ các lượt từng được báo là chưa lưu, và chỉ một lần.
  expect(texts(tui.receiptLines(s, receipt({ saved: [3, 4, 5] })))).toEqual(['Phiên "Định giá HPG": đã lưu bù lượt 3–4.'])
  expect(tui.receiptLines(s, receipt({ saved: [6] }))).toEqual([])
  // Session riêng của nó: "đã báo một lần" được ghi nhớ theo từng session.
  const t = Session.create()
  t.title = "Định giá HPG"
  const stopped = receipt({ pending: [5], stopped: true, error: new Error("resource busy or locked") })
  expect(texts(tui.receiptLines(t, stopped))).toEqual([
    'Ngừng lưu phiên "Định giá HPG" từ lượt 5: không khôi phục được file sau lần ghi lỗi (resource busy or locked). Các lượt sau của phiên này không được lưu.',
  ])
  expect(tui.receiptLines(t, receipt({ pending: [5, 6], stopped: true, error: new Error("x") }))).toEqual([])
  // R19: dừng ở một lần compaction, không có lượt nào đang chờ: không bịa ra số lượt nào.
  const u = Session.create()
  u.title = "Nén"
  expect(texts(tui.receiptLines(u, receipt({ pendingCompactions: 1, stopped: true, error: disk })))).toEqual([
    'Ngừng lưu phiên "Nén": không khôi phục được file sau lần ghi lỗi (ổ đầy). Các lượt sau của phiên này không được lưu.',
  ])
})

test("R19: leaving a session names everything still unsaved, never '0 lượt'", () => {
  const disk = new Error("ổ đầy")
  const other = Session.create()
  other.title = "Phiên cũ"
  expect(tui.leavingLine(other, receipt({ pending: [4, 5], error: disk }))?.text).toBe('Phiên "Phiên cũ" còn 2 lượt chưa lưu được: ổ đầy.')
  expect(tui.leavingLine(other, receipt({ indexPending: true, error: disk }))?.text).toBe(
    'Phiên "Phiên cũ" chưa vào được danh sách phiên (/sessions): ổ đầy.',
  )
  expect(tui.leavingLine(other, receipt({ pendingCompactions: 1, stopped: true, error: disk }))?.text).toBe(
    'Phiên "Phiên cũ" còn 1 bản nén hội thoại chưa lưu được: ổ đầy.',
  )
  expect(tui.leavingLine(other, receipt({ stopped: true, error: disk }))?.text).toBe('Phiên "Phiên cũ" đã ngừng lưu sau lần ghi lỗi: ổ đầy.')
  expect(tui.leavingLine(other, receipt({}))).toBeUndefined()
})

test("R18: a turn caught up by the title's write is reported there, once", async () => {
  const s = await sessionWith(1)
  spy("append").mockImplementationOnce(async () => {
    throw fail("ổ đầy", "ENOSPC")
  })
  expect(texts(tui.receiptLines(s, await s.appendTurn(turn(2), info)))).toEqual([
    'Phiên "câu 1": chưa lưu được lượt 2: ổ đầy. Sẽ thử lại khi thoát hoặc khi mở lại phiên này.',
  ])
  const titled = await s.setTitle("Định giá FPT")
  expect(titled.saved).toEqual([2])
  expect(texts(tui.receiptLines(s, titled))).toEqual(['Phiên "Định giá FPT": đã lưu bù lượt 2.'])
  expect(tui.receiptLines(s, await s.appendTurn(turn(3), info))).toEqual([])
})

test("R18: a catch-up whose receipt nobody reported is said at the next report", async () => {
  const s = await sessionWith(1)
  spy("append").mockImplementationOnce(async () => {
    throw fail("ổ đầy", "ENOSPC")
  })
  tui.receiptLines(s, await s.appendTurn(turn(2), info))
  await s.setTitle("Định giá FPT") // biên nhận bị bỏ
  expect(texts(tui.receiptLines(s, await s.appendTurn(turn(3), info)))).toEqual(['Phiên "Định giá FPT": đã lưu bù lượt 2.'])
})

test("R20: /save and /export say which turns the transcript lacks", async () => {
  const s = await sessionWith(1)
  spy("append").mockImplementation(async () => {
    throw fail("ổ đầy", "ENOSPC")
  })
  await s.appendTurn(turn(2), info)
  const transcript = await tui.transcriptOfCurrent({ registry: new ToolRegistry() } as never, s)
  expect(transcript?.turns).toBe(1)
  expect(transcript?.unsaved).toBe('Phiên "câu 1" còn 1 lượt chưa lưu được: ổ đầy.')
})

test("R22: resuming the session being written waits for its writes and keeps one writer", async () => {
  const s = await sessionWith(2)
  const { release, held } = holdNextAppend()
  void s.appendTurn(turn(3), info)
  await held
  setTimeout(release, 50)
  const same = await tui.openForResume(s, s.id)
  expect(same.session).toBe(s)
  expect(same.loaded.messages).toEqual([1, 2, 3].flatMap(turn))
  const other = await sessionWith(1)
  const elsewhere = await tui.openForResume(s, other.id)
  expect(elsewhere.session).not.toBe(s)
  expect(elsewhere.session.id).toBe(other.id)
})

test("R14: a hung write does not hold up switching; the old session finishes into its own file and says so by name", async () => {
  const old = await sessionWith(4)
  old.title = "Định giá HPG"
  const { release, held } = holdNextAppend()
  void old.appendTurn(turn(5), info)
  // Lần append bị giữ phải là của session cũ: nếu không có lần chờ này, trên một máy bận, session mới
  // bên dưới sẽ tới append trước, chiếm lấy phần giữ và chờ một lần giải phóng đến sau nó (20 s).
  await held
  let late!: (r: Receipt) => void
  const lateReceipt = new Promise<Receipt>((r) => (late = r))
  const started = Date.now()
  expect(await tui.settleSession(old, 100, late)).toBe("timeout")
  expect(Date.now() - started).toBeLessThan(1_000)

  const fresh = Session.create()
  expect((await fresh.appendTurn(turn(9), info)).saved).toEqual([1])
  expect(fresh.file).not.toBe(old.file)

  release()
  const r = await lateReceipt
  expect(texts(tui.receiptLines(old, r))).toEqual(['Phiên "Định giá HPG": đã lưu bù lượt 5.'])
  expect((await loadSession(old.id)).messages).toEqual([1, 2, 3, 4, 5].flatMap(turn))
  expect((await loadSession(fresh.id)).messages).toEqual(turn(9))
})

test("exit: the line printed when turns stay unsaved, or when writing did not finish in time", async () => {
  // Không phải session hiện tại của module TUI, thứ mà các file test khác dùng chung.
  const s = Session.create()
  s.title = "Thoát"
  // Thất bại ở mọi lần thử: settleForExit retry những gì đang chờ.
  const full = spy("append").mockImplementation(async () => {
    throw fail("ổ đầy", "ENOSPC")
  })
  await s.appendTurn(turn(1), info)
  expect(about(await tui.settleForExit(2000, s), s)).toBe('Phiên "Thoát" còn 1 lượt chưa lưu được: ổ đầy.')
  full.mockRestore()
  const { release, held } = holdNextAppend()
  void s.appendTurn(turn(2), info)
  await held
  // R21: số giây nguyên, cùng dòng mà app.tsx in ra khi hạn chót riêng của nó thắng.
  expect(about(await tui.settleForExit(100, s), s)).toBe(tui.exitTimeoutText(s))
  expect(tui.exitTimeoutText(s)).toBe('Phiên "Thoát": chưa ghi xong trong 2 giây khi thoát; lượt cuối có thể chưa được lưu.')
  release()
  expect(about(await tui.settleForExit(2000, s), s)).toBeUndefined()
})

// Review vòng 2.

/**
 * Giữ lần append tiếp theo cho tới `release()`; sau đó nó ghi thật. `held` resolve khi lần append đó
 * đã bắt đầu. Hãy chờ nó trước khi một session khác ghi: phần giữ thuộc về lần append nào tới
 * trước, và trên một máy bận đó có thể là của session kia (khi đó R14 đã treo 20 s).
 */
function holdNextAppend() {
  const realAppend = store.sessionFiles.append
  let release!: () => void
  const gate = new Promise<void>((r) => (release = r))
  let entered!: () => void
  const held = new Promise<void>((r) => (entered = r))
  spy("append").mockImplementationOnce(async (file: string, text: string) => {
    entered()
    await gate
    return realAppend(file, text)
  })
  return { release, held }
}

test("review 2 #1: resuming a session left with a write still running reuses its object, after the write lands", async () => {
  const s = await sessionWith(3)
  const other = await sessionWith(1)
  const { release, held } = holdNextAppend()
  void s.appendTurn(turn(4), info)
  await held
  // Bị bỏ lại bởi /new hoặc resume trong khi lượt 4 bị treo: nó tiếp tục ghi ở nền.
  await tui.openForResume(s, other.id, 50)
  setTimeout(release, 50)
  const back = await tui.openForResume(other, s.id)
  expect(back.session).toBe(s)
  expect(back.loaded.messages).toEqual([1, 2, 3, 4].flatMap(turn))
})

test("review 2 #4: exit also waits for, and reports, sessions left with writes still running", async () => {
  const s = await sessionWith(1)
  s.title = "Bỏ lại"
  const fresh = Session.create()
  const elsewhere = await sessionWith(1)
  const { release, held } = holdNextAppend()
  void s.appendTurn(turn(2), info)
  await held
  await tui.openForResume(s, elsewhere.id, 50)
  expect(about(await tui.settleForExit(100, fresh), s)).toBe(tui.exitTimeoutText(s))
  release()
  expect(about(await tui.settleForExit(2000, fresh), s)).toBeUndefined()
})

test("review 2 #2: a left session with turns it could not save is not reopened without them", async () => {
  const s = await sessionWith(2)
  s.title = "Còn lượt"
  const other = await sessionWith(1)
  const full = spy("append").mockImplementation(async () => {
    throw fail("ổ đầy", "ENOSPC")
  })
  await s.appendTurn(turn(3), info)
  // Hạn chót rộng rãi: mọi thao tác ghi ở đây đều kết thúc (thất bại hoặc ghi xong), và kết quả đang được test không phải là
  // timeout. 100 ms đã bị vượt chỉ bởi các lần retry trên một máy bận ("chưa ghi xong").
  await tui.openForResume(s, other.id, 5_000)
  await expect(tui.openForResume(other, s.id, 5_000)).rejects.toThrow('Phiên "Còn lượt" còn 1 lượt chưa lưu được')
  full.mockRestore()
  // Khi đã lưu, nó mở lại được.
  expect((await s.flush()).pending).toEqual([])
  expect((await tui.openForResume(other, s.id, 5_000)).session).toBe(s)
})

test("review 2 #3: a size check that fails for a moment after a failed write is retried, not taken as a stop", async () => {
  const s = await sessionWith(1)
  const before = (await stat(fileOf(s))).size
  const realSize = store.sessionFiles.size
  let calls = 0
  spy("size").mockImplementation(async (file: string) => {
    // Lần kiểm tra đầu tiên sau lần append thất bại: file bị giữ trong chốc lát.
    if (++calls === 2) throw fail("resource busy or locked", "EBUSY")
    return realSize(file)
  })
  spy("append").mockImplementationOnce(partialAppend)
  const r2 = await s.appendTurn([...turn(2), { role: "assistant", content: "thêm" }], info)
  expect(r2).toMatchObject({ stopped: false, pending: [2] })
  expect((await stat(fileOf(s))).size).toBe(before)
})

test("review 2 #5: a session that stops during the wait when leaving says it stopped", async () => {
  const s = await sessionWith(1)
  s.title = "Ngừng khi rời"
  const elsewhere = await sessionWith(1)
  spy("append")
    .mockImplementationOnce(async () => {
      throw fail("ổ đầy", "ENOSPC")
    })
    // Lần retry bên trong lần chờ: ghi được một nửa, và việc cắt bỏ thất bại.
    .mockImplementationOnce(partialAppend)
  spy("truncate").mockImplementationOnce(async () => {
    throw fail("resource busy or locked", "EBUSY")
  })
  await s.appendTurn(turn(2), info)
  const { left } = await tui.openForResume(s, elsewhere.id, 2000)
  expect(texts(left).join("\n")).toContain('Ngừng lưu phiên "Ngừng khi rời"')
})

// Review vòng 3.

/** Một session mà lượt 2 không thể cắt bỏ được sau một lần ghi dở: nó không lưu gì thêm nữa. */
async function stoppedSession(title: string) {
  const s = await sessionWith(1)
  s.title = title
  spy("append").mockImplementationOnce(partialAppend)
  spy("truncate").mockImplementationOnce(async () => {
    throw fail("resource busy or locked", "EBUSY")
  })
  expect((await s.appendTurn([...turn(2), { role: "assistant", content: "thêm" }], info)).stopped).toBe(true)
  return s
}

test("R41: a title that arrives while the first index line is being written still reaches the index", async () => {
  const realAppend = store.sessionFiles.append
  let release!: () => void
  const gate = new Promise<void>((r) => (release = r))
  let indexStarted!: () => void
  const started = new Promise<void>((r) => (indexStarted = r))
  let held = false
  spy("append").mockImplementation(async (file: string, text: string) => {
    if (!held && file.endsWith("index.jsonl")) {
      held = true
      indexStarted()
      await gate
    }
    return realAppend(file, text)
  })
  const s = Session.create()
  const first = s.appendTurn(turn(1), info)
  await started
  const titled = s.setTitle("Định giá FPT")
  release()
  await Promise.all([first, titled])
  expect((await listSessions()).find((x) => x.id === s.id)?.title).toBe("Định giá FPT")
})

test("#396: a title that arrives while the turn's index line is being written is written in that drain; the turn's receipt reports no index failure", async () => {
  const realAppend = store.sessionFiles.append
  let release!: () => void
  const gate = new Promise<void>((r) => (release = r))
  let indexStarted!: () => void
  const started = new Promise<void>((r) => (indexStarted = r))
  let held = false
  let indexWrites = 0
  spy("append").mockImplementation(async (file: string, text: string) => {
    if (file.endsWith("index.jsonl")) {
      indexWrites++
      if (!held) {
        held = true
        indexStarted()
        await gate
      }
    }
    return realAppend(file, text)
  })
  const s = Session.create()
  const first = s.appendTurn(turn(1), info)
  // Việc đổi tiêu đề diễn ra đúng lúc dòng index của lượt đang được append.
  await started
  const titled = s.setTitle("Định giá HPG")
  release()
  const receipt = await first
  expect(receipt.saved).toEqual([1])
  expect(receipt.indexPending).toBe(false)
  expect(receipt.error).toBeUndefined()
  // TUI không nói gì về index cho biên nhận này (không có câu "chưa cập nhật được danh sách phiên" sai).
  expect(tui.receiptLines(s, receipt)).toEqual([])
  // Đã có trên đĩa khi biên nhận của lượt tới, không chỉ sau lần drain riêng của tiêu đề.
  expect((await listSessions()).find((x) => x.id === s.id)?.title).toBe("Định giá HPG")
  expect(indexWrites).toBe(2)
  const second = await titled
  expect(second.indexPending).toBe(false)
  expect(second.error).toBeUndefined()
  // Lần drain của tiêu đề thấy không còn gì để ghi.
  expect(indexWrites).toBe(2)
})

/** Giữ lần append index tiếp theo cho tới khi được giải phóng; trong lúc đó có thể làm cho một lần append file session thất bại. */
function holdIndexWrite() {
  const realAppend = store.sessionFiles.append
  let release!: () => void
  const gate = new Promise<void>((r) => (release = r))
  let indexStarted!: () => void
  const started = new Promise<void>((r) => (indexStarted = r))
  let held = false
  const failure: { index?: Error; session?: Error } = {}
  spy("append").mockImplementation(async (file: string, text: string) => {
    const isIndex = file.endsWith("index.jsonl")
    if (isIndex && !held) {
      held = true
      indexStarted()
      await gate
    }
    const error = isIndex ? failure.index : failure.session
    if (error) {
      if (isIndex) failure.index = undefined
      throw error
    }
    return realAppend(file, text)
  })
  return { started, release, failure }
}

test("a turn queued while the previous turn's index line is being written is not reported as unsaved", async () => {
  const s = await sessionWith(5)
  const index = holdIndexWrite()
  const first = s.appendTurn(turn(6), info)
  await index.started
  const second = s.appendTurn(turn(7), info)
  index.release()
  const r6 = await first
  // Đọc trước khi biên nhận riêng của lượt 7 tới, như TUI làm.
  const said6 = tui.receiptLines(s, r6)
  const r7 = await second
  const said7 = tui.receiptLines(s, r7)
  // Không có câu "Chưa lưu được lượt 7: lỗi không rõ" sai, nên sau đó cũng không có "Đã lưu bù lượt 7".
  expect({ said6, said7 }).toEqual({ said6: [], said7: [] })
  expect(r6).toMatchObject({ pending: [], indexPending: false, error: undefined })
  expect(r7).toMatchObject({ pending: [], indexPending: false, error: undefined })
  expect([...r6.saved, ...r7.saved]).toEqual([6, 7])
  expect((await loadSession(s.id)).messages).toEqual([1, 2, 3, 4, 5, 6, 7].flatMap(turn))
  expect((await listSessions()).find((x) => x.id === s.id)?.turns).toBe(7)
})

test("a compaction, a redact line or a card state queued while the index line is being written is not reported as unsaved", async () => {
  const queue: [string, (s: import("../src/core/session/store").Session) => Promise<import("../src/core/session/store").SaveReceipt>][] = [
    ["compact", (s) => s.appendCompact({ trigger: "manual", before: 2, after: 1, messages: turn(9) })],
    ["redact", (s) => s.appendRedaction([{ kind: "lesson", id: 1, versions: [1] }])],
    ["card", (s) => s.appendCardState("c1", "dismissed")],
  ]
  for (const [kind, append] of queue) {
    const s = await sessionWith(1)
    // Một lỗi đã qua cũng không được quay lại làm lý do của biên nhận này.
    const failing = spyOn(store.sessionFiles, "append").mockImplementationOnce(async () => {
      throw fail("lỗi cũ", "EIO")
    })
    expect((await s.appendTurn(turn(2), info)).error?.message).toBe("lỗi cũ")
    // Được khôi phục trước: holdIndexWrite gọi hàm append thật.
    failing.mockRestore()
    const index = holdIndexWrite()
    const first = s.appendTurn(turn(3), info)
    await index.started
    const second = append(s)
    index.release()
    const receipt = await first
    expect({ kind, ...receipt }).toMatchObject({ kind, pending: [], pendingCompactions: 0, pendingRedactions: 0, error: undefined })
    expect((await second).error).toBeUndefined()
    expect((await lines(fileOf(s))).filter((l) => JSON.parse(l).type === kind)).toHaveLength(1)
    for (const held of spies.splice(0)) held.mockRestore()
  }
})

test("a turn queued while the index line is being written that then cannot be saved is reported with the real error", async () => {
  const s = await sessionWith(1)
  const index = holdIndexWrite()
  const first = s.appendTurn(turn(2), info)
  await index.started
  const second = s.appendTurn(turn(3), info)
  index.failure.session = fail("đĩa đầy", "ENOSPC")
  index.release()
  const r2 = await first
  const r3 = await second
  expect(r2.saved).toEqual([2])
  expect(r3).toMatchObject({ saved: [], pending: [3] })
  for (const receipt of [r2, r3]) if (receipt.pending.length > 0) expect(receipt.error?.message).toBe("đĩa đầy")
  expect(tui.receiptLines(s, r3).map((l) => l.text).join()).toContain("chưa lưu được lượt 3: đĩa đầy")
  index.failure.session = undefined
  expect(await s.flush()).toMatchObject({ saved: [3], pending: [], error: undefined })
})

test("an index line that could not be written is not the reason given for a turn queued meanwhile", async () => {
  const s = await sessionWith(1)
  const index = holdIndexWrite()
  index.failure.index = fail("index bận", "EBUSY")
  const first = s.appendTurn(turn(2), info)
  await index.started
  const second = s.appendTurn(turn(3), info)
  index.release()
  const r2 = await first
  expect(r2.pending).toEqual([])
  expect(tui.receiptLines(s, r2).map((l) => l.text).join()).not.toContain("lượt 3")
  expect(await second).toMatchObject({ pending: [], indexPending: false, error: undefined })
  expect((await listSessions()).find((x) => x.id === s.id)?.turns).toBe(3)
})

test("flush leaves nothing behind: a turn queued while it writes the index line is on disk when it resolves", async () => {
  const s = await sessionWith(1)
  const index = holdIndexWrite()
  // Dòng index của lượt 2 thất bại, nên lần flush chỉ có dòng đó để ghi.
  index.failure.index = fail("index bận", "EBUSY")
  const first = s.appendTurn(turn(2), info)
  await index.started
  index.release()
  expect((await first).indexPending).toBe(true)
  for (const held of spies.splice(0)) held.mockRestore()

  const retry = holdIndexWrite()
  const flushed = s.flush()
  await retry.started
  void s.appendTurn(turn(3), info)
  retry.release()
  // Việc chuyển, thoát và mở lại tin vào biên nhận này: file được đọc lại ngay sau nó.
  expect(await flushed).toMatchObject({ pending: [], indexPending: false, error: undefined })
  expect(s.hasPending).toBe(false)
  expect((await loadSession(s.id)).messages).toEqual([1, 2, 3].flatMap(turn))
})

test("R42: a session that stopped saving is not reopened, and the refusal says why trying again will not help", async () => {
  const s = await stoppedSession("Đã ngừng")
  const elsewhere = await sessionWith(1)
  await tui.openForResume(s, elsewhere.id, 100)
  await expect(tui.openForResume(elsewhere, s.id, 100)).rejects.toThrow(
    'Phiên "Đã ngừng" đã ngừng lưu trong lần chạy này nên không mở lại được; phần đã lưu sẽ mở lại được sau khi khởi động lại OpenTrading.',
  )
})

test("R44: a wrong id is refused before leaving the current session, so nothing it had to say is lost", async () => {
  const s = await sessionWith(1)
  spy("append").mockImplementationOnce(async () => {
    throw fail("ổ đầy", "ENOSPC")
  })
  tui.receiptLines(s, await s.appendTurn(turn(2), info))
  await expect(tui.openForResume(s, "khong-co-phien-nay", 100)).rejects.toThrow("Không tìm thấy phiên")
  expect(texts(tui.receiptLines(s, await s.flush()))).toEqual(['Phiên "câu 1": đã lưu bù lượt 2.'])
})

test("R45: one Session object per session id: reopening a session left earlier reuses it, written or not", async () => {
  const a = await sessionWith(1)
  const b = await sessionWith(1)
  await tui.openForResume(a, b.id, 100)
  const back = await tui.openForResume(b, a.id, 100)
  expect(back.session).toBe(a)
  // Và b, đến lượt mình bị bỏ lại, cũng quay lại là cùng object đó.
  expect((await tui.openForResume(a, b.id, 100)).session).toBe(b)
})

test("R46: a stopped session keeps no compaction content in memory", async () => {
  const s = await stoppedSession("Nén khi ngừng")
  const receipt = await s.appendCompact({ trigger: "manual", before: 2, after: 1, messages: [{ role: "user", content: "TÓM TẮT" }] })
  expect(receipt).toMatchObject({ stopped: true, pendingCompactions: 1 })
  const queue = (s as unknown as { queue: { kind: string; lines: unknown[] }[] }).queue
  expect(queue.filter((p) => p.kind === "compact").map((p) => p.lines)).toEqual([[]])
})

test("a /resume prefix that matches two sessions, one of them open: told to use a longer id, nothing switched or written", async () => {
  // Các id bắt đầu bằng giây tạo ra chúng. Một lần chạy test này trước lần này trong cùng tiến trình
  // (bun test --rerun-each) đã để lại hai session mở ở giây đó trong src/tui/session.ts, khiến
  // phần tiền tố khớp 4: mỗi lần chạy lấy giây kế tiếp.
  const runs = ((globalThis as { __resumePrefixRuns?: number }).__resumePrefixRuns ?? 0) + 1
  ;(globalThis as { __resumePrefixRuns?: number }).__resumePrefixRuns = runs
  const at = new Date(Date.parse("2026-09-20T03:04:05Z") + runs * 1000)
  const a = Session.create(at)
  const b = Session.create(at)
  expect(a.id.slice(0, 15)).toBe(b.id.slice(0, 15))
  await a.appendTurn(turn(1), info)
  await b.appendTurn(turn(1), info)
  // b là session đang được ghi (được mở trong lần chạy này), a chỉ có trong danh sách.
  const before = [await readFile(fileOf(a)), await readFile(fileOf(b))]
  const prefix = a.id.slice(0, 15)
  await expect(tui.openForResume(b, prefix, 50)).rejects.toThrow(`Tiền tố "${prefix}" khớp 2 phiên:`)
  await expect(tui.openForResume(b, prefix, 50)).rejects.toThrow("Dùng id dài hơn.")
  const after = [await readFile(fileOf(a)), await readFile(fileOf(b))]
  expect(after[0]!.equals(before[0]!)).toBe(true)
  expect(after[1]!.equals(before[1]!)).toBe(true)
  // id đầy đủ vẫn mở đúng session được yêu cầu, và writer riêng của nó.
  const opened = await tui.openForResume(b, a.id, 50)
  expect(opened.session.id).toBe(a.id)
})

test("/save and /export give the session's own turn count, not the index line's (one write behind)", async () => {
  const s = await sessionWith(1)
  const realAppend = store.sessionFiles.append
  // Lượt được ghi, dòng index của nó thì không.
  spy("append").mockImplementation(async (file: string, text: string) => {
    if (file.endsWith("index.jsonl")) throw fail("index bị khoá", "EBUSY")
    return realAppend(file, text)
  })
  expect((await s.appendTurn(turn(2), info)).indexPending).toBe(true)
  const transcript = await tui.transcriptOfCurrent({ registry: new ToolRegistry() } as never, s)
  expect(transcript?.turns).toBe(2)
})

test("on exit, 'not written within 2 seconds' only for a session that still has writes waiting", async () => {
  const s = await sessionWith(1)
  expect(tui.exitTimeoutLine(s)).toBeUndefined()
  spy("append").mockImplementation(async () => {
    throw fail("ổ đầy", "ENOSPC")
  })
  await s.appendTurn(turn(2), info)
  expect(tui.exitTimeoutLine(s)).toBe(tui.exitTimeoutText(s))
})
