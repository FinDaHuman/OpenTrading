# Trình cài đặt OpenTrading cho Windows (PowerShell 5.1+).
#
#   powershell -ExecutionPolicy ByPass -c "irm https://raw.githubusercontent.com/FinDaHuman/OpenTrading/main/install.ps1 | iex"
#
# Tùy chọn (chạy trực tiếp file, hoặc đặt biến môi trường tương ứng trước `irm | iex`):
#   -Version 0.2.0     cài release đó thay vì bản mới nhất          (OPENTRADING_VERSION)
#   -InstallDir <dir>  nơi đặt opentrading.exe và ot.exe              (OPENTRADING_INSTALL_DIR)
#                      mặc định: %USERPROFILE%\.opentrading\bin
#   -Binary <file>     cài một opentrading.exe cục bộ thay vì tải về
#   -NoModifyPath      không thêm thư mục vào PATH của người dùng
#   -Uninstall         gỡ opentrading.exe, ot.exe và mục PATH (giữ dữ liệu ~\.opentrading)

param(
  [string]$Version = $env:OPENTRADING_VERSION,
  [string]$InstallDir = $env:OPENTRADING_INSTALL_DIR,
  [string]$Binary = "",
  [switch]$NoModifyPath,
  [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
# Windows PowerShell 5.1 vẽ thanh tiến trình cho từng chunk, khiến việc tải 40 MB chậm như rùa bò.
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$Repo = "FinDaHuman/OpenTrading"
if (-not $InstallDir) { $InstallDir = Join-Path $HOME ".opentrading\bin" }
$InstallDir = [IO.Path]::GetFullPath($InstallDir)
$Exe = Join-Path $InstallDir "opentrading.exe"
$Alias = Join-Path $InstallDir "ot.exe"

function Write-Step([string]$Text) { Write-Host $Text -ForegroundColor DarkGray }
# throw, không bao giờ exit: khi chạy qua `irm | iex`, exit sẽ đóng cửa sổ PowerShell của người dùng.
function Fail([string]$Text) { throw "OpenTrading install: $Text" }

# PATH của người dùng đọc thẳng từ registry: không mở rộng biến (%USERPROFILE%\... giữ nguyên như đã viết) và
# ghi lại dưới dạng REG_EXPAND_SZ. [Environment]::SetEnvironmentVariable sẽ mở rộng mọi mục
# và lưu thành một chuỗi thường.
function Get-UserPath {
  $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment")
  try { [string]$key.GetValue("Path", "", "DoNotExpandEnvironmentNames") } finally { $key.Close() }
}

function Set-UserPath([string]$Value) {
  $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)
  try { $key.SetValue("Path", $Value, [Microsoft.Win32.RegistryValueKind]::ExpandString) } finally { $key.Close() }
  # Đặt bất kỳ biến người dùng nào cũng phát WM_SETTINGCHANGE, nên các terminal mới sẽ thấy PATH mới.
  [Environment]::SetEnvironmentVariable("OPENTRADING_INSTALL_REFRESH", "1", "User")
  [Environment]::SetEnvironmentVariable("OPENTRADING_INSTALL_REFRESH", $null, "User")
}

function Test-SameDir([string]$Entry, [string]$Dir) {
  $Entry -and ([Environment]::ExpandEnvironmentVariables($Entry).TrimEnd("\") -ieq $Dir.TrimEnd("\"))
}

function Test-OnPath([string]$Path, [string]$Dir) {
  @($Path -split ";" | Where-Object { Test-SameDir $_ $Dir }).Count -gt 0
}

function Get-Target {
  # Giá trị của chính máy: OSArchitecture báo X64 trên Windows on ARM khi PowerShell này chạy
  # giả lập (được khởi động từ một chương trình x64 như Git Bash).
  $arch = ""
  try {
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey("SYSTEM\CurrentControlSet\Control\Session Manager\Environment")
    try { $arch = [string]$key.GetValue("PROCESSOR_ARCHITECTURE") } finally { $key.Close() }
  } catch {}
  if ($arch -eq "AMD64") { $arch = "X64" }
  if ($arch -ne "Arm64" -and $arch -ne "X64") { $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() }
  if ($arch -eq "Arm64") { return "windows-arm64" }
  if ($arch -ne "X64") { Fail "unsupported CPU architecture: $arch (OpenTrading ships x64 and arm64)" }
  # PF_AVX2_INSTRUCTIONS_AVAILABLE = 40. Khi chính phép kiểm tra thất bại, bản build baseline là lựa chọn an toàn.
  $avx2 = $false
  try {
    $kernel = Add-Type -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool IsProcessorFeaturePresent(int f);' -Name OtKernel32 -Namespace OtInstall -PassThru
    $avx2 = $kernel::IsProcessorFeaturePresent(40)
  } catch {}
  if ($avx2) { "windows-x64" } else { "windows-x64-baseline" }
}

# Một opentrading.exe đang chạy (hoặc liên kết ot.exe của nó) có thể đổi tên nhưng không ghi đè được.
function Move-Aside([string]$File) {
  if (-not (Test-Path -LiteralPath $File)) { return }
  $old = "$File.old"
  Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath $old) { $old = "$File.$([DateTime]::Now.Ticks).old" }
  Move-Item -LiteralPath $File -Destination $old -Force
}

# Chỉ những gì Move-Aside để lại: thư mục cài đặt có thể chứa các file *.old của chính người dùng.
function Remove-Old {
  Get-ChildItem -LiteralPath $InstallDir -File -Filter "*.old" -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -match '^(opentrading|ot)\.exe(\.\d+)?\.old$' } |
    ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue }
}

