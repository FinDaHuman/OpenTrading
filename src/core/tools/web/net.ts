import { lookup } from "node:dns/promises"
import { isIP } from "node:net"

/**
 * Quy tắc mạng cho web_fetch, theo WebFetch của Claude Code: http được nâng lên https, không có
 * thông tin đăng nhập trong URL, không có địa chỉ private (kiểm tra trên các IP đã phân giải, không chỉ trên
 * tên), theo các redirect cùng host, các redirect khác host được báo lại cho model.
 */

export const MAX_URL_LENGTH = 2000
export const MAX_BYTES = 10 * 1024 * 1024
const MAX_SAME_HOST_REDIRECTS = 10

const BROWSER_UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0 Safari/537.36"

/** Các dải loopback, private, link-local, CGNAT, multicast và dành riêng (v4 và v6). */
export function isPrivateAddress(address: string): boolean {
  const ip = address.toLowerCase().replace(/^\[|\]$/g, "")
  const mapped = ip.match(/^::ffff:(\d+\.\d+\.\d+\.\d+)$/)
  if (mapped) return isPrivateAddress(mapped[1]!)
  const v4 = ip.match(/^(\d+)\.(\d+)\.(\d+)\.(\d+)$/)
  if (v4) {
    const [a, b] = [Number(v4[1]), Number(v4[2])]
    return (
      a === 0 ||
      a === 10 ||
      a === 127 ||
      (a === 100 && b >= 64 && b <= 127) ||
      (a === 169 && b === 254) ||
      (a === 172 && b >= 16 && b <= 31) ||
      (a === 192 && b === 168) ||
      (a === 198 && (b === 18 || b === 19)) ||
      a >= 224
    )
  }
  if (!ip.includes(":")) return false
  return ip === "::1" || ip === "::" || /^(fc|fd|fe8|fe9|fea|feb|ff)/.test(ip)
}

/** Các tên theo định nghĩa là local, trước cả khi tra DNS. */
export function isPrivateHost(hostname: string): boolean {
  const host = hostname.toLowerCase().replace(/^\[|\]$/g, "")
  if (host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local") || host.endsWith(".internal")) return true
  return isIP(host) ? isPrivateAddress(host) : false
}

export type Resolver = (host: string) => Promise<string[]>
const systemResolver: Resolver = async (host) => (await lookup(host, { all: true, verbatim: true })).map((a) => a.address)

/**
 * Từ chối một host có tên hoặc bất kỳ địa chỉ phân giải nào là private. Đây là biện pháp giảm thiểu, không phải
 * cách khắc phục triệt để: HTTP client lại phân giải thêm lần nữa, nên một server DNS-rebinding vẫn có thể trả lời
 * khác đi ở khoảng giữa.
 */
export async function assertPublicHost(host: string, resolve: Resolver = systemResolver) {
  if (isPrivateHost(host)) throw new Error("Local addresses (localhost, LAN) are not fetched.")
  if (isIP(host.replace(/^\[|\]$/g, ""))) return
  let addresses: string[]
  try {
    addresses = await resolve(host)
  } catch {
    throw new Error(`Could not resolve the domain ${host}.`)
  }
  if (addresses.some(isPrivateAddress)) throw new Error(`The domain ${host} points to a local address; not fetched.`)
}

/** Kiểm tra và chuẩn hóa URL mà model đưa: https, không có thông tin đăng nhập, là một host thật. */
export function checkUrl(raw: string): URL {
  if (raw.length > MAX_URL_LENGTH) throw new Error(`The URL is longer than ${MAX_URL_LENGTH} characters.`)
  let url: URL
  try {
    url = new URL(raw)
  } catch {
    throw new Error(`Invalid URL: ${raw.slice(0, 200)}`)
  }
  if (url.protocol === "http:") url.protocol = "https:"
  if (url.protocol !== "https:") throw new Error("Only http(s) can be fetched.")
  if (url.username || url.password) throw new Error("The URL must not contain a username or password.")
  if (!url.hostname.includes(".") && !isIP(url.hostname)) throw new Error(`Invalid domain: ${url.hostname}`)
  return url
}

const bareHost = (h: string) => h.toLowerCase().replace(/^www\./, "")
/** Quy tắc của Claude Code: chỉ theo redirect trong cùng một site (bỏ qua www.). */
export const sameSite = (a: URL, b: URL) => bareHost(a.hostname) === bareHost(b.hostname) && a.protocol === b.protocol && a.port === b.port

export type Fetched =
  | { kind: "ok"; url: URL; status: number; statusText: string; contentType: string; bytes: Uint8Array }
  | { kind: "redirect"; from: URL; to: URL; status: number }

/** Đọc tối đa MAX_BYTES; body lớn hơn là lỗi chứ không bị cắt âm thầm. */
async function readCapped(res: Response): Promise<Uint8Array> {
  const declared = Number(res.headers.get("content-length") ?? 0)
  if (declared > MAX_BYTES) throw new Error(`The page is too large (${Math.round(declared / 1024 / 1024)}MB > ${MAX_BYTES / 1024 / 1024}MB).`)
  if (!res.body) return new Uint8Array()
  const reader = res.body.getReader()
  const chunks: Uint8Array[] = []
  let size = 0
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    size += value.byteLength
    if (size > MAX_BYTES) {
      await reader.cancel()
      throw new Error(`The page is too large (> ${MAX_BYTES / 1024 / 1024}MB).`)
    }
    chunks.push(value)
  }
  return new Uint8Array(Buffer.concat(chunks))
}

/**
 * GET một URL public. Các redirect cùng site được theo (mỗi bước nhảy được kiểm tra lại); redirect sang
 * host khác được trả về cho nơi gọi để model quyết định, như trong Claude Code.
 * Một thử thách Cloudflare với User-Agent trình duyệt được retry một lần với User-Agent đơn giản (giống opencode).
 */
export async function fetchPublic(start: URL, signal: AbortSignal, deps: { fetch?: typeof fetch; resolve?: Resolver } = {}): Promise<Fetched> {
  const doFetch = deps.fetch ?? fetch
  let url = start
  for (let hop = 0; ; hop++) {
    await assertPublicHost(url.hostname, deps.resolve)
    const get = (ua: string) =>
      doFetch(url, {
        signal,
        redirect: "manual",
        headers: {
          "User-Agent": ua,
          Accept: "text/markdown;q=1.0, text/html;q=0.9, application/pdf;q=0.8, text/plain;q=0.8, */*;q=0.1",
          "Accept-Language": "vi,en;q=0.8",
        },
      })
    let res = await get(BROWSER_UA)
    if (res.status === 403 && res.headers.get("cf-mitigated") === "challenge") {
      await res.body?.cancel()
      res = await get("OpenTrading/0.2 (+market-research)")
    }
    const location = res.status >= 300 && res.status < 400 ? res.headers.get("location") : null
    if (!location) {
      return { kind: "ok", url, status: res.status, statusText: res.statusText, contentType: res.headers.get("content-type") ?? "", bytes: await readCapped(res) }
    }
    await res.body?.cancel()
    const next = new URL(location, url)
    if (next.protocol === "http:" && sameSite(new URL(next.href.replace(/^http:/, "https:")), url)) next.protocol = "https:"
    if (!/^https?:$/.test(next.protocol)) throw new Error("The page redirects to a non-http(s) address.")
    if (!sameSite(next, url)) return { kind: "redirect", from: start, to: next, status: res.status }
    if (hop >= MAX_SAME_HOST_REDIRECTS) throw new Error(`Too many redirects (> ${MAX_SAME_HOST_REDIRECTS}).`)
    url = next
  }
}
