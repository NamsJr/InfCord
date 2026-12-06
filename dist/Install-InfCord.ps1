# language: PowerShell, file: infcord/dist/Install-InfCord.ps1
# Installs InfCord from the GitHub release: pulls InfCord.exe + the runtime
# (phoenix.dll) from the latest release of NamsJr/InfCord, sets up the plugin
# folder, drops the updater plugin, and makes a desktop shortcut.
#
#   powershell -ExecutionPolicy Bypass -File .\Install-InfCord.ps1
#   powershell -ExecutionPolicy Bypass -File .\Install-InfCord.ps1 -Tag v0.1.0
#
# If InfCord.exe / phoenix.dll already sit next to this script (e.g. you unpacked
# the release zip), those local copies are used instead of downloading. No admin
# needed for user folders.
param(
    [string]$Tag = 'latest'
)
$ErrorActionPreference = 'Stop'
$ProgressPreference    = 'SilentlyContinue'

$repo     = 'NamsJr/InfCord'
$src      = $PSScriptRoot
$install  = Join-Path $env:LOCALAPPDATA 'InfCord'
$sunbird  = Join-Path $env:LOCALAPPDATA 'DiscordPhoenix\sunbird'
$plugins  = Join-Path $sunbird 'plugins'

# TLS + UA so GitHub is happy without a browser
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch {}
$headers = @{ 'User-Agent' = 'InfCord-Installer'; 'Accept' = 'application/vnd.github+json' }

New-Item -ItemType Directory -Force -Path $install, $plugins | Out-Null
Write-Host "Installing InfCord -> $install" -ForegroundColor Cyan

# ---------------------------------------------------------------- release lookup
$api = if ($Tag -eq 'latest') {
    "https://api.github.com/repos/$repo/releases/latest"
} else {
    "https://api.github.com/repos/$repo/releases/tags/$Tag"
}

function Get-AssetUrl([string]$rel, [string[]]$patterns) {
    foreach ($p in $patterns) {
        $hit = $rel.assets | Where-Object { $_.name -match $p } | Select-Object -First 1
        if ($hit) { return $hit.browser_download_url }
    }
    return $null
}

$release = $null
try {
    $release = Invoke-RestMethod -Uri $api -Headers $headers -TimeoutSec 60
    Write-Host ("  release: {0}  ({1} assets)" -f $release.tag_name, ($release.assets | Measure-Object).Count)
} catch {
    Write-Host "  ! could not read release info: $($_.Exception.Message)" -ForegroundColor Yellow
}

function Fetch-File([string]$url, [string]$dest, [string]$label) {
    if (-not $url) { throw "$label has no download URL in the release." }
    Write-Host "  downloading $label ..."
    Invoke-WebRequest -Uri $url -OutFile $dest -Headers $headers -TimeoutSec 300
    if (-not (Test-Path $dest)) { throw "$label download produced no file." }
    $bytes = [IO.File]::ReadAllBytes($dest)
    $okMZ  = ($bytes.Length -ge 2 -and $bytes[0] -eq 0x4D -and $bytes[1] -eq 0x5A)
    Write-Host ("  + {0}  {1:N0} bytes  MZ={2}" -f $label, $bytes.Length, $okMZ)
    return $okMZ
}

# ------------------------------------------------------------------ 1) launcher
$exeLocal = Join-Path $src 'InfCord.exe'
$exeDest  = Join-Path $install 'InfCord.exe'
if (Test-Path $exeLocal) {
    Copy-Item $exeLocal $exeDest -Force
    Write-Host "  + InfCord.exe (local copy)"
} else {
    $url = if ($release) { Get-AssetUrl $release @('^InfCord\.exe$', 'InfCord.*\.exe$') } else { $null }
    if (-not $url) { throw "InfCord.exe is not next to the script AND not in the release assets. Attach InfCord.exe to a release, or run this from the release zip." }
    [void](Fetch-File $url $exeDest 'InfCord.exe')
}

# ------------------------------------------------------------------ 2) runtime
$dllLocal = Join-Path $src 'phoenix.dll'
$dllDest  = Join-Path $install 'phoenix.dll'
$runtimeOk = $false
if (Test-Path $dllLocal) {
    Copy-Item $dllLocal $dllDest -Force
    Write-Host ("  + phoenix.dll (local copy)  {0:N1} MB" -f ((Get-Item $dllLocal).Length/1MB))
    $runtimeOk = $true
} elseif ($release) {
    $url = Get-AssetUrl $release @('phoenix\.dll$', 'phoenix.*\.dll$', 'phoenix-windows-x86_64\.dll$')
    if ($url) {
        $runtimeOk = Fetch-File $url $dllDest 'phoenix.dll'
    } else {
        Write-Host "  ! release has no phoenix.dll asset." -ForegroundColor Yellow
    }
}
if (-not $runtimeOk) {
    Write-Host "  ! runtime missing - InfCord will start Phoenix but no plugins will load." -ForegroundColor Yellow
    Write-Host "    Attach phoenix.dll as a release asset, then re-run this installer." -ForegroundColor Yellow
}

# ------------------------------------------------------------------ 3) plugins
$updaterUrl  = "https://raw.githubusercontent.com/$repo/main/dist/plugins/infcord-updater.js"
$updaterDest = Join-Path $plugins 'infcord-updater.js'
try {
    Invoke-WebRequest -Uri $updaterUrl -OutFile $updaterDest -Headers $headers -TimeoutSec 60
    Write-Host "  + plugin infcord-updater.js (update prompt)"
} catch {
    Write-Host "  ! updater plugin not downloaded ($($_.Exception.Message)); skipping." -ForegroundColor Yellow
}

# ------------------------------------------------------------------ 4) shortcut
try {
    $ws = New-Object -ComObject WScript.Shell
    $sc = $ws.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Desktop')) 'InfCord.lnk'))
    $sc.TargetPath = Join-Path $install 'InfCord.exe'
    $sc.WorkingDirectory = $install
    $sc.Description = 'InfCord (Phoenix + plugin runtime)'
    $sc.Save()
    Write-Host "  + Desktop shortcut: InfCord"
} catch { Write-Host "  ! shortcut skipped: $($_.Exception.Message)" -ForegroundColor Yellow }

Write-Host "`nInstalled." -ForegroundColor Green
Write-Host "`nNext (one time, as Administrator):" -ForegroundColor Cyan
Write-Host "  Right-click Run-Allow-InfCord.bat -> Run as administrator"
Write-Host "  (adds Defender exclusions so InfCord + the runtime are not quarantined)"
Write-Host "`nThen double-click Desktop\InfCord.lnk (or run InfCord.exe)."
