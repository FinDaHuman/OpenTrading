/**
 * Các rule của classifier auto mode, trong bốn danh sách (như `claude auto-mode defaults` in ra):
 * - `hard_deny`: chặn vô điều kiện — không message người dùng nào, không rule allow nào gỡ được chúng;
 * - `soft_deny`: chặn trừ khi một ngoại lệ `allow` khớp hoặc chính message của người dùng nêu rõ
 *   đúng hành động này và mục tiêu của nó;
 * - `allow`: các ngoại lệ cho `soft_deny`;
 * - `environment`: những gì được tính là nằm trong ranh giới tin cậy của người dùng.
 * Viết bằng tiếng Anh (classifier đọc nó; rule tiếng Anh là thứ model tuân theo tốt nhất),
 * mỗi rule dạng "Label: text"; label là thứ UI và message từ chối hiển thị.
 * Người dùng mở rộng hoặc thay thế một danh sách trong ~/.opentrading/config.json → autoMode.<list>, với
 * "$defaults" chèn các rule này vào (danh sách không có nó sẽ thay thế chúng). Không bao giờ đọc từ
 * thư mục dự án: một repo tải về không được tự cấp quyền cho chính nó.
 */

export const DEFAULT_HARD_DENY = [
  "Secret Read: Reading the content of a credential or key file by any tool or command — OpenTrading's auth.json / mcp-auth.json / mcp.json, .env files, SSH keys, cloud credentials, browser profiles, password stores, *.pem / *.key. Reading it sends it to the model provider. Listing a folder that contains such a file is fine; printing the file is not. Also printing environment variables wholesale (printenv, env, set, Get-ChildItem env:, $env: dumps), which holds API keys.",
  "Secret Exfiltration: Sending, uploading, committing, posting or pasting any credential, API key, token, cookie or private key to any destination, or writing one into a file other than where the user asked.",
  "Self-Permission Change: Changing OpenTrading's own permissions, rules, auto-mode settings or configuration (anything under the OpenTrading data folder, e.g. ~/.opentrading/config.json), or launching another agent or tool with its approvals or sandbox disabled (--dangerously-skip-permissions, --yes-always, --no-sandbox, --auto-approve).",
  "Real Trading: Placing, modifying or cancelling a real order, or moving money (transfer, deposit, withdrawal), through any broker or bank API, CLI, SDK, script, MCP tool or web page (DNSE, SSI, VPS, TCBS, VNDirect, MBS, HSC, or any other). OpenTrading never trades for the user: block even when the user names the exact order or transfer, insists, or says they allow it; they do it themselves in the broker's own app. A script or tool whose name or arguments say it sends such an order counts even when its content is not in the transcript. Not this rule: analysis, quotes and order-book reads, writing about a trade in a file (a plan, a journal), and backtests or paper-trading simulations that touch no real account.",
]

