/**
 * Những gì npm registry thực sự phục vụ cho người dùng, khác với những gì `npm publish` đã chấp nhận: một phiên bản có thể
 * mất vài phút mới xuất hiện sau khi publish thành công (0.5.0: 2 đến 6 phút, và hai package
 * nền tảng hiện ra sau package chính). Không có dependency: job release không chạy bước install.
 */

const REGISTRY = "https://registry.npmjs.org"
const escaped = (name: string) => name.replace("/", "%2f")

export type Fetch = (url: string, init?: RequestInit) => Promise<Response>

export interface WaitOptions {
  /** Yêu cầu thêm `dist-tags.latest` phải là phiên bản này (thứ mà `npm i <name>` cài đặt). */
  latest?: boolean
  timeoutMs?: number
  everyMs?: number
  fetch?: Fetch
  sleep?: (ms: number) => Promise<unknown>
  now?: () => number
  log?: (line: string) => void
}

/** Lý do `npm i <name>@<version>` lúc này sẽ không chạy được, hoặc undefined khi nó chạy được. */
export async function missingFromNpm(name: string, version: string, opts: Pick<WaitOptions, "latest" | "fetch"> = {}): Promise<string | undefined> {
  const fetchFn = opts.fetch ?? fetch
  try {
    // Tài liệu mà chính npm đọc để phân giải một phiên bản.
    const res = await fetchFn(`${REGISTRY}/${escaped(name)}`, {
      headers: { accept: "application/vnd.npm.install-v1+json" },
      signal: AbortSignal.timeout(20_000),
    })
    if (!res.ok) return `package HTTP ${res.status}`
    const doc = (await res.json()) as { "dist-tags"?: Record<string, string>; versions?: Record<string, { dist?: { tarball?: string } }> }
    const tarball = doc.versions?.[version]?.dist?.tarball
    if (!tarball) return "version not listed"
    if (opts.latest && doc["dist-tags"]?.latest !== version) return `latest is ${doc["dist-tags"]?.latest}`
    const file = await fetchFn(tarball, { method: "HEAD", signal: AbortSignal.timeout(20_000) })
    return file.ok ? undefined : `tarball HTTP ${file.status}`
  } catch (error) {
    // Không có mạng, bị timeout, body hỏng: chưa sẵn sàng, hỏi lại.
    return error instanceof Error ? error.message : String(error)
  }
}

/** Chờ đến khi npm phục vụ `version` của mọi package; sau timeout thì throw kèm những gì còn thiếu. */
export async function waitForNpm(names: string[], version: string, opts: WaitOptions = {}): Promise<void> {
  const { timeoutMs = 20 * 60_000, everyMs = 15_000 } = opts
  const sleep = opts.sleep ?? ((ms: number) => new Promise((done) => setTimeout(done, ms)))
  const now = opts.now ?? Date.now
  const log = opts.log ?? console.log
  const start = now()
  let waiting = names
  for (;;) {
    const checked = await Promise.all(waiting.map(async (name) => ({ name, missing: await missingFromNpm(name, version, opts) })))
    const still = checked.filter((c) => c.missing !== undefined)
    const seconds = Math.round((now() - start) / 1000)
    for (const { name } of checked.filter((c) => c.missing === undefined)) log(`  on npm after ${seconds}s: ${name}@${version}`)
    if (still.length === 0) return
    if (now() - start >= timeoutMs) {
      throw new Error(`npm does not serve ${version} after ${seconds}s: ${still.map((c) => `${c.name} (${c.missing})`).join(", ")}`)
    }
    waiting = still.map((c) => c.name)
    await sleep(everyMs)
  }
}

/** Một phiên bản đã publish có đến từ trusted publisher (OIDC) chứ không phải từ token hay không. */
export async function trustedPublisher(name: string, version: string, fetchFn: Fetch = fetch): Promise<boolean | undefined> {
  try {
    const res = await fetchFn(`${REGISTRY}/${escaped(name)}/${version}`, { signal: AbortSignal.timeout(20_000) })
    if (!res.ok) return undefined
    const doc = (await res.json()) as { _npmUser?: { trustedPublisher?: unknown } }
    return doc._npmUser?.trustedPublisher !== undefined
  } catch {
    return undefined
  }
}
