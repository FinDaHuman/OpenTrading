import { expect, test } from "bun:test"
import { aliasMatched, canonicalCommandLine, closestCommand, commandFor, COMMANDS, withPlaybooks } from "../src/tui/commands"
import { PLAYBOOKS } from "../src/core/desk/playbooks"
import { NOTEBOOK_COMMANDS } from "../src/core/memory/notebook/commands"
import { fold, rank } from "../src/tui/ui/text"

function subsequenceOf(text: string, query: string) {
  let i = 0
  for (const ch of text) if (ch === query[i]) i++
  return i === query.length
}

const byName = (name: string) => COMMANDS.find((c) => c.name === name)!

test("an alias never shadows a command: unique, lowercase, no space, not any command's or playbook's name", () => {
  const all = withPlaybooks(COMMANDS, PLAYBOOKS.map((p) => ({ name: p.meta.name, description: "" })))
  const names = new Set([...all.map((c) => c.name), ...NOTEBOOK_COMMANDS])
  const aliases = COMMANDS.flatMap((c) => c.aliases ?? [])
  expect(new Set(aliases).size).toBe(aliases.length)
  for (const alias of aliases) {
    expect(names.has(alias)).toBe(false)
    expect(alias).toBe(alias.toLowerCase())
    expect(alias).not.toMatch(/\s/)
    // Gõ đủ thì một alias được chấm điểm ngay dưới tên trùng chính xác: một tên mà nó là phần đầu sẽ thua chính truy vấn của mình.
    for (const name of names) expect(name.startsWith(alias)).toBe(false)
  }
})

test("aliases never change what a query that already finds a command by name puts first (what Enter runs)", () => {
  const all = withPlaybooks(COMMANDS, PLAYBOOKS.map((p) => ({ name: p.meta.name, description: p.meta.description })))
  const queries = new Set<string>("abcdefghijklmnopqrstuvwxyz".split(""))
  for (const c of all) for (let n = 1; n <= 3; n++) queries.add(c.name.slice(0, n))
  for (const q of queries) {
    const plain = rank(all, q, (c) => c.name, (c) => c.description)
    const withAliases = rank(all, q, (c) => c.name, (c) => c.description, (c) => c.aliases ?? [])
    // Chỉ những truy vấn mà một tên nào đó chứa (các mục chỉ khớp theo mô tả có thể bị một alias vượt hạng, có chủ ý).
    const byName = plain.filter((c) => fold(c.name).includes(fold(q)) || subsequenceOf(fold(c.name), fold(q)))
    if (byName.length > 0) expect(`${q} → ${withAliases[0]?.name}`).toBe(`${q} → ${plain[0]?.name}`)
  }
  // Những trường hợp từng sai đầu tiên: /q thoát ứng dụng, /r xóa session.
  const top = (q: string) => rank(all, q, (c) => c.name, (c) => c.description, (c) => c.aliases ?? [])[0]?.name
  expect(top("q")).toBe("quyetdinh")
  expect(top("r")).not.toBe("new")
})

test("commandFor and canonicalCommandLine: an alias means its command, arguments kept; names and unknowns unchanged", () => {
  expect(commandFor("resume")?.name).toBe("sessions")
  expect(commandFor("RESUME")?.name).toBe("sessions")
  expect(commandFor("sessions")?.name).toBe("sessions")
  expect(commandFor("khongco")).toBeUndefined()
  expect(canonicalCommandLine("/resume")).toBe("/sessions")
  expect(canonicalCommandLine("/compress giữ số liệu FPT")).toBe("/compact giữ số liệu FPT")
  // Một lệnh notebook qua alias của nó: phần kiểm tra notebook đọc dòng đã được viết lại.
  expect(canonicalCommandLine("/remember luôn ghi nguồn")).toBe("/nho luôn ghi nguồn")
  expect(canonicalCommandLine("/quit")).toBe("/exit")
  expect(canonicalCommandLine("/model")).toBe("/model")
  expect(canonicalCommandLine("/khongco x")).toBe("/khongco x")
  expect(canonicalCommandLine("giá FPT /resume")).toBe("giá FPT /resume")
})

test("the / list: an alias ranks its command near the top, and says which alias found it", () => {
  const top = (q: string) => rank(COMMANDS, q, (c) => c.name, (c) => c.description, (c) => c.aliases ?? [])[0]?.name
  expect(top("resume")).toBe("sessions")
  expect(top("resu")).toBe("sessions")
  // "res" vừa là reset của /new vừa là resume của /sessions: cả hai đều được liệt kê, cái ngắn hơn trước.
  expect(rank(COMMANDS, "res", (c) => c.name, (c) => c.description, (c) => c.aliases ?? []).slice(0, 2).map((c) => c.name)).toEqual(["new", "sessions"])
  // /clear giờ là /new: một lệnh, gõ cách nào cũng được.
  expect(canonicalCommandLine("/clear")).toBe("/new")
  expect(COMMANDS.some((c) => c.name === "clear")).toBe(false)
  expect(top("settings")).toBe("config")
  expect(top("login")).toBe("connect")
  // Tên riêng vẫn thắng ở tiền tố của chính nó.
  expect(top("se")).toBe("sessions")
  expect(top("mo")).toBe("model")
  expect(aliasMatched(byName("sessions"), "resu")).toBe("resume")
  expect(aliasMatched(byName("sessions"), "sess")).toBeUndefined()
  expect(aliasMatched(byName("model"), "")).toBeUndefined()
})

test("closestCommand: a typo or an alias-like name suggests the nearest command; nothing for one letter or noise", () => {
  expect(closestCommand("sesion")?.name).toBe("sessions")
  expect(closestCommand("resum")?.name).toBe("sessions")
  expect(closestCommand("x")).toBeUndefined()
  expect(closestCommand("zzzzqq")).toBeUndefined()
})