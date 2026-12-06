# language: PowerShell, file: infcord/dist/Install-InfCord.ps1
# Staged installer/worker for InfiniteCord. The visible cmd talks to the user;
# this script does the work quietly and logs to %TEMP%\InfiniteCord-install.log.
#
#   -Stage install-phoenix   install Discord Phoenix if it is missing
#   -Stage patch             pull InfCord.exe + phoenix.dll into %LOCALAPPDATA%\InfCord
#   -Stage add               drop the runtime plugin + make the desktop shortcut
#   -Stage start             launch InfCord.exe (starts Phoenix suspended, injects)
#   -Stage all               do everything, in order
#
# ASCII-only on purpose: PowerShell 5.1 reads .ps1 as ANSI without a BOM.
param(
    [ValidateSet('all','install-phoenix','patch','add','start')]
    [string]$Stage = 'all'
)
$ErrorActionPreference = 'Stop'
$ProgressPreference    = 'SilentlyContinue'
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch {}

$repo    = 'NamsJr/InfCord'
$local   = $env:LOCALAPPDATA
$phoenix = Join-Path $local 'DiscordPhoenix\app\Discord.exe'
$install = Join-Path $local 'InfCord'
$plugins = Join-Path $local 'DiscordPhoenix\sunbird\plugins'
$log     = Join-Path $env:TEMP 'InfiniteCord-install.log'
$headers = @{ 'User-Agent' = 'InfiniteCord'; 'Accept' = 'application/vnd.github+json' }

function Log($m){ try { Add-Content -Path $log -Value ("[{0}] {1}" -f (Get-Date -Format o), $m) } catch {} }

function Get-Release {
    try { return Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" -Headers $headers -TimeoutSec 60 }
    catch { Log "release lookup failed: $($_.Exception.Message)"; return $null }
}
function Get-AssetUrl($rel, [string[]]$patterns){
    if (-not $rel) { return $null }
    foreach ($p in $patterns) {
        $hit = $rel.assets | Where-Object { $_.name -match $p } | Select-Object -First 1
        if ($hit) { return $hit.browser_download_url }
    }
    return $null
}
function Fetch($url, $dest, $label){
    if (-not $url) { throw "no asset URL for $label" }
    Log "download $label"
    Invoke-WebRequest -Uri $url -OutFile $dest -Headers $headers -TimeoutSec 600
}
function PhoenixInstalled { return (Test-Path $phoenix) }
function Close-Phoenix {
    Get-Process Discord -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -like '*DiscordPhoenix*' } |
        ForEach-Object { try { Stop-Process -Id $_.Id -Force -ErrorAction Stop } catch {} }
    Start-Sleep -Milliseconds 900
}

function Do-InstallPhoenix {
    if (PhoenixInstalled) { Log 'phoenix already installed'; return }
    $rel = Get-Release
    $url = Get-AssetUrl $rel @('DiscordPhoenixSetup\.exe$','PhoenixSetup.*\.exe$')
    $tmp = Join-Path $env:TEMP 'DiscordPhoenixSetup.exe'
    if ($url) {
        Fetch $url $tmp 'DiscordPhoenixSetup.exe'
    } elseif (Test-Path (Join-Path $local 'DiscordPhoenix\app\DiscordPhoenixSetup.exe')) {
        $tmp = Join-Path $local 'DiscordPhoenix\app\DiscordPhoenixSetup.exe'
    } else {
        Log 'no phoenix setup available'; return
    }
    Log "running phoenix setup: $tmp"
    try { Start-Process -FilePath $tmp -Wait } catch { Log "setup error: $($_.Exception.Message)" }
    for ($i = 0; $i -lt 180 -and -not (PhoenixInstalled); $i++) { Start-Sleep -Seconds 1 }
    Log "phoenix installed = $(PhoenixInstalled)"
}

function Do-Patch {
    New-Item -ItemType Directory -Force -Path $install | Out-Null
    Close-Phoenix
    $rel = Get-Release

    $exeDest  = Join-Path $install 'InfCord.exe'
    $exeLocal = Join-Path $PSScriptRoot 'InfCord.exe'
    if (Test-Path $exeLocal) {
        Copy-Item $exeLocal $exeDest -Force; Log 'InfCord.exe (local)'
    } else {
        $u = Get-AssetUrl $rel @('^InfCord\.exe$','InfCord.*\.exe$')
        if ($u) { Fetch $u $exeDest 'InfCord.exe' } else { Log 'no InfCord.exe asset' }
    }

    $dllDest  = Join-Path $install 'phoenix.dll'
    $dllLocal = Join-Path $PSScriptRoot 'phoenix.dll'
    if (Test-Path $dllLocal) {
        Copy-Item $dllLocal $dllDest -Force; Log 'phoenix.dll (local)'
    } else {
        $u = Get-AssetUrl $rel @('phoenix\.dll$','phoenix.*\.dll$')
        if ($u) { Fetch $u $dllDest 'phoenix.dll' } else { Log 'no phoenix.dll asset' }
    }
}

function Do-Add {
    New-Item -ItemType Directory -Force -Path $plugins | Out-Null
    $rel = Get-Release
    $pluginDest  = Join-Path $plugins 'infcord-updater.js'
    $pluginLocal = Join-Path $PSScriptRoot 'plugins\infcord-updater.js'
    if (Test-Path $pluginLocal) {
        Copy-Item $pluginLocal $pluginDest -Force; Log 'plugin (local)'
    } else {
        $u = Get-AssetUrl $rel @('infcord-updater\.js$')
        if (-not $u) { $u = "https://raw.githubusercontent.com/$repo/main/dist/plugins/infcord-updater.js" }
        try { Fetch $u $pluginDest 'plugin' } catch { Log "plugin fail: $($_.Exception.Message)" }
    }
    try {
        $ws = New-Object -ComObject WScript.Shell
        $sc = $ws.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Desktop')) 'InfiniteCord.lnk'))
        $sc.TargetPath = Join-Path $install 'InfCord.exe'
        $sc.WorkingDirectory = $install
        $sc.Description = 'InfiniteCord'
        $sc.Save()
        Log 'shortcut created'
    } catch { Log "shortcut fail: $($_.Exception.Message)" }
}

function Do-Start {
    $exe = Join-Path $install 'InfCord.exe'
    if (Test-Path $exe) {
        Log 'launching InfCord.exe'
        Start-Process -FilePath $exe -WorkingDirectory $install -WindowStyle Hidden
    } else {
        Log 'InfCord.exe missing at start'
    }
}

Log "=== stage: $Stage ==="
switch ($Stage) {
    'install-phoenix' { Do-InstallPhoenix }
    'patch'           { Do-Patch }
    'add'             { Do-Add }
    'start'           { Do-Start }
    'all'             { Do-InstallPhoenix; Do-Patch; Do-Add; Do-Start }
}
