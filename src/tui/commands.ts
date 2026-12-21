import { fold, rank } from "./ui/text"

export interface CommandInfo {
  name: string
  args?: string
  /** Không thể chạy nếu thiếu đối số: Enter trên nó trong danh sách "/" sẽ điền "/name " và chờ. */
  argsRequired?: boolean
  description: string
  /**
    * Các tên khác mà nó đáp lại: tên mà một harness khác (Claude Code, Gemini CLI, Codex, opencode) gọi cùng
    * tính năng đó, để người dùng gõ tên đó vẫn tìm thấy lệnh này. Chỉ cho cùng một tính năng, không cho tính năng gần giống.
   */
  aliases?: string[]
}

export const COMMANDS: CommandInfo[] = [
  { name: "connect", aliases: ["login", "auth"], description: "Nhập API key (Groq, Gemini, NVIDIA và 200+ provider khác)" },
  { name: "model", aliases: ["models"], description: "Chọn model từ mọi provider đã kết nối" },
  { name: "effort", aliases: ["reasoning"], args: "[auto|off|low…max]", description: "Effort suy luận: phiên chính, subagent, ultradesk (ctrl+t đổi nhanh)" },
  { name: "skills", description: "Danh sách skill; bật / tắt skill cho cả phiên" },
  { name: "agents", description: "Các loại subagent (có sẵn, người dùng, dự án) và tool của từng loại" },
  { name: "tasks", description: "Subagent của phiên này: đang chạy, đã xong; xem kết quả, dừng" },
  { name: "desk", args: "[on|off|resume <run>]", description: "Ultradesk: xem các run nhiều agent; bật/tắt cho cả phiên; chạy tiếp run bị cắt" },
  { name: "skill", args: "<tên>", description: "Bật / tắt một skill cho cả phiên" },
  { name: "watchlist", args: "[tên]", description: "Watchlist cá nhân: xem giá; new|add|rm|rename|del để sửa" },
  { name: "profile", description: "Mở hồ sơ nhà đầu tư (INVESTOR.md)" },
  { name: "context", aliases: ["stats"], description: "Xem request tới theo thứ tự gửi: cửa sổ, cache, từng khối, lịch sử" },
  { name: "mcp", description: "Trạng thái MCP server, cho phép / kết nối lại" },
  { name: "tools", description: "Liệt kê mọi tool model đang gọi được" },
  { name: "sessions", aliases: ["resume"], description: "Mở lại một phiên trước" },
  { name: "new", aliases: ["clear", "reset"], description: "Phiên mới, xoá màn hình (phiên cũ vẫn lưu: /sessions mở lại)" },
  { name: "compact", aliases: ["compress", "summarize"], args: "[hướng dẫn]", description: "Nén hội thoại: dọn kết quả tool cũ và tóm tắt phần đầu" },
  { name: "save", description: "Copy toàn bộ hội thoại (Markdown) vào clipboard" },
  { name: "export", args: "[đường dẫn]", description: "Lưu hội thoại ra file .md (mặc định ~/.opentrading/exports)" },
  { name: "add-dir", args: "[thư mục] [--luu]", description: "Thêm thư mục vào workspace (nơi agent đọc/ghi file); không tham số: xem workspace" },
  { name: "scratch", args: "[clear [all]]", description: "Thư mục tạm của phiên: đường dẫn, dung lượng; clear xoá các phiên khác" },
  { name: "undo", aliases: ["restore"], args: "[số] [--force]", description: "Hoàn tác thay đổi file do agent ghi (write_file/edit_file); không tham số: xem danh sách" },
  { name: "permissions", aliases: ["approvals", "allowed-tools"], description: "Chế độ quyền, workspace và các quy tắc cho phép/chặn; xoá quy tắc" },
  { name: "memory", description: "Thẻ gợi ý đang chờ, sổ ghi nhớ (xem, sửa, xoá, xuất), bật/tắt memory" },
  { name: "nho", aliases: ["remember"], args: "[văn bản]", description: "Ghi nhớ một ràng buộc hoặc cách trình bày vào sổ ghi nhớ" },
  { name: "luandiem", args: "[mã]", description: "Viết hoặc sửa luận điểm của một mã, một ngành" },
  { name: "baihoc", description: "Ghi một bài học vào sổ ghi nhớ" },
  { name: "quyetdinh", args: "[mã]", description: "Ghi nhật ký quyết định (chỉ trên máy này, không phải lệnh giao dịch)" },
  { name: "config", aliases: ["settings"], description: "Cài đặt: bật / tắt memory…" },
  { name: "help", aliases: ["?"], description: "Xem lệnh và phím tắt" },
  { name: "exit", aliases: ["quit"], description: "Thoát OpenTrading" },
]

