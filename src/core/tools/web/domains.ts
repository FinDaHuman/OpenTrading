/**
 * Các preset domain cho nghiên cứu thị trường Việt Nam, và các host mà web_fetch có thể đọc mà không cần
 * hỏi (Claude Code hỏi theo từng domain; người dùng đã chọn miễn hỏi cho các nguồn tài chính, tin tức
 * và chính phủ Việt Nam).
 */
export const PRESETS = {
  vn_finance: ["cafef.vn", "vietstock.vn", "ndh.vn", "ssi.com.vn", "hsx.vn", "hnx.vn", "vsd.vn", "fireant.vn", "tinnhanhchungkhoan.vn", "vneconomy.vn", "cafebiz.vn", "vnexpress.net"],
  vn_news: ["vnexpress.net", "tuoitre.vn", "thanhnien.vn", "vneconomy.vn", "vietnamnet.vn", "dantri.com.vn", "baodautu.vn", "nhandan.vn"],
  vn_official: ["sbv.gov.vn", "gso.gov.vn", "ssc.gov.vn", "mof.gov.vn", "hsx.vn", "hnx.vn", "vsd.vn", "chinhphu.vn"],
} as const

export type Preset = keyof typeof PRESETS

/** `cafef.vn` khớp với cafef.vn và s.cafef.vn, không bao giờ khớp notcafef.vn. */
export function hostMatches(host: string, domain: string) {
  const h = host.toLowerCase().replace(/\.$/, "")
  const d = domain.toLowerCase().replace(/^\*\./, "").replace(/^www\./, "")
  return h === d || h.endsWith(`.${d}`)
}

const EXEMPT = [...new Set(Object.values(PRESETS).flat())]

/** Đọc không cần prompt: các host trong preset và mọi trang *.gov.vn. */
export function isPreapproved(host: string) {
  const h = host.toLowerCase()
  return h === "gov.vn" || h.endsWith(".gov.vn") || EXEMPT.some((d) => hostMatches(h, d))
}

/** Chuẩn hóa danh sách domain từ model: chỉ host trần, không có scheme hay path. */
export function cleanDomains(list: string[] | undefined) {
  return (list ?? [])
    .map((d) => d.trim().toLowerCase().replace(/^https?:\/\//, "").replace(/\/.*$/, "").replace(/^www\./, ""))
    .filter((d) => /^[a-z0-9.-]+\.[a-z]{2,}$/.test(d))
}
