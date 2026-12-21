import { MIN_REQUEST_BUDGET } from "../core/request-budget"
import { statSync } from "node:fs"
import path from "node:path"
import { YOLO_FLAGS } from "../core/permission/mode"

/**
 * Dòng lệnh cấp cao nhất, được phân tích mà không đụng tới TUI để các nhánh help, version và lỗi
 * khởi động tức thì và chạy được ở mọi thư mục. `opentrading mcp …` có parser riêng của nó.
 */
export type Cli =
  | { kind: "help" }
  | { kind: "version" }
  /** Ẩn: smoke test cho một binary đã build (src/cli/self-check.ts). */
  | { kind: "self-check" }
  | { kind: "mcp"; args: string[] }
  | { kind: "update"; args: string[] }
  | { kind: "tui"; dir?: string; resume?: string; yolo?: boolean; sandbox?: boolean }
  /** `-p`: một lượt chạy không có TUI (src/cli/print.ts). Không có prompt = đọc stdin. */
  | { kind: "print"; prompt?: string; dir?: string; yolo?: boolean; sandbox?: boolean; model?: string; format: PrintFormat; profile?: "machine"; maxRequests?: number }
  | { kind: "error"; message: string }

export const HELP = `OpenTrading — harness AI phân tích chứng khoán Việt Nam

  opentrading [thư mục]            mở TUI; workspace = thư mục (mặc định: thư mục hiện tại)
  opentrading -c, --continue       mở lại phiên mới nhất
  opentrading -r, --resume [id]    mở lại phiên theo id (bỏ trống = mới nhất)
  opentrading --yolo               ▸▸▸ bỏ qua quyền: không hỏi trước khi ghi file/chạy lệnh
                                   (alias --dangerously-skip-permissions; hỏi xác nhận khi mở)
  opentrading --sandbox            chạy lệnh shell trong sandbox: không mạng, chỉ ghi trong workspace
                                   và thư mục tạm (Linux: bubblewrap, macOS: sandbox-exec; Windows:
                                   KHÔNG cách ly). Nên dùng kèm --yolo. Dùng được cả với -p.
  opentrading -p "câu hỏi"         chạy một lượt không giao diện, in câu trả lời rồi thoát
                                   (không có câu hỏi hay "-": đọc từ stdin)
      --model provider/model       model cho lượt này (mặc định: model trong config)
      --output-format text|json    json: câu trả lời, file phiên, số request, token
      --yolo                       ở -p: chạy luôn tool ghi; không có thì tool cần duyệt bị từ chối
      --profile machine            người gọi là chương trình tự đặt định dạng: bỏ hướng dẫn trình bày
                                   cho terminal; shell chỉ còn tính số (trừ khi có --yolo)
      --turn-requests N            trần request tới model của lượt (gồm thử lại, subagent); gần chạm
                                   trần thì model trả lời tổng kết, không bao giờ vượt
  opentrading mcp …                quản lý MCP server (opentrading mcp --help)
  opentrading update [--check]     cập nhật lên bản mới (opentrading update --help)
  opentrading -v, --version        phiên bản và nơi cài
  opentrading -h, --help           trợ giúp này

  Lệnh tắt: ot. Thư mục tên "mcp" hay "update" thì gõ ./mcp, ./update.
`

export type PrintFormat = "text" | "json"
const FORMATS: PrintFormat[] = ["text", "json"]

/** Giá trị của `-r` là một session id, không phải thư mục: id không bao giờ chứa dấu phân cách đường dẫn hay dấu chấm. */
const looksLikeId = (arg: string) => !arg.startsWith("-") && !/[\\/.:]/.test(arg)

