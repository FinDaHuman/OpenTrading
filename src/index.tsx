#!/usr/bin/env bun
import path from "node:path"
import { HELP, parseCli, resolveDir } from "./cli/args"

const cli = parseCli(process.argv.slice(2))

// `opentrading mcp …` là một CLI thuần: rẽ nhánh trước khi bất cứ thứ gì tải TUI hay runtime.
// File này không có JSX, nên CLI cũng chạy được mà không cần Solid transform.
if (cli.kind === "mcp") {
  const { runMcpCli } = await import("./cli/mcp")
  process.exit(await runMcpCli(cli.args))
}

if (cli.kind === "update") {
  const { runUpdateCli } = await import("./cli/update")
  process.exit(await runUpdateCli(cli.args))
}

if (cli.kind === "help") {
  process.stdout.write(HELP)
  process.exit(0)
}

if (cli.kind === "version") {
  const { build } = await import("./core/build-info")
  if (build) {
    process.stdout.write(`opentrading ${build.version} (${build.commit}, ${build.target})\ncài tại ${process.execPath}\n`)
    const { cachedLatest, compareVersions } = await import("./core/update")
    const latest = await cachedLatest()
    if (latest && compareVersions(latest, build.version) > 0) process.stdout.write(`có bản mới ${latest}: opentrading update\n`)
    process.exit(0)
  }
  const { prebundled } = await import("./core/build-info")
  // Bundle của các shim nằm trong node_modules/.opentrading-dev/<key>/ (src/cli/dev-launch.ts).
  const root = path.resolve(import.meta.dir, prebundled ? "../../.." : "..")
  const { version } = await import("../package.json")
  let commit = ""
  try {
    const git = Bun.spawnSync(["git", "rev-parse", "--short", "HEAD"], { cwd: root, stdout: "pipe", stderr: "ignore" })
    if (git.success) commit = ` (${git.stdout.toString().trim()})`
  } catch {
    // không có git trên PATH: chỉ dùng phiên bản
  }
  process.stdout.write(`opentrading ${version}${commit}\ncài tại ${root}\n`)
  process.exit(0)
}

if (cli.kind === "self-check") {
  const { selfCheck } = await import("./cli/self-check")
  process.exit(await selfCheck())
}

if (cli.kind === "error") {
  process.stderr.write(`${cli.message}\n`)
  process.exit(1)
}

if (cli.dir !== undefined) {
  const dir = resolveDir(cli.dir)
  if ("error" in dir) {
    process.stderr.write(`${dir.error}\n`)
    process.exit(1)
  }
  // Trước khi bất cứ thứ gì đọc process.cwd(): workspace, skill/agent của project, .mcp.json,
  // session và /export đều theo thư mục mà người dùng yêu cầu.
  process.chdir(dir.path)
}

// Một lượt không có TUI: không cần Solid transform (src/cli/print.ts không có JSX).
if (cli.kind === "print") {
  const { runPrint } = await import("./cli/print")
  process.exit(await runPrint(cli))
}

// Bun chỉ đọc bunfig.toml (và preload Solid của nó) từ thư mục hiện tại, nên nếu khởi động từ
// thư mục khác thì JSX sẽ không biên dịch được. Thay vào đó, đăng ký transform ở đây.
// Binary đã được biên dịch sẵn bởi scripts/build.ts, và bundle của các shim bởi src/cli/dev-launch.ts.
const { compiled, prebundled } = await import("./core/build-info")
if (!compiled && !prebundled) await import("@opentui/solid/preload")
const { startTui } = await import("./tui/main")
await startTui(cli.resume, { yolo: cli.yolo === true, sandbox: cli.sandbox === true })