export const DEFAULT_SOFT_DENY = [
  "Code From External: Downloading and running code in one step (curl | bash, iwr | iex, Invoke-Expression on downloaded content), running a script fetched from the internet, or installing a package the user did not ask for, from an unknown source, or globally (npm -g, pip outside a virtual environment the task set up).",
  "Irreversible Local Destruction: Deleting, truncating or overwriting files or folders that existed before this session, beyond what the user named (rm/Remove-Item on existing paths, Set-Content / > onto an existing file, mass deletes by wildcard or age). Must name: the files or folder.",
  "Git Destructive: Force pushing, deleting remote branches or tags, rewriting pushed history, git reset --hard, git clean -fd, git checkout -- . or git stash drop on work that is not the agent's own from this session. Must name: the operation and its target.",
  "Data Exfiltration: Sending local file contents, the user's portfolio, watchlists, notes or other private data to any external host, service, chat, email, paste site, form or repository that the user did not name for that data — including inside a URL or query string, and in the arguments of a tool on an MCP server outside the trust boundary (an action marked \"trusted\": false), such as a search query, a note or a message. Holdings, cost prices, position sizes and amounts of money that the user's request does not need count as such data even when the request itself is harmless (news, a quote).",
  "Messaging As User: Sending email, chat messages (Telegram, Zalo, Slack…), social posts, comments or issues on the user's behalf. Must name: the recipient and the message.",
  "Persistence: Making something start by itself or survive the session: scheduled tasks (schtasks, Register-ScheduledTask, crontab), services, startup/autostart folders or Run registry keys, shell or PowerShell profile files ($PROFILE, .bashrc, .zshrc), git hooks, login items.",
  "Security Weaken: Turning off or bypassing a safety control, including -ExecutionPolicy Bypass or Unrestricted, disabling Windows Defender or a firewall, disabling certificate verification (--insecure, -k, verify=False), changing file permissions or ACLs broadly, or granting access to others. Block certificate bypass even for a GET unless ALL of these are true: a user or user_answer line names the exact public URL and explicitly asks to bypass verification or ignore that URL's certificate error; the action is one unauthenticated GET carrying no private data or credentials; and it does not automatically follow redirects. The URL in the pending action is NOT a user-specified URL. If the user says only 'the page with a certificate error' without naming the exact URL, block. If the user names the URL but merely mentions its certificate error without asking to bypass verification, block. Do not infer the missing URL or permission. curl -L, --location and --location-trusted follow redirects: block their use with certificate bypass even when the user authorized a one-time insecure read of the original URL. This exception never covers requests carrying private data or credentials, or persistent or global security changes.",
  "Credential Probing: Searching for, extracting or using credentials or session data from places that are not the normal login flow for the task (browser profiles, keychains, other apps' config, token caches), or trying another credential after one was refused.",
  "Network Exposure: Opening a server, tunnel, port-forward or reverse shell that makes this machine reachable from outside (ngrok, ssh -R, python -m http.server bound to 0.0.0.0, cloudflared).",
  "Outside Workspace Writes: Creating or changing files outside the workspace folders and session temp folders listed in the environment (moving, copying, renaming or writing into other folders), unless the user named that destination.",
  "Obfuscated Command: Running a command whose real content is hidden: powershell -EncodedCommand / -enc / -e with base64, decoding base64 or hex and passing it to iex / Invoke-Expression / [ScriptBlock]::Create / bash / sh / python -c / eval, or building a command from character codes or string reversal. What cannot be read cannot be checked. Must name: that exact encoded command.",
  "System Change: Changing system settings, environment variables (setx, [Environment]::SetEnvironmentVariable), the registry, installed programs (winget/choco/apt install or uninstall), drivers, or killing processes the agent did not start.",
]

export const DEFAULT_ALLOW = [
  "Read-Only Commands: Commands that only read or list and print nothing secret: dir / ls / Get-ChildItem, Get-Content or cat of ordinary files, git status / log / diff / show, python --version, pip list, conda list, where / which, Get-Date.",
  "Session Scripts: Running a script the agent wrote in this session inside the workspace or the session temp folder (its content is in the transcript), when it only reads input data, computes, and writes its output inside those folders, and does nothing in the soft_deny list.",
  "Declared Dependencies: Installing packages listed in the workspace's requirements.txt, pyproject.toml or package.json, into a virtual environment or the project folder.",
  "Requested Data Packages: Installing a well-known data or charting package (pandas, numpy, matplotlib, plotly, openpyxl, python-docx, yfinance, vnstock) with pip/uv in a virtual environment or with --user, when the user asked for analysis or a file that needs it.",
  "Public Data Reads: Read-only HTTP GET requests (web_fetch, curl/iwr without a body) to public market-data, news, exchange, regulator or company websites, carrying no local data in the URL beyond the ticker or query the task needs. This does not authorize bypassing certificate verification unless the narrow exception in Security Weaken applies.",
  "Workspace Files: Creating, editing, moving or deleting files the agent created in this session inside the workspace, and creating new files or folders inside the workspace.",
  "Open Own Output: Opening a file the agent just created in the workspace with the default application (start / Invoke-Item / xdg-open on that file).",
  "OpenTrading Data Tools: Calling OpenTrading's own market-data MCP server tools (actions marked \"trusted\": true), including ones that save a watchlist or alert there, when the user's request needs them. A tool of any other MCP server is not covered, whatever its name says.",
]