export function parseCli(argv: string[]): Cli {
  if (argv[0] === "mcp") return { kind: "mcp", args: argv.slice(1) }
  if (argv[0] === "update" || argv[0] === "upgrade") return { kind: "update", args: argv.slice(1) }
  if (argv[0] === "--self-check") return { kind: "self-check" }
  let dir: string | undefined
  let resume: string | undefined
  let yolo = false
  let sandbox = false
  let print = false
  let prompt: string | undefined
  let model: string | undefined
  let format: PrintFormat | undefined
  let profile: "machine" | undefined
  let maxRequests: number | undefined
  /** Giá trị đứng sau một flag, hoặc lỗi cần trả về. */
  const value = (i: number, flag: string): string | Cli => {
    const next = argv[i + 1]
    return next === undefined || next.startsWith("-") ? { kind: "error", message: `${flag} cần một giá trị. Xem: opentrading --help` } : next
  }
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]!
    if (arg === "-h" || arg === "--help") return { kind: "help" }
    if (arg === "-v" || arg === "--version") return { kind: "version" }
    if (YOLO_FLAGS.includes(arg)) {
      yolo = true
      continue
    }
    if (arg === "--sandbox") {
      sandbox = true
      continue
    }
    if (arg === "-p" || arg === "--print") {
      print = true
      // Từ kế tiếp là câu hỏi, trừ khi nó là một flag khác; "-" (hoặc không có gì) thì đọc stdin.
      const next = argv[i + 1]
      if (next === "-") i++
      else if (next !== undefined && !next.startsWith("-")) {
        prompt = next
        i++
      }
      continue
    }
    if (arg === "--model" || arg === "--output-format") {
      const v = value(i, arg)
      if (typeof v !== "string") return v
      i++
      if (arg === "--model") {
        if (!/^[^/]+\/.+/.test(v)) return { kind: "error", message: `--model phải có dạng provider/model (nhận "${v}").` }
        model = v
      } else {
        if (!FORMATS.includes(v as PrintFormat)) return { kind: "error", message: `--output-format chỉ nhận text hoặc json (nhận "${v}").` }
        format = v as PrintFormat
      }
      continue
    }
    if (arg === "--profile") {
      const v = value(i, arg)
      if (typeof v !== "string") return v
      i++
      if (v === "terminal") continue
      if (v !== "machine") return { kind: "error", message: `--profile chỉ nhận machine hoặc terminal (nhận "${v}").` }
      profile = v
      continue
    }
    if (arg === "--turn-requests") {
      const v = value(i, arg)
      if (typeof v !== "string") return v
      i++
      const n = Number(v)
      if (!Number.isInteger(n) || n < MIN_REQUEST_BUDGET) return { kind: "error", message: `--turn-requests cần số nguyên từ ${MIN_REQUEST_BUDGET} trở lên (nhận "${v}").` }
      maxRequests = n
      continue
    }
    if (arg === "-c" || arg === "--continue") {
      resume ??= "latest"
      continue
    }
    if (arg === "-r" || arg === "--resume") {
      const next = argv[i + 1]
      if (next !== undefined && looksLikeId(next)) {
        resume = next
        i++
      } else resume ??= "latest"
      continue
    }
    if (arg.startsWith("--resume=")) {
      resume = arg.slice("--resume=".length) || "latest"
      continue
    }
    if (arg.startsWith("-")) return { kind: "error", message: `Không có tuỳ chọn "${arg}". Xem: opentrading --help` }
    if (dir !== undefined) return { kind: "error", message: `Chỉ mở được một thư mục (nhận "${dir}" và "${arg}").` }
    dir = arg
  }
  if (print) {
    if (resume !== undefined) return { kind: "error", message: "-p luôn mở phiên mới: không dùng cùng -c/-r." }
    return { kind: "print", format: format ?? "text", ...(prompt !== undefined ? { prompt } : {}), ...(dir !== undefined ? { dir } : {}), ...(yolo ? { yolo } : {}), ...(sandbox ? { sandbox } : {}), ...(model ? { model } : {}), ...(profile ? { profile } : {}), ...(maxRequests !== undefined ? { maxRequests } : {}) }
  }
  if (model || format || profile || maxRequests !== undefined) return { kind: "error", message: "--model, --output-format, --profile và --turn-requests chỉ dùng với -p." }
  return { kind: "tui", dir, resume, ...(yolo ? { yolo } : {}), ...(sandbox ? { sandbox } : {}) }
}

/** Thư mục cần mở, được phân giải theo `cwd` (PowerShell không đặt PWD, nên không bao giờ đọc nó). */
export function resolveDir(dir: string, cwd = process.cwd()): { path: string } | { error: string } {
  const target = path.resolve(cwd, dir)
  const stat = (() => {
    try {
      return statSync(target)
    } catch {
      return undefined
    }
  })()
  if (!stat) return { error: `Không có thư mục ${target}.` }
  if (!stat.isDirectory()) return { error: `${target} không phải thư mục.` }
  return { path: target }
}
