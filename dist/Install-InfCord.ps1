# language: PowerShell, file: infcord/dist/Install-InfCord.ps1
# Installs InfCord into %LOCALAPPDATA%\InfCord together with the Sunbird
# runtime (phoenix.dll), prepares the runtime's plugins folder, and drops a
# desktop shortcut. Run it (no admin needed for user folders).
#   powershell -ExecutionPolicy Bypass -File .\Install-InfCord.ps1
$ErrorActionPreference = 'Stop'
$src     = $PSScriptRoot
$install = Join-Path $env:LOCALAPPDATA 'InfCord'
$sunbird = Join-Path $env:LOCALAPPDATA 'DiscordPhoenix\sunbird'
$plugins = Join-Path $sunbird 'plugins'

New-Item -ItemType Directory -Force -Path $install, $plugins | Out-Null

Write-Host "Installing to $install" -ForegroundColor Cyan

# 1) launcher
$exe = Join-Path $src 'InfCord.exe'
if (-not (Test-Path $exe)) { throw "InfCord.exe missing next to this script ($src)." }
Copy-Item $exe $install -Force
Write-Host "  + InfCord.exe"

# 2) runtime (the whole point of "installs with it")
$dll = Join-Path $src 'phoenix.dll'
$installedRuntime = $false
if (Test-Path $dll) {
    Copy-Item $dll $install -Force
    Write-Host "  + phoenix.dll (Sunbird runtime)  $([math]::Round((Get-Item $dll).Length/1MB,1)) MB"
    $installedRuntime = $true
} else {
    Write-Host "  ! phoenix.dll not found next to this script." -ForegroundColor Yellow
    Write-Host "    Download it, put it here, re-run install:" -ForegroundColor Yellow
    Write-Host "    https://assets.sunbird.tools/plugins/phoenix-windows-x86_64.dll" -ForegroundColor Yellow
}

# 3) bundled plugins, if any ship in dist\plugins
$plugSrc = Join-Path $src 'plugins'
if (Test-Path $plugSrc) {
    Get-ChildItem $plugSrc -Filter *.js -ErrorAction SilentlyContinue | ForEach-Object {
        Copy-Item $_.FullName $plugins -Force
        Write-Host "  + plugin $($_.Name)"
    }
}

# 4) desktop shortcut
try {
    $ws = New-Object -ComObject WScript.Shell
    $sc = $ws.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Desktop')) 'InfCord.lnk'))
    $sc.TargetPath = Join-Path $install 'InfCord.exe'
    $sc.WorkingDirectory = $install
    $sc.Description = 'InfCord (Phoenix + Sunbird runtime)'
    $sc.Save()
    Write-Host "  + Desktop shortcut: InfCord"
} catch { Write-Host "  ! shortcut skipped: $($_.Exception.Message)" -ForegroundColor Yellow }

Write-Host "`nInstalled." -ForegroundColor Green
if (-not $installedRuntime) {
    Write-Host "phoenix.dll is still missing, so the runtime will not load until you add it." -ForegroundColor Yellow
}
Write-Host "`nNext (one time, as Administrator):" -ForegroundColor Cyan
Write-Host "  Right-click Run-Allow-InfCord.bat -> Run as administrator"
Write-Host "  (adds Defender exclusions so InfCord + the runtime are not quarantined)"
Write-Host "`nThen double-click Desktop\InfCord.lnk (or run InfCord.exe)."
