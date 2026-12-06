import { expect, test } from "bun:test"
import { aliasMatched, canonicalCommandLine, closestCommand, commandFor, COMMANDS, withPlaybooks } from "../src/tui/commands"
import { PLAYBOOKS } from "../src/core/desk/playbooks"
import { NOTEBOOK_COMMANDS } from "../src/core/memory/notebook/commands"
import { rank } from "../src/tui/ui/text"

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
  }
})

test("commandFor and canonicalCommandLine: an alias means its command, arguments kept; names and unknowns unchanged", () => {
  expect(commandFor("resume")?.name).toBe("sessions")
  expect(commandFor("RESUME")?.name).toBe("sessions")
  expect(commandFor("sessions")?.name).toBe("sessions")
  expect(commandFor("khongco")).toBeUndefined()
  expect(canonicalCommandLine("/resume")).toBe("/sessions")
  expect(canonicalCommandLine("/compress giữ số liệu FPT")).toBe("/compact giữ số liệu FPT")
  // A notebook command through its alias: the notebook check reads the rewritten line.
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
  // "res" is both /clear's reset and /sessions's resume: both listed, the shorter first.
  expect(rank(COMMANDS, "res", (c) => c.name, (c) => c.description, (c) => c.aliases ?? []).slice(0, 2).map((c) => c.name)).toEqual(["clear", "sessions"])
  expect(top("settings")).toBe("config")
  expect(top("login")).toBe("connect")
  // Own names still win their own prefix.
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