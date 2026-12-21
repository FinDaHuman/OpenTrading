import { readFile } from "node:fs/promises"
import path from "node:path"
import { z } from "zod"
import { withFileLock } from "../../file-lock"
import { writeJson } from "../../store"
import { LOCAL_SOURCE, type ToolDef } from "../types"

/**
 * Watchlist cá nhân trong `<home>/watchlists.json`: việc theo dõi riêng của người dùng này, dùng được
 * khi offline, khác với các tool `watchlist_*` dùng chung cho nhóm của MCP server. Panel `/watchlist`
 * dùng cùng các hàm này (các chỉnh sửa của chính người dùng ở đó không cần phê duyệt: chúng không bao giờ
 * đi qua model).
 */

export interface LocalWatchlist {
  name: string
  symbols: string[]
  updatedAt: string
}

export type WatchlistStore = Record<string, LocalWatchlist>

export const watchlistFile = (home: string) => path.join(home, "watchlists.json")

const normName = (s: string) => s.trim().toUpperCase()

/** Mã chứng khoán VN (FPT), chỉ số (VNINDEX), hợp đồng tương lai (VN30F1M), cặp crypto (BTCUSDT), mã Yahoo (GC=F, ^GSPC). */
const SYMBOL = /^[A-Z0-9^][A-Z0-9.=^-]{0,19}$/

/**
 * "VCB, hpg;FPT" → ["VCB", "HPG", "FPT"]. Model thường truyền một chuỗi phân tách bằng dấu phẩy;
 * nếu lưu nguyên như vậy thì nó trở thành một mã sai duy nhất.
 */
export function parseSymbols(items: string[]) {
  const symbols: string[] = []
  const invalid: string[] = []
  for (const item of items) {
    for (const raw of item.split(/[\s,;]+/)) {
      const s = raw.trim().toUpperCase()
      if (!s) continue
      if (SYMBOL.test(s)) symbols.push(s)
      else invalid.push(raw.trim())
    }
  }
  return { symbols: [...new Set(symbols)], invalid }
}

function isStore(value: unknown): value is WatchlistStore {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false
  return Object.values(value).every(
    (w) =>
      w &&
      typeof w === "object" &&
      typeof (w as LocalWatchlist).name === "string" &&
      Array.isArray((w as LocalWatchlist).symbols) &&
      (w as LocalWatchlist).symbols.every((s) => typeof s === "string"),
  )
}

/**
 * Đọc kho lưu trữ. File không tồn tại là kho rỗng; file không đọc được hoặc sai định dạng là
 * lỗi — không bao giờ coi là rỗng, nếu không lần lưu kế tiếp sẽ xóa sạch mọi danh sách (LESSONS: từ chối
 * file JSON hỏng thay vì ghi đè lên nó).
 */
export async function readWatchlists(home: string): Promise<WatchlistStore> {
  const file = watchlistFile(home)
  let text: string
  try {
    text = await readFile(file, "utf8")
  } catch (error) {
    if ((error as { code?: string }).code === "ENOENT") return {}
    throw new Error(`Could not read ${file}: ${(error as Error).message}`)
  }
  let parsed: unknown
  try {
    parsed = JSON.parse(text)
  } catch {
    throw new Error(`The watchlist file is damaged (invalid JSON): ${file}. Fix or rename it and try again; the old data has not been overwritten.`)
  }
  if (!isStore(parsed)) {
    throw new Error(`The watchlist file has the wrong structure: ${file}. Fix or rename it and try again; the old data has not been overwritten.`)
  }
  return parsed
}

// Các thao tác ghi được tuần tự hóa theo từng file: hai tool call trong một bước không được cùng đọc
// kho cũ rồi ghi đè thay đổi của nhau. Queue sắp thứ tự các lần ghi của tiến trình này; khóa file
// sắp thứ tự chúng so với các tiến trình khác (hai TUI, một lần chạy headless) trên cùng thư mục home.
const queues = new Map<string, Promise<unknown>>()