/** Các lệnh dựng sẵn với các lệnh playbook ngay sau /desk (để /exit vẫn ở cuối). */
export function withPlaybooks(commands: CommandInfo[], playbooks: CommandInfo[]): CommandInfo[] {
  const at = commands.findIndex((c) => c.name === "desk")
  return at < 0 ? [...commands, ...playbooks] : [...commands.slice(0, at + 1), ...playbooks, ...commands.slice(at + 1)]
}

/** Lệnh dựng sẵn mà một tên đã gõ muốn nói tới: chính nó, hoặc lệnh mà nó là tên khác của lệnh đó. */
export function commandFor(name: string, commands: readonly CommandInfo[] = COMMANDS): CommandInfo | undefined {
  const n = name.toLowerCase()
  return commands.find((c) => c.name.toLowerCase() === n) ?? commands.find((c) => c.aliases?.includes(n))
}

/**
  * Một dòng "/alias …" được viết lại thành lệnh của nó ("/resume" → "/sessions"), giữ nguyên đối số; mọi thứ khác giữ nguyên.
  * Được áp dụng trước khi bất cứ thứ gì đọc tên lệnh (kể cả các lệnh notebook), nên một alias chạy y hệt
  * như lệnh đó.
 */
export function canonicalCommandLine(text: string, commands: readonly CommandInfo[] = COMMANDS): string {
  const m = /^(\s*)\/(\S+)([\s\S]*)$/.exec(text)
  if (!m) return text
  const n = m[2]!.toLowerCase()
  if (commands.some((c) => c.name.toLowerCase() === n)) return text
  const target = commands.find((c) => c.aliases?.includes(n))
  return target ? `${m[1]}/${target.name}${m[3]}` : text
}

/** Alias mà một truy vấn "/" dùng để tìm ra lệnh này, khi tên riêng của lệnh không chứa truy vấn. */
export function aliasMatched(command: CommandInfo, query: string): string | undefined {
  const q = fold(query.trim())
  if (!q || !command.aliases || fold(command.name).includes(q)) return undefined
  return command.aliases.find((a) => fold(a).startsWith(q)) ?? command.aliases.find((a) => fold(a).includes(q))
}

/** Với một lệnh không biết: lệnh gần nhất theo tên hoặc alias, nếu có lệnh đủ gần để gợi ý. */
export function closestCommand(name: string, commands: readonly CommandInfo[] = COMMANDS): CommandInfo | undefined {
  const q = fold(name)
  if (q.length < 2) return undefined
  return rank([...commands], q, (c) => c.name, () => "", (c) => c.aliases ?? [])[0]
}

export function parseCommand(input: string): { name: string; args: string } | undefined {
  // Đối số có thể trải qua nhiều dòng (một báo cáo được dán cho /kiem-chung, một chỉ dẫn /compact dài).
  const match = input.trim().match(/^\/(\S+)\s*([\s\S]*)$/)
  if (!match) return undefined
  return { name: match[1]!.toLowerCase(), args: match[2]!.trim() }
}

export interface PromptArg {
  name: string
  description?: string
  required?: boolean
}

/** `<ticker> [focus]` cho danh sách gợi ý. */
export function promptUsage(args: PromptArg[]) {
  return args.map((a) => (a.required ? `<${a.name}>` : `[${a.name}]`)).join(" ")
}

/**
  * Đối số cho một MCP prompt được gõ sau lệnh slash của nó.
  * - `ticker=VCB focus="biên lãi"`: theo tên (dấu nháy là tuỳ chọn; một giá trị kéo dài đến `name=` kế tiếp).
  * - `VCB biên lãi gộp`: theo vị trí, theo thứ tự khai báo; đối số cuối cùng được điền sẽ nhận
  *   phần còn lại của dòng, nên text tự do có dấu cách vẫn chạy được.
 */
export function parsePromptArgs(args: PromptArg[], raw: string): { values: Record<string, string> } | { error: string } {
  const values: Record<string, string> = {}
  const text = raw.trim()
  const names = args.map((a) => a.name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
  const named = names.length > 0 && new RegExp(`(^|\\s)(${names.join("|")})=`).test(text)
  if (named) {
    const re = new RegExp(`(?:^|\\s)(${names.join("|")})=("([^"]*)"|.*?)(?=\\s+(?:${names.join("|")})=|$)`, "g")
    for (const m of text.matchAll(re)) values[m[1]!] = (m[3] ?? m[2]!).trim()
  } else if (text) {
    const words = text.split(/\s+/)
    args.forEach((arg, i) => {
      if (i >= words.length) return
      values[arg.name] = i === args.length - 1 || i === words.length - 1 ? words.slice(i).join(" ") : words[i]!
    })
  }
  const missing = args.filter((a) => a.required && !values[a.name])
  if (missing.length > 0) return { error: `Thiếu ${missing.map((a) => a.name).join(", ")}. Cách dùng: ${promptUsage(args)}` }
  return { values }
}