if ($Uninstall) {
  foreach ($file in @($Exe, $Alias)) {
    if (Test-Path -LiteralPath $file) { Move-Aside $file }
  }
  Remove-Old
  $userPath = Get-UserPath
  if ($userPath -and (Test-OnPath $userPath $InstallDir)) {
    # Chỉ xóa mục của chúng ta; mọi thứ khác (kể cả mục rỗng) giữ nguyên như cũ.
    $kept = ($userPath -split ";" | Where-Object { -not (Test-SameDir $_ $InstallDir) }) -join ";"
    Set-UserPath $kept
    Write-Step "removed $InstallDir from the user PATH"
  }
  $data = if ($env:OPENTRADING_HOME) { $env:OPENTRADING_HOME } else { Join-Path $HOME ".opentrading" }
  Write-Host "OpenTrading removed from $InstallDir. Your data in $data was kept (delete it yourself if you want)." -ForegroundColor Green
  return
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("opentrading-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $work | Out-Null
try {
  if ($Binary) {
    if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) { Fail "no file at $Binary" }
    # Sao chép trước: -Binary có thể chính là file sắp bị dời sang bên.
    $new = Join-Path $work "opentrading.exe"
    Copy-Item -LiteralPath (Resolve-Path -LiteralPath $Binary).Path -Destination $new
  } else {
    $target = Get-Target
    $asset = "opentrading-$target.zip"
    $tag = if ($Version) { "v" + $Version.TrimStart("v") } else { "" }
    $base = if ($tag) { "https://github.com/$Repo/releases/download/$tag" } else { "https://github.com/$Repo/releases/latest/download" }
    # Các test trỏ biến này tới một server cục bộ chứa các archive và SHA256SUMS.
    if ($env:OPENTRADING_RELEASE_BASE) { $base = $env:OPENTRADING_RELEASE_BASE.TrimEnd("/") }
    Write-Step "downloading $asset ($(if ($tag) { $tag } else { 'latest' }))"
    $zip = Join-Path $work $asset
    try {
      Invoke-WebRequest -UseBasicParsing -Uri "$base/$asset" -OutFile $zip
      Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile (Join-Path $work "SHA256SUMS")
    } catch {
      Fail "download failed from $base ($($_.Exception.Message)). Check the version at https://github.com/$Repo/releases"
    }
    $line = Get-Content (Join-Path $work "SHA256SUMS") | Where-Object { $_ -match "\s\*?$([regex]::Escape($asset))$" } | Select-Object -First 1
    if (-not $line) { Fail "SHA256SUMS has no entry for $asset" }
    $expected = ($line -split "\s+")[0].ToLower()
    $actual = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLower()
    if ($expected -ne $actual) { Fail "checksum mismatch for $asset (expected $expected, got $actual)" }
    Expand-Archive -LiteralPath $zip -DestinationPath (Join-Path $work "x") -Force
    $new = Join-Path $work "x\opentrading.exe"
    if (-not (Test-Path -LiteralPath $new)) { Fail "$asset holds no opentrading.exe" }
  }

  New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
  Remove-Old
  Move-Aside $Exe
  Move-Aside $Alias
  try {
    Copy-Item -LiteralPath $new -Destination $Exe
    # ot.exe: một hard link tới cùng file (không tạo bản sao 100 MB thứ hai); là bản sao ở nơi không tạo được liên kết.
    try { New-Item -ItemType HardLink -Path $Alias -Target $Exe | Out-Null } catch { Copy-Item -LiteralPath $Exe -Destination $Alias }
  } catch {
    # Đặt lại phiên bản trước thay vì để không còn gì để chạy.
    foreach ($file in @($Exe, $Alias)) {
      if (-not (Test-Path -LiteralPath $file) -and (Test-Path -LiteralPath "$file.old")) { Move-Item -LiteralPath "$file.old" -Destination $file }
    }
    Fail "could not write to $InstallDir ($($_.Exception.Message))"
  }
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
# Phiên bản trước đã bị xóa trừ khi nó vẫn đang chạy; khi đó lần cài đặt hoặc cập nhật tiếp theo sẽ xóa nó.
Remove-Old

$versionOut = & $Exe --version
if ($LASTEXITCODE -ne 0) { Fail "$Exe does not start" }
$installed = @($versionOut)[0]

if (-not $NoModifyPath) {
  $userPath = Get-UserPath
  if (-not $userPath -or -not (Test-OnPath $userPath $InstallDir)) {
    $newPath = if ($userPath) { "$InstallDir;$userPath" } else { $InstallDir }
    Set-UserPath $newPath
    Write-Step "added $InstallDir to the user PATH"
  }
  if (-not (Test-OnPath $env:Path $InstallDir)) { $env:Path = "$InstallDir;$env:Path" }
  if ($env:GITHUB_PATH) { Add-Content -LiteralPath $env:GITHUB_PATH -Value $InstallDir }
}

# Một launcher `bun run install:global` cũ hơn (~\.local\bin\ot.cmd) đứng trước trên PATH sẽ được ưu tiên.
$first = Get-Command ot -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if ($first -and -not ($first.Source -like "$InstallDir\*")) {
  Write-Host "note: 'ot' currently runs $($first.Source). Remove it (in the repo: bun run uninstall:global) or put $InstallDir first on PATH." -ForegroundColor Yellow
}

Write-Host ""
Write-Host "$installed installed to $InstallDir" -ForegroundColor Green
Write-Host "Open a new terminal and run:  ot        (or: opentrading)"
Write-Host "Update later with:            ot update"