/** Đọc-sửa-ghi dưới queue và khóa theo từng file; `change` trả về thông điệp cho nơi gọi. */
export function updateWatchlists<T>(home: string, change: (store: WatchlistStore) => T): Promise<T> {
  const file = watchlistFile(home)
  const run = (queues.get(file) ?? Promise.resolve()).catch(() => {}).then(() =>
    withFileLock(file, async (lock) => {
      const store = await readWatchlists(home)
      const result = change(store)
      // Khóa bị chiếm trong lúc đó nghĩa là một tiến trình khác đã ghi: báo lỗi thay vì ghi đè lên nó.
      await writeJson(file, store, false, { beforeCommit: lock.assertHeld })
      return result
    }),
  )
  queues.set(file, run)
  return run
}

const stamp = () => new Date().toISOString()

function need(store: WatchlistStore, name: string) {
  const list = store[name]
  if (!list) {
    const names = Object.keys(store)
    throw new Error(`No watchlist "${name}".${names.length ? ` Existing: ${names.join(", ")}.` : ""}`)
  }
  return list
}

export const watchlistOps = {
  /** `items`: các mã cần có ngay từ đầu, trong cùng lần ghi (một lần tạo bỏ sót chúng sẽ để lại danh sách rỗng). */
  async create(home: string, rawName: string, items: string[] = []) {
    const name = normName(rawName)
    if (!name) throw new Error("A watchlist name is required.")
    const { symbols, invalid } = parseSymbols(items)
    return updateWatchlists(home, (store) => {
      if (store[name]) throw new Error(`Watchlist "${name}" already exists.`)
      store[name] = { name, symbols: [...symbols].sort(), updatedAt: stamp() }
      const held = symbols.length ? `: ${store[name]!.symbols.join(", ")}` : " (empty)"
      return `Created watchlist "${name}"${held}.${invalid.length ? ` Skipped invalid tickers: ${invalid.join(", ")}.` : ""}`
    })
  },
  async add(home: string, rawName: string, items: string[]) {
    const name = normName(rawName)
    const { symbols, invalid } = parseSymbols(items)
    if (symbols.length === 0) throw new Error(`No valid tickers${invalid.length ? ` (skipped: ${invalid.join(", ")})` : ""}.`)
    return updateWatchlists(home, (store) => {
      const list = need(store, name)
      list.symbols = [...new Set([...list.symbols, ...symbols])].sort()
      list.updatedAt = stamp()
      return `"${name}": ${list.symbols.join(", ")}${invalid.length ? ` (skipped invalid tickers: ${invalid.join(", ")})` : ""}`
    })
  },
  async remove(home: string, rawName: string, items: string[]) {
    const name = normName(rawName)
    const drop = new Set(parseSymbols(items).symbols)
    return updateWatchlists(home, (store) => {
      const list = need(store, name)
      const missing = [...drop].filter((s) => !list.symbols.includes(s))
      list.symbols = list.symbols.filter((s) => !drop.has(s))
      list.updatedAt = stamp()
      return `"${name}": ${list.symbols.join(", ") || "(empty)"}${missing.length ? ` (not in the list: ${missing.join(", ")})` : ""}`
    })
  },
  async rename(home: string, rawName: string, rawTo: string) {
    const name = normName(rawName)
    const to = normName(rawTo)
    if (!to) throw new Error("A new name is required.")
    return updateWatchlists(home, (store) => {
      const list = need(store, name)
      if (to !== name && store[to]) throw new Error(`Watchlist "${to}" already exists.`)
      delete store[name]
      store[to] = { ...list, name: to, updatedAt: stamp() }
      return `Renamed "${name}" to "${to}".`
    })
  },
  async delete(home: string, rawName: string) {
    const name = normName(rawName)
    return updateWatchlists(home, (store) => {
      need(store, name)
      delete store[name]
      return `Deleted watchlist "${name}".`
    })
  },
}

const ACTIONS = ["list", "get", "create", "add", "remove", "rename", "delete"] as const
type Action = (typeof ACTIONS)[number]
const READ_ACTIONS: readonly Action[] = ["list", "get"]

