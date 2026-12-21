# Trinh cai dat OpenTrading cho Windows (PowerShell 5.1+).
#
#   powershell -ExecutionPolicy ByPass -c "irm https://raw.githubusercontent.com/FinDaHuman/OpenTrading/main/install.ps1 | iex"
#
# Tuy chon (chay truc tiep file, hoac dat bien moi truong tuong ung truoc `irm | iex`):
#   -Version 0.2.0     cai release do thay vi ban moi nhat          (OPENTRADING_VERSION)
#   -InstallDir <dir>  noi dat opentrading.exe va ot.exe              (OPENTRADING_INSTALL_DIR)
#                      mac dinh: %USERPROFILE%\.opentrading\bin
#   -Binary <file>     cai mot opentrading.exe cuc bo thay vi tai ve
#   -NoModifyPath      khong them thu muc vao PATH cua nguoi dung
#   -Uninstall         go opentrading.exe, ot.exe va muc PATH (giu du lieu ~\.opentrading)

param(
  [string]$Version = $env:OPENTRADING_VERSION,
  [string]$InstallDir = $env:OPENTRADING_INSTALL_DIR,
  [string]$Binary = "",
  [switch]$NoModifyPath,
  [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
# Windows PowerShell 5.1 ve thanh tien trinh cho tung chunk, khien viec tai 40 MB cham nhu rua bo.
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$Repo = "FinDaHuman/OpenTrading"
if (-not $InstallDir) { $InstallDir = Join-Path $HOME ".opentrading\bin" }
$InstallDir = [IO.Path]::GetFullPath($InstallDir)
$Exe = Join-Path $InstallDir "opentrading.exe"
$Alias = Join-Path $InstallDir "ot.exe"

function Write-Step([string]$Text) { Write-Host $Text -ForegroundColor DarkGray }
# throw, khong bao gio exit: khi chay qua `irm | iex`, exit se dong cua so PowerShell cua nguoi dung.
function Fail([string]$Text) { throw "OpenTrading install: $Text" }

# PATH cua nguoi dung doc thang tu registry: khong mo rong bien (%USERPROFILE%\... giu nguyen nhu da viet) va
# ghi lai duoi dang REG_EXPAND_SZ. [Environment]::SetEnvironmentVariable se mo rong moi muc
# va luu thanh mot chuoi thuong.
function Get-UserPath {
  $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment")
  try { [string]$key.GetValue("Path", "", "DoNotExpandEnvironmentNames") } finally { $key.Close() }
}

function Set-UserPath([string]$Value) {
  $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)
  try { $key.SetValue("Path", $Value, [Microsoft.Win32.RegistryValueKind]::ExpandString) } finally { $key.Close() }
  # Dat bat ky bien nguoi dung nao cung phat WM_SETTINGCHANGE, nen cac terminal moi se thay PATH moi.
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
  # Gia tri cua chinh may: OSArchitecture bao X64 tren Windows on ARM khi PowerShell nay chay
  # gia lap (duoc khoi dong tu mot chuong trinh x64 nhu Git Bash).
  $arch = ""
  try {
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey("SYSTEM\CurrentControlSet\Control\Session Manager\Environment")
    try { $arch = [string]$key.GetValue("PROCESSOR_ARCHITECTURE") } finally { $key.Close() }
  } catch {}
  if ($arch -eq "AMD64") { $arch = "X64" }
  if ($arch -ne "Arm64" -and $arch -ne "X64") { $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() }
  if ($arch -eq "Arm64") { return "windows-arm64" }
  if ($arch -ne "X64") { Fail "unsupported CPU architecture: $arch (OpenTrading ships x64 and arm64)" }
  # PF_AVX2_INSTRUCTIONS_AVAILABLE = 40. Khi chinh phep kiem tra that bai, ban build baseline la lua chon an toan.
  $avx2 = $false
  try {
    $kernel = Add-Type -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool IsProcessorFeaturePresent(int f);' -Name OtKernel32 -Namespace OtInstall -PassThru
    $avx2 = $kernel::IsProcessorFeaturePresent(40)
  } catch {}
  if ($avx2) { "windows-x64" } else { "windows-x64-baseline" }
}

# Mot opentrading.exe dang chay (hoac lien ket ot.exe cua no) co the doi ten nhung khong ghi de duoc.
function Move-Aside([string]$File) {
  if (-not (Test-Path -LiteralPath $File)) { return }
  $old = "$File.old"
  Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath $old) { $old = "$File.$([DateTime]::Now.Ticks).old" }
  Move-Item -LiteralPath $File -Destination $old -Force
}

# Chi nhung gi Move-Aside de lai: thu muc cai dat co the chua cac file *.old cua chinh nguoi dung.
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
    # Chi xoa muc cua chung ta; moi thu khac (ke ca muc rong) giu nguyen nhu cu.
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
    # Sao chep truoc: -Binary co the chinh la file sap bi doi sang ben.
    $new = Join-Path $work "opentrading.exe"
    Copy-Item -LiteralPath (Resolve-Path -LiteralPath $Binary).Path -Destination $new
  } else {
    $target = Get-Target
    $asset = "opentrading-$target.zip"
    $tag = if ($Version) { "v" + $Version.TrimStart("v") } else { "" }
    $base = if ($tag) { "https://github.com/$Repo/releases/download/$tag" } else { "https://github.com/$Repo/releases/latest/download" }
    # Cac test tro bien nay toi mot server cuc bo chua cac archive va SHA256SUMS.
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
    # ot.exe: mot hard link toi cung file (khong tao ban sao 100 MB thu hai); la ban sao o noi khong tao duoc lien ket.
    try { New-Item -ItemType HardLink -Path $Alias -Target $Exe | Out-Null } catch { Copy-Item -LiteralPath $Exe -Destination $Alias }
  } catch {
    # Dat lai phien ban truoc thay vi de khong con gi de chay.
    foreach ($file in @($Exe, $Alias)) {
      if (-not (Test-Path -LiteralPath $file) -and (Test-Path -LiteralPath "$file.old")) { Move-Item -LiteralPath "$file.old" -Destination $file }
    }
    Fail "could not write to $InstallDir ($($_.Exception.Message))"
  }
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
# Phien ban truoc da bi xoa tru khi no van dang chay; khi do lan cai dat hoac cap nhat tiep theo se xoa no.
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

# Mot launcher `bun run install:global` cu hon (~\.local\bin\ot.cmd) dung truoc tren PATH se duoc uu tien.
$first = Get-Command ot -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if ($first -and -not ($first.Source -like "$InstallDir\*")) {
  Write-Host "note: 'ot' currently runs $($first.Source). Remove it (in the repo: bun run uninstall:global) or put $InstallDir first on PATH." -ForegroundColor Yellow
}

Write-Host ""
Write-Host "$installed installed to $InstallDir" -ForegroundColor Green
Write-Host "Open a new terminal and run:  ot        (or: opentrading)"
Write-Host "Update later with:            ot update"
