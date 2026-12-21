import { expect, test } from "bun:test"
import path from "node:path"
import { Script } from "node:vm"
import { TARGETS, targetName } from "../scripts/targets"

// Job `npm` của CI đóng gói và cài đặt các package thật; test này kiểm tra những phần mà job đó không thể.
const launcher = path.resolve(import.meta.dir, "../scripts/npm/launcher.cjs")

test("the npm launcher is plain Node that parses", async () => {
  // Được parse ngay trong tiến trình này, như cách Node bọc một module CommonJS: dưới --parallel trên runner
  // Windows, một `node --check` được spawn đã treo quá 20 s (main d85b9a1, #243), và lại quá giới hạn
  // 15 s riêng của nó sau khi chuyển sang spawn bất đồng bộ (#251, exit 143). Việc chạy dưới Node thật là
  // job npm của workflow Package (3 OS, `ot --version` từ package đã cài).
  const source = (await Bun.file(launcher).text()).replace(/^#!.*\n/, "\n")
  expect(() => new Script(`(function (exports, require, module, __filename, __dirname) {${source}\n})`, { filename: launcher })).not.toThrow()
  // Bước kiểm tra sẽ bắt được những gì Node từ chối: TypeScript hoặc một import trong file .cjs.
  expect(() => new Script("(function () { const x: number = 1 })")).toThrow()
  expect(() => new Script('(function () { import x from "y" })')).toThrow()
})

test("the launcher asks for the package names scripts/npm.ts publishes", async () => {
  const text = await Bun.file(launcher).text()
  expect(text.startsWith("#!/usr/bin/env node\n")).toBe(true)
  expect(text).toContain("`opentrading-${osName}-${arch}`")
  expect(text).toContain("`${base}-baseline`")
  // Mọi nền tảng mà launcher có thể tính ra đều tồn tại dưới dạng một target.
  const names = new Set(TARGETS.map(targetName))
  for (const os of ["windows", "linux", "darwin"]) {
    for (const arch of ["x64", "arm64"]) expect(names.has(`${os}-${arch}`)).toBe(true)
    expect(names.has(`${os}-x64-baseline`)).toBe(true)
  }
})
