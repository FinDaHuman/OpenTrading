#!/usr/bin/env node
// `opentrading` / `ot` của package npm: chạy binary từ package nền tảng của máy này
// (opentrading-<os>-<arch>[-baseline], một optionalDependency). Dùng launcher thay vì một
// bước postinstall: npm 12 chặn các install script trừ khi người dùng cho phép.
"use strict"
const { spawn, spawnSync } = require("node:child_process")
const fs = require("node:fs")
const path = require("node:path")

const osName = { win32: "windows", darwin: "darwin", linux: "linux" }[process.platform]
const arch = { x64: "x64", arm64: "arm64" }[process.arch]
const exe = process.platform === "win32" ? "opentrading.exe" : "opentrading"

function fail(message) {
  process.stderr.write(`opentrading: ${message}\n`)
  process.exit(1)
}

if (!osName || !arch) fail(`no build for ${process.platform}-${process.arch} (OpenTrading ships x64 and arm64 for Windows, macOS, Linux)`)

function hasAvx2() {
  if (process.platform === "linux") {
    try {
      return /\bavx2\b/i.test(fs.readFileSync("/proc/cpuinfo", "utf8"))
    } catch {
      return false
    }
  }
  if (process.platform === "darwin") return (spawnSync("sysctl", ["-n", "hw.optional.avx2_0"], { encoding: "utf8" }).stdout || "").trim() === "1"
  return true // Windows: thử bản build AVX2 trước; bản baseline là fallback bên dưới.
}

function find() {
  const base = `opentrading-${osName}-${arch}`
  const names = arch === "x64" ? (hasAvx2() ? [base, `${base}-baseline`] : [`${base}-baseline`, base]) : [base]
  for (const name of names) {
    try {
      const file = path.join(path.dirname(require.resolve(`${name}/package.json`)), "bin", exe)
      if (fs.existsSync(file)) return file
    } catch {
      // chưa được cài
    }
  }
  fail(`the binary package ${names.join(" / ")} is missing. Reinstall (npm i -g @findahuman/opentrading), or use the installer: https://github.com/FinDaHuman/OpenTrading#readme`)
}

const child = spawn(find(), process.argv.slice(2), { stdio: "inherit", windowsHide: false })
// TUI tự đọc ctrl+c (raw mode); launcher chỉ chuyển tiếp tín hiệu và chờ.
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) {
  process.on(signal, () => {
    try {
      child.kill(signal)
    } catch {
      // tiến trình đã kết thúc
    }
  })
}
child.on("error", (error) => fail(error.message))
child.on("exit", (code, signal) => {
  if (signal) process.kill(process.pid, signal)
  else process.exit(code ?? 0)
})
