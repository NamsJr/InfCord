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
    [ValidateSet('all','install-phoenix','update-phoenix','patch','add','start','ensure-shim')]
    [string]$Stage = 'all'
)
$ErrorActionPreference = 'Stop'
$ProgressPreference    = 'SilentlyContinue'
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch {}

$repo     = 'NamsJr/InfCord'
$assetTag = 'runtime'   # release tag that holds the binaries (kept out of version releases)
$local    = $env:LOCALAPPDATA
$phoenix = Join-Path $local 'DiscordPhoenix\app\Discord.exe'
$install = Join-Path $local 'InfCord'
$plugins = Join-Path $local 'DiscordPhoenix\sunbird\plugins'
$log     = Join-Path $env:TEMP 'InfiniteCord-install.log'
$headers = @{ 'User-Agent' = 'InfiniteCord'; 'Accept' = 'application/vnd.github+json' }

function Log($m){ try { Add-Content -Path $log -Value ("[{0}] {1}" -f (Get-Date -Format o), $m) } catch {} }

function Get-Release {
    # binaries live in the dedicated asset release, not the version release
    try { return Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/tags/$assetTag" -Headers $headers -TimeoutSec 60 }
    catch { Log "asset release lookup failed: $($_.Exception.Message)"; return $null }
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

# The Phoenix build our bundled phoenix.dll was compiled against (its hooks
# resolve native functions by byte signature, so a different Phoenix build
# installs wrong addresses and crashes -- e.g. on opening Settings). Bump these
# two in lockstep with the runtime asset whenever phoenix.dll is rebuilt.
$script:ExpectedBuild   = '0.1.0.2383'
$script:ExpectedRelease = '0.1.0-dev.20261129150504.gef01fa9'

function Get-PhoenixBuild {
    foreach ($k in @(
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\DiscordPhoenix',
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\DiscordPhoenix',
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\DiscordPhoenix')) {
        try { $dv = (Get-ItemProperty -Path $k -Name DisplayVersion -ErrorAction Stop).DisplayVersion; if ($dv) { return [string]$dv } } catch {}
    }
    if (Test-Path $phoenix) { try { return [string](Get-Item $phoenix).VersionInfo.FileVersion } catch {} }
    return ''
}

function Close-Phoenix {
    Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object { ($_.Name -eq 'Discord.exe' -or $_.Name -eq 'Discord.real.exe') -and $_.ExecutablePath -like '*DiscordPhoenix\app\*' } |
        ForEach-Object { try { Stop-Process -Id $_.ProcessId -Force -ErrorAction Stop } catch {} }
    Start-Sleep -Milliseconds 1200
}

# Locate the Phoenix setup that matches our runtime: the copy next to this
# script first, then the release asset (pinned to ExpectedBuild), then any app copy.
function Get-SetupPath {
    $tmp = Join-Path $env:TEMP 'DiscordPhoenixSetup.exe'
    $localSetup = Join-Path $PSScriptRoot 'DiscordPhoenixSetup.exe'
    if (Test-Path $localSetup) {
        if ($localSetup -ne $tmp) { try { Copy-Item $localSetup $tmp -Force } catch { Log "local setup copy fail: $($_.Exception.Message)" } }
        Log 'setup: local (next to script)'
        if (Test-Path $tmp) { return $tmp }
    }
    $rel = Get-Release
    $url = Get-AssetUrl $rel @('DiscordPhoenixSetup\.exe$','PhoenixSetup.*\.exe$')
    if ($url) { try { Fetch $url $tmp 'DiscordPhoenixSetup.exe'; return $tmp } catch { Log "setup download fail: $($_.Exception.Message)" } }
    $appSetup = Join-Path $local 'DiscordPhoenix\app\DiscordPhoenixSetup.exe'
    if (Test-Path $appSetup) { Log 'setup: existing app copy'; return $appSetup }
    return $null
}

# Run the Phoenix setup quietly. It replaces the installed build with its own
# payload and may relaunch itself, so poll for the install marker afterwards.
function Invoke-SetupSilent($path) {
    try { Log "setup run: --silent"; $p = Start-Process -FilePath $path -ArgumentList '--silent' -PassThru -ErrorAction Stop; $null = $p.WaitForExit(300000) }
    catch { Log "setup error: $($_.Exception.Message)" }
    for ($i = 0; $i -lt 120 -and -not (PhoenixInstalled); $i++) { Start-Sleep -Seconds 1 }
    return (PhoenixInstalled)
}

function Do-InstallPhoenix {
    if ((PhoenixInstalled) -and ((Get-PhoenixBuild) -eq $script:ExpectedBuild)) { Log 'phoenix already installed (correct build)'; return }
    $setup = Get-SetupPath
    if (-not $setup) { Log 'no phoenix setup available'; return }
    try { $sv = (Get-Item $setup).VersionInfo.FileVersion; Log "setup build: $sv (expected $($script:ExpectedBuild))" } catch {}
    Close-Phoenix
    Invoke-SetupSilent $setup | Out-Null
    Log "phoenix installed = $(PhoenixInstalled)  build = $(Get-PhoenixBuild)  expected = $($script:ExpectedBuild)"
}

# Guarantee the installed Phoenix is the exact build the runtime targets. If it
# is missing or a different build, run the matching setup silently to align it,
# then drop the cached hook locators so the runtime re-resolves for this build.
function Do-EnsurePhoenix {
    $want = $script:ExpectedBuild
    $cur  = Get-PhoenixBuild
    if ($cur -eq $want) { Log "phoenix build ok: $cur"; return $false }
    Log "phoenix build '$cur' != expected '$want' -> aligning"
    $setup = Get-SetupPath
    if (-not $setup) { Log 'no phoenix setup available to align build'; return $false }
    try { $sv = (Get-Item $setup).VersionInfo.FileVersion; Log "align setup build: $sv" } catch {}
    Close-Phoenix
    Invoke-SetupSilent $setup | Out-Null
    $now = Get-PhoenixBuild
    Log "phoenix build after align: $now (ok=$($now -eq $want))"
    if ($now -eq $want) {
        $lj = Join-Path $local 'DiscordPhoenix\sunbird\locators.json'
        if (Test-Path $lj) { try { Remove-Item $lj -Force -ErrorAction Stop; Log 'cleared stale locators.json' } catch { Log "could not clear locators.json: $($_.Exception.Message)" } }
        return $true
    }
    return $false
}

function PhoenixRunning {
    [bool](Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object { ($_.Name -eq 'Discord.exe' -or $_.Name -eq 'Discord.real.exe') -and $_.ExecutablePath -like '*DiscordPhoenix\app\*' })
}

# Turn app\Discord.exe into our shim so every launch auto-injects. The real
# Phoenix binary is preserved beside it as Discord.real.exe. Idempotent and
# update-safe: a large app\Discord.exe is real Phoenix (~hundreds of MB), a tiny
# one is the shim (~150 KB), so an update that restores vanilla is detected and
# re-preserved instead of being overwritten.
function Do-EnsureShim {
    $appDir  = Split-Path $phoenix -Parent
    $discord = Join-Path $appDir 'Discord.exe'
    $real    = Join-Path $appDir 'Discord.real.exe'
    $shimSrc = Join-Path $install 'InfCord.exe'
    if (-not (Test-Path $shimSrc)) { Log 'shim source missing (InfCord.exe), skip'; return }
    if (-not (Test-Path $discord))  { Log 'app Discord.exe missing, skip shim'; return }
    if (PhoenixRunning) { Log 'phoenix running; defer shim ensure'; return }

    $len = (Get-Item $discord).Length
    $looksReal = ($len -gt 10MB)
    $realExists = (Test-Path $real)

    if (-not $realExists) {
        # first install: current app\Discord.exe is the real Phoenix -> preserve it
        try { Copy-Item $discord $real -Force } catch { Log "could not preserve real: $($_.Exception.Message)"; return }
    } elseif ($looksReal) {
        # an update put vanilla back at app\Discord.exe -> refresh real, then shim
        try { Copy-Item $discord $real -Force } catch { Log "could not refresh real: $($_.Exception.Message)"; return }
    }
    # if real exists and app\Discord.exe is small, it is already a shim; never touch real.

    try {
        $srcHash = (Get-FileHash $shimSrc -Algorithm SHA256).Hash
        $curHash = $null; try { $curHash = (Get-FileHash $discord -Algorithm SHA256).Hash } catch {}
        if ($curHash -ne $srcHash) {
            Copy-Item $shimSrc $discord -Force
            Log 'shim installed/updated (app\Discord.exe -> InfCord shim)'
        } else {
            Log 'shim already current'
        }
    } catch { Log "shim install failed: $($_.Exception.Message)" }
}

function Do-Patch {
    New-Item -ItemType Directory -Force -Path $install | Out-Null
    Do-EnsurePhoenix | Out-Null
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

    Do-EnsureShim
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

    # persist the installer so a logon task can re-apply the shim after updates/reboots
    try {
        $ps1self = Join-Path $install 'Install-InfCord.ps1'
        Copy-Item $PSCommandPath $ps1self -Force
        $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
        $runCmd = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + $ps1self + '" -Stage ensure-shim'
        Set-ItemProperty -Path $runKey -Name 'InfiniteCordShim' -Value $runCmd -Force
        Log 'logon self-heal (HKCU Run) registered'
    } catch { Log "logon self-heal setup fail: $($_.Exception.Message)" }
}

function Do-Start {
    $appDir  = Split-Path $phoenix -Parent
    $discord = Join-Path $appDir 'Discord.exe'
    $real    = Join-Path $appDir 'Discord.real.exe'
    if ((Test-Path $real) -and (Test-Path $discord)) {
        Log 'launching Phoenix via shim (auto-inject)'
        Start-Process -FilePath $discord -WorkingDirectory $appDir -WindowStyle Hidden
    } else {
        $exe = Join-Path $install 'InfCord.exe'
        if (Test-Path $exe) {
            Log 'launching InfCord.exe'
            Start-Process -FilePath $exe -WorkingDirectory $install -WindowStyle Hidden
        } else {
            Log 'InfCord.exe missing at start'
        }
    }
}

Log "=== stage: $Stage ==="
switch ($Stage) {
    'install-phoenix' { Do-InstallPhoenix }
    'update-phoenix'  { Do-EnsurePhoenix | Out-Null }
    'patch'           { Do-Patch }
    'add'             { Do-Add }
    'start'           { Do-Start }
    'ensure-shim'     { Do-EnsureShim }
    'all'             { Do-InstallPhoenix; Do-Patch; Do-Add; Do-Start }
}