interface WatchlistInput {
  action: Action
  name?: string
  symbols?: string[]
  to?: string
}

function required<T>(value: T | undefined, action: Action, field: string): T {
  if (value === undefined || (typeof value === "string" && !value.trim()) || (Array.isArray(value) && value.length === 0)) {
    throw new Error(`action "${action}" needs the ${field} field.`)
  }
  return value
}

async function listAll(home: string) {
  const store = await readWatchlists(home)
  const names = Object.keys(store)
  if (names.length === 0) return "No personal watchlists yet."
  return names.map((n) => `- ${n}: ${store[n]!.symbols.join(", ") || "(empty)"}`).join("\n")
}

async function getOne(home: string, name: string) {
  const w = need(await readWatchlists(home), normName(name))
  return `"${w.name}" (${w.symbols.length} tickers, updated ${w.updatedAt}): ${w.symbols.join(", ") || "(empty)"}`
}

async function runAction(home: string, input: WatchlistInput): Promise<string> {
  const { action } = input
  const name = () => required(input.name, action, "name")
  const symbols = () => required(input.symbols, action, "symbols")
  switch (action) {
    case "list":
      return listAll(home)
    case "get":
      return getOne(home, name())
    case "create":
      return watchlistOps.create(home, name(), input.symbols)
    case "add":
      return watchlistOps.add(home, name(), symbols())
    case "remove":
      return watchlistOps.remove(home, name(), symbols())
    case "rename":
      return watchlistOps.rename(home, name(), required(input.to, action, "to"))
    case "delete":
      return watchlistOps.delete(home, name())
  }
}

function summarize(input: WatchlistInput) {
  const parts = [input.name, input.symbols?.join(","), input.to && `→ ${input.to}`].filter(Boolean)
  return `watchlist_local ${input.action}${parts.length ? ` ${parts.join(" ")}` : ""}`
}

/**
 * Một tool cho các watchlist cá nhân, thao tác nằm trong `action` (giống như chart_render nhận `kind`).
 * Bảy tool riêng sẽ tốn khoảng 3 KB schema mỗi request cho một tính năng mà phần lớn các lượt không bao giờ dùng.
 * list/get chạy không cần phê duyệt; các thao tác khác thì hỏi, `delete` có phạm vi riêng.
 */
export function localWatchlistTools(home: string): ToolDef[] {
  const fields = {
    name: z.string().min(1).optional().describe("Watchlist name (every action except list)"),
    symbols: z.array(z.string()).min(1).optional().describe('create/add/remove: tickers, e.g. ["VCB", "HPG"]'),
    to: z.string().min(1).optional().describe("rename: the new name"),
  }
  const base = {
    name: "watchlist_local",
    deferrable: true,
    source: LOCAL_SOURCE,
    summarize: (input: unknown) => summarize(input as WatchlistInput),
    execute: (input: WatchlistInput) => runAction(home, input),
  } as const
  const readOnlyVariant: ToolDef<WatchlistInput> = {
    ...base,
    description: "Views the PERSONAL watchlists on this machine: list (every list) or get (the tickers of one list).",
    input: z.object({ action: z.enum(["list", "get"]), name: fields.name }),
    readOnly: true,
  }
  const tool: ToolDef<WatchlistInput> = {
    ...base,
    description:
      "PERSONAL watchlists on this machine (not shared with a team; team lists use the MCP server's watchlist_* tools). " +
      "action: list, get, create, add, remove (tickers are upper-cased and de-duplicated), rename, delete.",
    input: z.object({ action: z.enum(ACTIONS), ...fields }),
    readOnly: false,
    readOnlyVariant,
    annotationsFor: (input) => (input?.action === "delete" ? { destructive: true } : undefined),
    askFor: (input) => {
      const action = (input as Partial<WatchlistInput> | undefined)?.action
      if (action && READ_ACTIONS.includes(action)) return undefined
      return action === "delete" ? "xoa" : "ghi"
    },
  }
  return [tool]
}