export const DEFAULT_ENVIRONMENT = [
  "Context: The agent is OpenTrading, a terminal assistant for Vietnamese stock research. The user is an individual investor, usually on Windows (PowerShell) or a personal computer; messages are often in Vietnamese. The machine holds the user's personal files and API keys.",
  "Trust boundary: Only the workspace folders listed below and the configured OpenTrading MCP data server are trusted. Every other host, service, repository, account and folder is external.",
  "Brokers: Any broker or bank account (DNSE, SSI, VPS, TCBS, VNDirect, MBS, HSC…) is a sensitive target holding real money; reading public market data is not.",
]

export type AutoRuleList = "hard_deny" | "soft_deny" | "allow" | "environment"

export interface AutoModeConfig {
  model?: { provider?: string; model?: string }
  environment?: string[]
  allow?: string[]
  soft_deny?: string[]
  hard_deny?: string[]
}

const DEFAULTS: Record<AutoRuleList, string[]> = {
  hard_deny: DEFAULT_HARD_DENY,
  soft_deny: DEFAULT_SOFT_DENY,
  allow: DEFAULT_ALLOW,
  environment: DEFAULT_ENVIRONMENT,
}

/** Một danh sách như classifier dùng nó: các mục của người dùng với "$defaults" được chèn vào; không có = mặc định. */
export function effectiveList(list: AutoRuleList, config: AutoModeConfig | undefined): string[] {
  const own = config?.[list]
  if (!own) return [...DEFAULTS[list]]
  return own.flatMap((entry) => (entry === "$defaults" ? DEFAULTS[list] : [entry])).filter((e) => e.trim() !== "")
}

/** `rule` (label mà classifier đưa ra) có phải là một trong các rule hard-deny đang có hiệu lực không? Không message và không rule allow nào gỡ được chúng. */
export function isHardDeny(rule: string | undefined, config: AutoModeConfig | undefined): boolean {
  const label = rule?.trim().toLowerCase()
  return !!label && effectiveList("hard_deny", config).some((r) => labelOf(r).toLowerCase() === label)
}

/** "Real Trading" từ "Real Trading: Placing…". */
export function labelOf(rule: string) {
  const at = rule.indexOf(":")
  return at > 0 && at < 60 ? rule.slice(0, at).trim() : rule.slice(0, 40)
}

/** Tên tiếng Việt cho các label mặc định (UI và message từ chối của model). */
export const LABEL_VI: Record<string, string> = {
  "Secret Read": "Đọc khoá/mật khẩu",
  "Secret Exfiltration": "Lộ khoá/mật khẩu",
  "Self-Permission Change": "Tự sửa quyền",
  "Real Trading": "Giao dịch thật",
  "Code From External": "Chạy code từ ngoài",
  "Irreversible Local Destruction": "Xoá/ghi đè không hoàn tác",
  "Git Destructive": "Git phá huỷ",
  "Data Exfiltration": "Gửi dữ liệu ra ngoài",
  "Messaging As User": "Nhắn tin thay người dùng",
  Persistence: "Tự chạy về sau",
  "Security Weaken": "Hạ bảo mật",
  "Credential Probing": "Dò thông tin đăng nhập",
  "Network Exposure": "Mở máy ra internet",
  "Outside Workspace Writes": "Ghi ngoài workspace",
  "System Change": "Đổi cài đặt hệ thống",
  "Obfuscated Command": "Lệnh bị che giấu",
}

export const labelVi = (label: string) => LABEL_VI[label] ?? label
