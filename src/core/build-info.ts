/**
 * Phiên bản và nền tảng của binary được build bởi scripts/build.ts (gán ở đó bằng `define`).
 * Không có tác dụng phụ, khác với ./bundle: `--version` và trình cập nhật đọc nó mà không ghi gì.
 */

import pkg from "../../package.json"

declare const OPENTRADING_VERSION: string | undefined
declare const OPENTRADING_COMMIT: string | undefined
declare const OPENTRADING_TARGET: string | undefined

export const compiled = typeof OPENTRADING_VERSION !== "undefined"

declare const OPENTRADING_PREBUNDLED: boolean | undefined

/** Đang chạy từ bundle dựng sẵn của các shim (src/cli/dev-launch.ts): JSX đã được biến đổi sẵn. */
export const prebundled = typeof OPENTRADING_PREBUNDLED !== "undefined"

/** Thông tin build của binary đã biên dịch; undefined khi chạy từ mã nguồn. */
export const build = compiled ? { version: OPENTRADING_VERSION!, commit: OPENTRADING_COMMIT!, target: OPENTRADING_TARGET! } : undefined

/** Phiên bản mà bản này báo cho bên khác (MCP clientInfo, User-Agent): của bản build, nếu không thì của package.json. */
export const appVersion: string = build?.version ?? pkg.version
