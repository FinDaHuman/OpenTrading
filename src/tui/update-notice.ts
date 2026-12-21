import { build as currentBuild } from "../core/build-info"
import type { Config } from "../core/config"
import { NPM_PACKAGE, checkForUpdate, detectInstall, removeOldBinaries, updateCheckEnabled, type Fetch, type Install } from "../core/update"
import { notify } from "./notify"

/**
 * Khi TUI khởi động (chỉ với bản cài dạng binary): dọn những gì một lần cập nhật trên Windows để lại, rồi tra
 * bản phát hành mới nhất tối đa một lần mỗi ngày và báo điều đó bằng một toast. Chạy ở nền; im lặng khi
 * có bất kỳ lỗi nào.
 */
export async function announceUpdate(config: Config, deps: { install?: Install; version?: string; fetch?: Fetch } = {}) {
  const install = deps.install ?? detectInstall()
  const version = deps.version ?? currentBuild?.version
  if (install.kind === "source" || !version) return
  if (install.kind === "binary") removeOldBinaries(install.dir)
  if (!updateCheckEnabled(config)) return
  const latest = await checkForUpdate(version, install, { fetch: deps.fetch })
  if (!latest) return
  notify({
    key: "update",
    toast: true,
    level: "info",
    title: `Có OpenTrading ${latest}`,
    text: `Đang dùng ${version}. Cập nhật: ${install.kind === "npm" ? `npm i -g ${NPM_PACKAGE}@latest` : "ot update"} (tắt thông báo trong /config)`,
    timeoutMs: 15_000,
  })
}
