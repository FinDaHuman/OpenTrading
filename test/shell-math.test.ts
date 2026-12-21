import { afterAll, expect, test } from "bun:test"
import { mkdirSync, mkdtempSync, rmSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import { Workspace } from "../src/core/fs/workspace"
import { PermissionGate } from "../src/core/permission"
import { awkWithPrecision, mathHint, mathNearMiss, mathOnlyCommand, spacedOperators } from "../src/core/tools/shell/math"
import { shellArgs } from "../src/core/tools/shell/run"
import { shellTool } from "../src/core/tools/shell/shell"
import { RwLock, runTool } from "../src/core/tools/wrap"

const root = mkdtempSync(path.join(os.tmpdir(), "ot-shell-math-"))
const data = path.join(root, "home", ".opentrading")
const project = path.join(root, "project")
mkdirSync(data, { recursive: true })
mkdirSync(project, { recursive: true })
afterAll(() => rmSync(root, { recursive: true, force: true }))

const win = process.platform === "win32"
const ws = () => new Workspace(project, { home: path.join(root, "home"), data })
const PS = { kind: "powershell" as const }
const BASH = { kind: "bash" as const }
const ctx = () => ({ signal: new AbortController().signal, callId: "m" })
const text = (r: string | { output: string }) => (typeof r === "string" ? r : r.output)

// ── ngữ pháp ─────────────────────────────────────────────────────────────────

const PS_OK = [
  "3/2",
  "(128.4/112-1)*100",
  "[math]::Round(31250/4520, 2)",
  "[math]::Pow(1.08, 3); [math]::Sqrt(2)",
  "-5 + +3 * (2 - 1)",
  "1 - -2",
  "2.5e12/4e8; 1.5E-3*2;",
  "[Math]::ROUND([math]::Max(1, 2) / 3, 4)",
  "(1+2) % 2",
  ".5*2",
  // Các biến được gán trước đó trong lệnh, mỗi dòng một câu lệnh hoặc sau dấu ;
  "$x = 5; $x*2",
  "$k = 250/119\n$stb = [math]::Log(66.3/73.5)*$k\n[math]::Round($stb, 4)",
  "$Tong = 1+2; $tong += 3; $TONG / 2 # tên biến không phân biệt hoa thường",
  "# lợi suất\n$g = 128.4/112 - 1\n\n$g*100;;",
  "$g = 128.4/112 - 1 # ghi chú\r\n$g*100\r\n", // kết thúc dòng CRLF
]
const AWK_OK = [
  String.raw`awk 'BEGIN{printf "%.2f\n", (128.4/112-1)*100}'`,
  String.raw`awk 'BEGIN{printf "%.2f %.4f\n", 1.08^3, sqrt(2)}'`,
  String.raw`awk 'BEGIN { printf "pe=%.1f; cagr=%.2f\n", 31250/4520, (2.1/1.5)^(1/3)-1 }'`,
  String.raw`awk 'BEGIN{printf "%d\n", int(7/2)}'`,
  // Issue #268: các dạng model thật sự đã viết, trước đây đều bị gửi tới approval gate.
  String.raw`awk 'BEGIN{x=5; printf "%.2f\n", x*2}'`,
  String.raw`awk 'BEGIN { printf("%.2f\n", 1/3) }'`,
  String.raw`awk 'BEGIN{k=250/119; a=log(66.3/73.5)*k; printf "%.4f\n", a}'`,
  "awk 'BEGIN{\nk=250/119;\nstb=log(66.3/73.5)*k; mwg=log(74.0/81.33)*k;\nprintf \"%.4f %.4f\\n\", stb, mwg\n}'",
  String.raw`awk 'BEGIN{printf "%.0f\n%.0f\n%8.2f\t%-6.1e\n", 1e9/3, 2e9/3, 1.5, 2.5}'`,
  String.raw`awk 'BEGIN{print (128.4/112-1)*100}'`,
  String.raw`awk 'BEGIN{ a = 3; b = 4; print "max:", (a > b ? a : b), sqrt(a^2 + b^2); print(a, b) }'`,
  "awk 'BEGIN {\n  # trung bình 3 phiên\n  s = 25.1; s += 25.3; s += 25.0\n  ma = s/3\n  printf \"%.10g\\n\", ma\n}'",
  `awk 'BEGIN{printf "%.0f\\n", (${Array.from({ length: 300 }, (_, i) => 12_000_000 + i).join("+")})/300}'`,
]

test("PowerShell: bare arithmetic, ; or a line break between statements, [math]:: functions, variables assigned first", () => {
  for (const c of PS_OK) expect(mathOnlyCommand(c, PS), c).toBe(true)
})

test("PowerShell: arrays, ranges, variables, other types, invocation and chaining are not arithmetic", () => {
  for (const c of [
    "1,2*3", // một mảng được lặp lại
    "2*3,4*5",
    "(1,2)*1e9",
    "1..3",
    "1..999999999",
    "$x*2", // chưa bao giờ được gán: PowerShell sẽ tính với $null
    "$x = 5; $y*2",
    "$x += 1",
    "$x = $x + 1",
    // Một biến là `$name` và không gì hơn.
    "$x = 5; $x.GetType()",
    "$x = 5; $x[0]",
    "$x = 5; $x::MaxValue",
    "$x = 5; $x(1)",
    "$env:PATH",
    "$env:X = 1",
    "$global:x = 1",
    "${x} = 1",
    "$(1+1)",
    "$x = $(Get-Date)",
    "@(1,2)",
    "$x = 'a'",
    '$x = "1"',
    "$x = 1 | Out-File f",
    "$x = 1 > f",
    // Các biến riêng của PowerShell: đọc thì lộ state, ghi thì thay đổi session.
    "$ErrorActionPreference = 1",
    "$PSDefaultParameterValues = 1",
    // Các giới hạn session của Windows PowerShell 5.1 (review của #287): ghi vào một biến như vậy sẽ thay đổi session.
    "$MaximumVariableCount = 1",
    "$MaximumAliasCount = 1",
    "$MaximumDriveCount = 1",
    "$MaximumErrorCount = 1",
    "$MaximumFunctionCount = 1",
    "$maximumhistorycount = 1",
    "$_",
    "$pid",
    "$true + 1",
    "$null = 1",
    "$x = 1; if ($x) { 2 }",
    "$x = 1; while (1) { $x }",
    "$f = { 1 }",
    "1#Remove-Item x", // dính liền với một token, PowerShell đọc thành một từ và chạy nó như một lệnh
    // PowerShell kết thúc một câu lệnh và một comment tại một CR đứng riêng: không gì được phép ẩn sau nó.
    "1 # note\rRemove-Item x",
    "1\r% 1",
    "$x = 5\r$x*2",
    "1 # note\u2028Remove-Item x",
    "1 # note\u0085Remove-Item x",
    "1 # note\u000bRemove-Item x",
    "1 # \u001b[2J",
    // String.trim() bỏ các ký tự này, PowerShell thì không: `<BOM>3/2` là một từ, đường dẫn của một file mà nó sẽ chạy.
    "\ufeff3/2",
    " \ufeff3/2",
    "3/2\ufeff",
    "\u00a03/2",
    "3/2\u3000",
    "\r3/2",
    "3/2\r",
    "3/2\u2028",
    "\u000c3/2",
    "$x = 1 +\n2", // một dòng kết thúc bằng toán tử sẽ được nối tiếp trong PowerShell: không được parse theo cùng một cách
    ". (1)",
    "&(1)",
    "`1+1",
    "[IO.File]::ReadAllText('a')",
    "[System.Math]::Round(1)",
    "[math]::Round(1)|Out-File x",
    "1 > x",
    "iex '1+1'",
    "Invoke-Expression 1",
    "powershell -EncodedCommand AAA",
    "1kb*2",
    "0x10+1",
    "1d",
    "5 -band 3",
    "1+1\nRemove-Item x",
    "1 − 2", // dấu trừ U+2212
    "１+１", // chữ số toàn độ rộng (full-width)
    "1e999",
    "1--2", // phép giảm: lỗi parse trên một con số
    "1++2",
    "--1",
    "",
    ";",
    "()",
    "[math]::Round()",
    "[math]::Round 1",
    "[math]::Round (1)", // một lỗi parse, cũng như một literal vượt quá kiểu double
    "24000000e305",
    "Get-Date",
    "(1+2",
    `${"1+".repeat(4001)}1`, // vượt quá MATH_MAX_CHARS
    Array.from({ length: 61 }, () => "1").join(";"),
  ]) expect(mathOnlyCommand(c, PS), c).toBe(false)
  expect(mathOnlyCommand(`${"1+".repeat(300)}1`, PS)).toBe(true)
})

test("POSIX: awk BEGIN with assignments, print and printf; files, system, getline, loops, redirects and bare expressions are not", () => {
  for (const c of AWK_OK) expect(mathOnlyCommand(c, BASH), c).toBe(true)
  for (const c of [
    "1/2", // chạy một file dưới bash
    "(1+2)", // một subshell
    "echo $((1+2))",
    "echo 1+2 | bc",
    // Ghi file hoặc khởi chạy chương trình: `>` và `|` sau print là chuyển hướng trong awk.
    String.raw`awk 'BEGIN{print 1 > "/tmp/x"}'`,
    String.raw`awk 'BEGIN{print 1 >> "/tmp/x"}'`,
    String.raw`awk 'BEGIN{a = 1; b = 2; print a > b}'`,
    String.raw`awk 'BEGIN{print 1, 2 > 3}'`,
    String.raw`awk 'BEGIN{print(1, 2) > "f"}'`,
    String.raw`awk 'BEGIN{printf "%d\n", 1 > "f"}'`,
    String.raw`awk 'BEGIN{printf("%d\n", 1) > "f"}'`,
    String.raw`awk 'BEGIN{printf("%d\n", 1 > 2)}'`,
    String.raw`awk 'BEGIN{print 1 | "sh"}'`,
    String.raw`awk 'BEGIN{"id" | getline x; print x}'`,
    String.raw`awk 'BEGIN{x = system("id")}'`,
    String.raw`awk 'BEGIN{system("id")}'`,
    String.raw`awk 'BEGIN{getline; print 1}'`,
    String.raw`awk 'BEGIN{x = getline}'`,
    String.raw`awk 'BEGIN{close("f")}'`,
    // Không có gì có thể chạy mãi mãi hoặc định nghĩa code.
    String.raw`awk 'BEGIN{while (1) x = 1}'`,
    String.raw`awk 'BEGIN{for (;;) x = 1}'`,
    String.raw`awk 'BEGIN{for (i = 0; i < 3; i++) print i}'`,
    String.raw`awk 'BEGIN{ if (1) { print 1 } }'`,
    String.raw`awk 'function f(x) { return x } BEGIN{print f(1)}'`,
    String.raw`awk 'BEGIN{x = 1} END{print x}'`,
    // Các tên, field, mảng và chuỗi riêng của awk không phải là toán hạng.
    String.raw`awk 'BEGIN{print ENVIRON["HOME"]}'`,
    String.raw`awk 'BEGIN{print ENVIRON}'`,
    String.raw`awk 'BEGIN{RS = 1; print RS}'`,
    String.raw`awk 'BEGIN{print $0}'`,
    String.raw`awk 'BEGIN{a[1] = 2; print a[1]}'`,
    String.raw`awk 'BEGIN{x = "id"; print x}'`,
    String.raw`awk 'BEGIN{print "a" "b"}'`,
    String.raw`awk 'BEGIN{a = 1; b = 2; print a b}'`,
    String.raw`awk 'BEGIN{print length("abc")}'`,
    String.raw`awk 'BEGIN{print rand()}'`,
    String.raw`awk 'BEGIN{print abs(1)}'`,
    String.raw`awk 'BEGIN{print "\x41"}'`,
    String.raw`awk 'BEGIN{print "a\" ; system(\"id\") ; \""}'`, // một chuỗi đối với awk: dấu nháy được escape không được kết thúc nó theo cách hiểu của ta
    "awk 'BEGIN{print \"\u001b[2J\"}'", // một ký tự điều khiển sẽ đi tới terminal
    "awk 'BEGIN{printf \"\u001b]0;x\u0007%d\\n\", 1}'",
    // Một biến chỉ được đọc sau khi đã được gán (tên gõ sai sẽ là 0 trong awk).
    String.raw`awk 'BEGIN{gia = 5; printf "%.2f\n", gai*2}'`,
    String.raw`awk 'BEGIN{x += 1; print x}'`,
    String.raw`awk 'BEGIN{x = x + 1; print x}'`,
    String.raw`awk 'BEGIN{x = y = 1; print x}'`,
    // Phép so sánh và ?: chỉ được dùng trong ngoặc; một biểu thức đứng riêng không làm gì.
    String.raw`awk 'BEGIN{x = 1 ? 2 : 3; print x}'`,
    String.raw`awk 'BEGIN{1+1}'`,
    String.raw`awk 'BEGIN{print 2**3}'`,
    String.raw`awk 'BEGIN{x = 1; x++; print x}'`,
    String.raw`awk 'BEGIN{}'`,
    "awk 'BEGIN{print 1 # note\rprint 2}'", // một CR đứng riêng: bị từ chối ở cả hai dạng
    // Option, file, các chương trình khác.
    String.raw`awk -v x=1 'BEGIN{print x}'`,
    String.raw`awk -f calc.awk`,
    String.raw`awk 'BEGIN{print 1}' /etc/passwd`,
    String.raw`awk 'BEGIN{print 1}' 'BEGIN{print 2}'`,
    String.raw`awk 'BEGIN{print 1}';id`,
    "awk 'BEGIN{print 1}'\nid",
    String.raw`awk 'BEGIN{printf "%*d\n", 5, 1}'`,
    String.raw`awk 'BEGIN{printf "%c\n", 65}'`,
    String.raw`awk 'BEGIN{printf "%.2f\n"}'`,
    `awk 'BEGIN{${Array.from({ length: 61 }, (_, i) => `x${i} = 1`).join(";")}}'`,
    `awk 'BEGIN{print ${"1+".repeat(4001)}1}'`,
    String.raw`awk 'BEGIN{printf "%.2f\n", 1}' /etc/passwd`,
    String.raw`awk 'BEGIN{printf "%.2f\n", system("id")}'`,
    String.raw`awk 'BEGIN{printf "%.2f\n", x}'`,
    String.raw`awk 'BEGIN{getline l < "/etc/passwd"; printf "%s\n", l}'`,
    String.raw`awk 'BEGIN{printf "%.2f %.2f\n", 1}'`, // conversion ≠ đối số
    String.raw`awk 'BEGIN{printf "%s\n", 1}'`,
    String.raw`awk 'BEGIN{printf "%.2f\n", 1}'; rm x`,
    String.raw`awk "BEGIN{printf \"%.2f\n\", 1}"`,
    String.raw`gawk 'BEGIN{printf "%.2f\n", 1}'`,
    String.raw`awk '{printf "%.2f\n", $1}'`,
    String.raw`python -c "print(1+2)"`,
    String.raw`node -e "console.log(1+2)"`,
  ]) expect(mathOnlyCommand(c, BASH), c).toBe(false)
  // Mỗi dạng thuộc về shell của nó.
  expect(mathOnlyCommand("3/2", BASH)).toBe(false)
  expect(mathOnlyCommand(String.raw`awk 'BEGIN{printf "%.2f\n", 1}'`, PS)).toBe(false)
})

// ── quyền ────────────────────────────────────────────────────────────────────

test("arithmetic gets the math: scope (in the workspace only); anything else keeps its scope", () => {
  const ps = shellTool(ws(), { shell: { kind: "powershell", path: "powershell" } })
  expect(ps.askFor?.({ command: " (128.4/112-1)*100 " })).toBe("math:(128.4/112-1)*100")
  expect(ps.askFor?.({ command: "3/2", workdir: root })).toBe(`outside:${root}`)
  expect(ps.askFor?.({ command: "$x*2" })).toStartWith("cmd")
  expect(ps.description).toContain("[math]::Round")
  const sh = shellTool(ws(), { shell: { kind: "bash", path: "bash" } })
  expect(sh.askFor?.({ command: String.raw`awk 'BEGIN{printf "%.2f\n", 1/3}'` })).toStartWith("math:")
  expect(sh.description).toContain("awk 'BEGIN{ g = ")
  // Phần mô tả hiện dạng nhiều bước: model chép lại ví dụ được đưa cho nó.
  expect(ps.description).toContain("$g = 128.4/112 - 1")
  expect(ps.description + sh.description).not.toContain("không biến")
  // Định dạng của ví dụ giữ một số tiền tính bằng đồng không bị chuyển sang dạng mũ (%.10g in 2.5e12/3 thành 8.333333333e+11).
  expect(sh.description).toContain("%.15g")
  expect(sh.description).not.toContain("%.10g")
})

test("every example in the arithmetic hint is in the grammar, and the hint says one wrong statement stops the command", () => {
  // Model chép lại ví dụ được đưa cho nó (12/2026: 10 trên 37 lệnh shell đầu tiên bị từ chối).
  for (const kind of ["powershell", "pwsh", "bash"] as const) {
    const hint = mathHint({ kind })
    expect(hint).toContain("stops the whole command")
    expect(hint).toContain("a series written out")
    const examples = [...hint.matchAll(/`([^`]+)`/g)].map((m) => m[1]!)
    expect(examples.length).toBeGreaterThan(1)
    for (const example of examples) {
      const command = kind === "bash" ? (example.startsWith("awk") ? example : `awk 'BEGIN{ ${example}; print avg }'`) : `$g = 1.1; $pe = 8; $pb = 2; ${example}`
      expect([kind, example, mathOnlyCommand(command, { kind })]).toEqual([kind, example, true])
    }
  }
})

test("arithmetic runs in every mode without a prompt, also headless; deny and ask rules still apply", async () => {
  const tool = shellTool(ws(), { shell: { kind: "powershell", path: "powershell" } })
  const signal = new AbortController().signal
  let reviews = 0
  const gate = new PermissionGate({ load: async () => [], save: async () => {} })
  // Không tương tác: một lời gọi lẽ ra phải hỏi sẽ trả về "headless".
  for (const mode of ["read-only", "ask", "bypass"] as const) {
    gate.bypassAvailable = true
    gate.setMode(mode)
    expect(await gate.check(tool, { command: "[math]::Round(31250/4520, 2)" }, signal)).toEqual({ allow: true })
    expect((await gate.check(tool, { command: "$x*2" }, signal)).allow).toBe(mode === "bypass")
  }
  // ▸▸ auto: không có request classifier cho phép tính số học.
  ;(gate as unknown as { auto: unknown }).auto = {
    log: { action() {}, denied() {}, approved() {} },
    ranWithoutBlock() {},
    review: async () => {
      reviews++
      return { decision: "ask", why: "test" }
    },
  }
  gate.setMode("auto")
  expect(await gate.check(tool, { command: "3/2" }, signal)).toEqual({ allow: true })
  expect(reviews).toBe(0)

  const ruled = new PermissionGate({
    load: async () => [],
    save: async () => {},
    lists: async () => ({ deny: [{ tool: "shell", pattern: "*Pow*" }], ask: [{ tool: "shell", pattern: "*Sqrt*" }] }),
  })
  await ruled.refreshRules()
  ruled.setMode("ask")
  expect(await ruled.check(tool, { command: "[math]::Pow(2, 3)" }, signal)).toMatchObject({ allow: false, reason: "rule" })
  expect(await ruled.check(tool, { command: "[math]::Sqrt(2)" }, signal)).toMatchObject({ allow: false, reason: "headless" })
  expect(await ruled.check(tool, { command: "3/2" }, signal)).toEqual({ allow: true })
})

// ── chạy ─────────────────────────────────────────────────────────────────────

test("PowerShell arithmetic is printed in the invariant culture (vi-VN would print 1,5)", async () => {
  const script = (command: string) => {
    const args = shellArgs({ kind: "powershell", path: "powershell" }, command)
    return Buffer.from(args.at(-1)!, "base64").toString("utf16le")
  }
  expect(script("3/2")).toContain("InvariantCulture")
  expect(script("Get-Date")).not.toContain("InvariantCulture")
  // POSIX: locale C, để printf không bao giờ viết dấu phẩy thập phân.
  // … và `print` giữ nguyên các chữ số của giá trị (mặc định riêng của awk là sáu).
  expect(shellArgs({ kind: "bash", path: "bash" }, ` ${AWK_OK[0]} `).at(-1)).toBe(`LC_ALL=C awk -v OFMT=%.15g -v CONVFMT=%.15g ${spacedOperators(AWK_OK[0]!).slice(4)}`)
  expect(shellArgs({ kind: "bash", path: "bash" }, "ls").at(-1)).toBe("ls")
  if (!win) return
  const tool = shellTool(ws())
  const out = text(await tool.execute({ command: "3/2; [math]::Round(31250/4520, 2); (128.4/112-1)*100" }, ctx()))
  expect(out).toContain("exit code 0")
  expect(out).toContain("1.5")
  expect(out).toContain("6.91")
  expect(out).toContain("14.642857142857")
  // Cùng thiết lập đó vẫn giữ sau một culture vi-VN (culture của thread tồn tại trong suốt một script).
  const legacy = Bun.which("powershell")
  if (legacy) {
    const proc = Bun.spawn([legacy, "-NoProfile", "-NonInteractive", "-Command", "[System.Threading.Thread]::CurrentThread.CurrentCulture='vi-VN'; & { 3/2 } | Out-String -Stream; [System.Threading.Thread]::CurrentThread.CurrentCulture=[cultureinfo]::InvariantCulture; & { 3/2 } | Out-String -Stream"], { stdout: "pipe" })
    const lines = (await new Response(proc.stdout).text()).trim().split(/\r?\n/)
    expect(lines).toEqual(["1,5", "1.5"])
  }
}, 30_000)

test("awk arithmetic runs under a POSIX shell", async () => {
  if (win || !Bun.which("awk")) return
  const tool = shellTool(ws())
  const out = text(await tool.execute({ command: String.raw`awk 'BEGIN{printf "%.2f %.2f\n", 2.5e12/3, 1.08^3}'` }, ctx()))
  expect(out).toContain("833333333333.33 1.26")
  // `print` không còn cắt giá trị xuống sáu chữ số (8.33333e+11), và biến được giữ qua các dòng.
  const printed = text(await tool.execute({ command: "awk 'BEGIN{\n  x = 2.5e12/3\n  print x, 1/3\n}'" }, ctx()))
  expect(printed).toContain("833333333333.333 0.333333333333333")
}, 30_000)

test("the described form (%.15g) keeps full digits for đồng-sized values, without exponents", async () => {
  if (win || !Bun.which("awk")) return
  const tool = shellTool(ws())
  expect(tool.description).toContain("%.15g")
  const out = text(await tool.execute({ command: String.raw`awk 'BEGIN{printf "%.15g %.15g\n", 2.5e12/3, 31250/4520}'` }, ctx()))
  expect(out).toContain("833333333333.333 6.91371681415929")
  expect(out).not.toMatch(/e\+/)
}, 30_000)

test("every accepted form really runs in this machine's shell and prints only numbers", async () => {
  const tool = shellTool(ws())
  const cases = win ? PS_OK : Bun.which("awk") ? AWK_OK : []
  // Mỗi dạng trong shell riêng của nó, như tool chạy, bốn cái một lúc: chạy lần lượt mất 10.5 s
  // (khoảng 1 s mỗi lần khởi động PowerShell), là test chậm nhất của bộ test.
  const outs: string[] = []
  for (let i = 0; i < cases.length; i += 4) {
    outs.push(...(await Promise.all(cases.slice(i, i + 4).map(async (command) => text(await tool.execute({ command }, ctx()))))))
  }
  cases.forEach((command, i) => {
    expect(outs[i], command).toContain("exit code 0")
    expect(outs[i]!.split(/\r?\n/).slice(1).join(" ").trim(), command).toMatch(/^[\s\d.=;:a-z+-]+$/i)
  })
}, 60_000)

test("through runTool with a read-only, non-interactive gate: arithmetic runs, other commands are refused", async () => {
  const gate = new PermissionGate({ load: async () => [], save: async () => {} })
  gate.setMode("read-only")
  const tool = shellTool(ws())
  const command = win ? "[math]::Round(31250/4520, 2)" : String.raw`awk 'BEGIN{printf "%.2f\n", 31250/4520}'`
  expect(text(await runTool(tool, { command }, ctx(), new RwLock(), gate))).toContain("6.91")
  await expect(runTool(tool, { command: win ? "Get-Date" : "date" }, ctx(), new RwLock(), gate)).rejects.toThrow()
}, 30_000)

test("arithmetic in a form the grammar does not take is a near miss; programs and real commands are not", () => {
  for (const c of ['python -c "print(1.2*3)"', "python3 -c 'print(round(2.5e12/4e8, 2))'", 'node -e "console.log(2**10)"', "1,2*3", "2^3", "echo $((1+2))", "echo 1.5*3 | bc -l", "expr 3 + 4"])
    expect(mathNearMiss(c, PS), c).toBe(true)
  for (const c of ["3/2", "(1+2)*4"]) expect(mathNearMiss(c, BASH), c).toBe(true)
  for (const c of ["git status", "python phan_tich.py", 'python -c "import os; print(1)"', 'python -c "print(__import__(1))"', "ls -la", "Get-Date", "date +%s", "1", "3/2", "Get-ChildItem | Measure-Object"])
    expect(mathNearMiss(c, PS), c).toBe(false)
  expect(mathNearMiss("1/2", PS)).toBe(false) // được chấp nhận nguyên dạng trên PowerShell
})

test("a near miss is a tool error with the accepted form, before any approval: never a denial that says stop", async () => {
  const gate = new PermissionGate({ load: async () => [], save: async () => {} })
  gate.setMode("read-only")
  const tool = shellTool(ws())
  for (const command of ['python -c "print(1.2*3)"', win ? "1,2*3" : "echo $((1+2))"]) {
    const error = await runTool(tool, { command }, ctx(), new RwLock(), gate).then(
      () => "",
      (e: Error) => e.message,
    )
    expect(error, command).toContain("not in the arithmetic-only form")
    expect(error, command).toContain(win ? "[math]::Round" : "awk 'BEGIN{")
    expect(error, command).not.toContain("Không chạy.")
    expect(error, command).not.toContain("DỪNG")
  }
}, 30_000)

test("#372: binary + and - get spaces, so the awk of macOS reads a long sum; strings and exponents are left alone", () => {
  const sum = Array.from({ length: 300 }, (_, i) => 12_000_000 + i).join("+")
  const run = awkWithPrecision(`awk 'BEGIN{printf "%.0f", (${sum})/300}'`)
  // Không có chuỗi chữ số và dấu nào dài hơn một con số: original-awk thất bại khi quá ~108 ký tự.
  expect(run.match(/[0-9eE.+-]{20,}/)).toBeNull()
  expect(run).toContain("(12000000 + 12000001 + 12000002")
  expect(spacedOperators(`awk 'BEGIN{print 1e+5+2-3}'`)).toBe(`awk 'BEGIN{print 1e+5 + 2 - 3}'`)
  expect(spacedOperators(`awk 'BEGIN{x=(1.5e3+2)*2; printf "a+b-c=%.1f", x}'`)).toBe(`awk 'BEGIN{x=(1.5e3 + 2)*2; printf "a+b-c=%.1f", x}'`)
  expect(spacedOperators(`awk 'BEGIN{print 3--2, 2-1E-3}'`)).toBe(`awk 'BEGIN{print 3 - -2, 2 - 1E-3}'`)
})
