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
    [ValidateSet('all','install-phoenix','update-phoenix','patch','add','start','ensure-shim','sync','plugins')]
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

# The build actually running: when the shim is installed, app\Discord.exe is
# ~150 KB and the real client lives in Discord.real.exe, so read its version.
function Get-InstalledBuild {
    $real = Join-Path (Split-Path $phoenix -Parent) 'Discord.real.exe'
    if (Test-Path $real) {
        try { $v = [string](Get-Item $real).VersionInfo.FileVersion; if ($v) { return $v } } catch {}
    }
    return (Get-PhoenixBuild)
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
    if (PhoenixInstalled) { Log "phoenix already installed: $(Get-InstalledBuild)"; return }
    $setup = Get-SetupPath
    if (-not $setup) { Log 'no phoenix setup available'; return }
    try { $sv = (Get-Item $setup).VersionInfo.FileVersion; Log "setup build: $sv (baseline $($script:ExpectedBuild))" } catch {}
    Close-Phoenix
    Invoke-SetupSilent $setup | Out-Null
    Log "phoenix installed = $(PhoenixInstalled)  build = $(Get-InstalledBuild)"
}

# Phoenix updates itself, so an existing install is left exactly as it is --
# only a missing client is installed. That keeps the runtime and the loader in
# step instead of silently downgrading a newer client to the bundled build.
function Do-EnsurePhoenix {
    if (PhoenixInstalled) { Log "phoenix build ok: $(Get-InstalledBuild)"; return $false }
    Log 'phoenix missing -> installing baseline'
    $setup = Get-SetupPath
    if (-not $setup) { Log 'no phoenix setup available to install'; return $false }
    try { $sv = (Get-Item $setup).VersionInfo.FileVersion; Log "install setup build: $sv" } catch {}
    Close-Phoenix
    Invoke-SetupSilent $setup | Out-Null
    $now = Get-InstalledBuild
    Log "phoenix build after install: $now"
    if (PhoenixInstalled) { return $true }
    return $false
}

# Copies that may be handed the same path twice (the worker runs from the
# bundle staging folder on a first install, and from %LOCALAPPDATA%\InfCord on
# every logon re-apply, where $PSScriptRoot is the destination). A raw
# Copy-Item throws "cannot overwrite with itself" and kills the stage.
function Copy-Safe($src, $dst) {
    if (-not (Test-Path $src)) { return $false }
    $same = $false
    try {
        $a = (Resolve-Path -LiteralPath $src).Path
        $b = $null
        try { $b = (Resolve-Path -LiteralPath $dst -ErrorAction Stop).Path } catch {}
        if ($b -and $a -eq $b) { $same = $true }
    } catch {}
    if ($same) { return $true }
    try { Copy-Item -LiteralPath $src -Destination $dst -Force -ErrorAction Stop; return $true }
    catch { Log "copy failed: $src -> $dst : $($_.Exception.Message)"; return $false }
}

# The watchdog runs from InfCord.exe, so the loader file is held open and a
# swap raises a sharing violation. Stop it for the copy, restart it after.
function Get-Watchdog {
    @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -eq 'InfCord.exe' -and $_.CommandLine -like '*--watch*' })
}
function Stop-WatchdogForSwap {
    $procs = @(Get-Watchdog)
    foreach ($p in $procs) { try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop } catch {} }
    if ($procs.Count -gt 0) { Start-Sleep -Milliseconds 700; Log "watchdog stopped for loader swap ($($procs.Count))" }
    return ($procs.Count -gt 0)
}
function Start-WatchdogIfAbsent {
    $exe = Join-Path $install 'InfCord.exe'
    if (-not (Test-Path $exe)) { return }
    if (@(Get-Watchdog).Count -gt 0) { return }
    try { Start-Process -FilePath $exe -ArgumentList '--watch' -WindowStyle Hidden; Log 'watchdog restarted' }
    catch { Log "watchdog restart fail: $($_.Exception.Message)" }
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

# Keep Sunbird's own startup update check off: the shim updates the loader
# before Phoenix starts, so the runtime's "update available" notice is noise.
# The other keys (onboarded, auto_start, ...) are preserved.
function Set-LauncherQuiet {
    $conf = Join-Path $local 'DiscordPhoenix\sunbird\launcher.conf'
    if (-not (Test-Path $conf)) { return }
    try {
        $lines = @(Get-Content $conf)
        $has = $false
        $out = @()
        foreach ($line in $lines) {
            if ($line -match '^\s*auto_update\s*=') { $has = $true; $out += 'auto_update=false' }
            else { $out += $line }
        }
        if (-not $has) { $out += 'auto_update=false' }
        Set-Content -Path $conf -Value $out -Encoding ASCII
        Log 'launcher.conf: auto_update=false (shim owns loader updates)'
    } catch { Log "launcher.conf update failed: $($_.Exception.Message)" }
}

# Sunbird's runtime shows a Discord-build notice (installed != supported) and an
# update prompt once per supported build. Pre-seeding their "first time" flags
# with the current supported build suppresses both without patching the runtime.
function Seed-NoticeFlags {
    $sb = Join-Path $local 'DiscordPhoenix\sunbird'
    if (-not (Test-Path $sb)) { return }
    $supported = $null
    try {
        $j = Invoke-RestMethod -Uri 'https://update.sunbird.tools/discord.json' -Headers @{ 'User-Agent' = 'InfiniteCord' } -TimeoutSec 20
        if ($j.desktop -and $j.desktop.windows) { $supported = [string]$j.desktop.windows }
    } catch {}
    if (-not $supported) { $supported = Get-InstalledBuild }
    if (-not $supported) { return }
    try {
        Set-Content -Path (Join-Path $sb 'discord-build-notice.shown') -Value $supported -Encoding ASCII -NoNewline
        Set-Content -Path (Join-Path $sb 'discord-update.prompted') -Value $supported -Encoding ASCII -NoNewline
        Log "notice flags seeded for $supported"
    } catch { Log "notice seed failed: $($_.Exception.Message)" }
}

# Pick the loader that matches the installed Phoenix build from the runtime
# manifest and install it when its SHA-256 differs from the local copy. The
# manifest maps exact builds first and falls back to "default", so a Phoenix
# update can move to the current official loader without a new release here.
function Do-Sync {
    $build = Get-InstalledBuild
    $appDir = Split-Path $phoenix -Parent
    $real  = Join-Path $appDir 'Discord.real.exe'
    $dll   = Join-Path $install 'phoenix.dll'
    $state = Join-Path $install '.sync-state'
    New-Item -ItemType Directory -Force -Path $install | Out-Null

    $idFile = Join-Path $install '.loader-id'
    $localId = ''
    if (Test-Path $idFile) { try { $localId = (Get-Content $idFile -Raw).Trim() } catch {} }

    # A build that needs a pinned, matched loader is listed in the manifest.
    $pinned = $null
    $mLocal = Join-Path $PSScriptRoot 'manifest.json'
    if (Test-Path $mLocal) {
        try {
            $m = Get-Content $mLocal -Raw | ConvertFrom-Json
            if ($m -and $m.pinned -and $build) {
                $names = @($m.pinned.PSObject.Properties.Name)
                if ($names -contains $build) { $pinned = $m.pinned.$build }
            }
            Log "manifest: local"
        } catch { Log "local manifest read failed: $($_.Exception.Message)" }
    } else {
        $rel = Get-Release
        $mu = Get-AssetUrl $rel @('^manifest\.json$')
        if ($mu) {
            try {
                $m = Invoke-RestMethod -Uri $mu -Headers $headers -TimeoutSec 30
                if ($m -and $m.pinned -and $build) {
                    $names = @($m.pinned.PSObject.Properties.Name)
                    if ($names -contains $build) { $pinned = $m.pinned.$build }
                }
            } catch { Log "manifest read failed: $($_.Exception.Message)" }
        }
    }
    # Prefer a loader shipped beside the installer over the manifest URL.
    if ($pinned -and $pinned.url) {
        $beside = Join-Path $PSScriptRoot ([IO.Path]::GetFileName([string]$pinned.url))
        if (Test-Path $beside) { $pinned.url = $beside; Log "loader: bundled $([IO.Path]::GetFileName($beside))" }
    }

    $installed = $true
    if ($pinned -and $pinned.url -and $pinned.sha256) {
        $want = ([string]$pinned.sha256).ToLower()
        $wantId = 'pinned:{0}:{1}' -f $build, $pinned.version
        $cur = $null
        if (Test-Path $dll) { try { $cur = (Get-FileHash $dll -Algorithm SHA256).Hash.ToLower() } catch {} }
        if ($cur -ne $want -or $localId -ne $wantId) {
            Log "loader sync: build $build needs pinned $($pinned.version)"
            $installed = Install-LoaderFile $pinned.url $want $wantId $pinned.version $null
        } else { Log "loader current: pinned $($pinned.version) for build $build" }
    } else {
        # Every other build uses the current official Sunbird loader. Its
        # identity and CRC-32 come from version.json, so this tracks new
        # releases without editing our manifest.
        try {
            $vj = Invoke-RestMethod -Uri 'https://assets.sunbird.tools/version.json' -Headers @{ 'User-Agent' = 'InfiniteCord' } -TimeoutSec 30
            $oid = [string]$vj.loader
            $ocrc = $null
            try { $ocrc = [uint32]$vj.loader_crcs.'phoenix-windows-x86_64.dll' } catch {}
            $wantId = 'official:' + $oid
            if ($oid -and $localId -ne $wantId) {
                Log "loader sync: official $oid"
                $u = 'https://assets.sunbird.tools/plugins/phoenix-windows-x86_64.dll'
                $installed = Install-LoaderFile $u '' $wantId $oid $ocrc
            } else { Log "loader current: official $oid for build $build" }
        } catch { Log "official loader check failed: $($_.Exception.Message)" }
    }

    Set-LauncherQuiet
    Seed-NoticeFlags

    # Stamp the client binary the sync ran against; the shim re-syncs when it
    # changes (a Phoenix update) or after six hours.
    $size = 0; $mtime = 0
    $probe = $real
    if (-not (Test-Path $probe)) { $probe = $phoenix }
    if (Test-Path $probe) {
        $fi = Get-Item $probe
        $size = [int64]$fi.Length
        try { $mtime = [int64](([DateTimeOffset]$fi.LastWriteTimeUtc).ToUnixTimeSeconds()) } catch { $mtime = 0 }
    }
    $ts = [int64]([DateTimeOffset]::UtcNow.ToUnixTimeSeconds())
    if ($installed) {
        Set-Content -Path $state -Value ("ts={0}`nsize={1}`nmtime={2}`nbuild={3}" -f $ts, $size, $mtime, $build) -Encoding ASCII
        Log "sync stamped: build=$build size=$size mtime=$mtime"
    } else {
        Log 'sync incomplete; retrying on next launch'
    }
}

# CRC-32 (IEEE) in pure PowerShell; used to verify the official loader against
# the CRC version.json publishes. uint64 math keeps PowerShell 5.1 from sign
# -extending uint32 values.
function Get-Crc32([byte[]]$bytes) {
    $table = New-Object 'uint32[]' 256
    for ($i = 0; $i -lt 256; $i++) {
        [uint64]$c = [uint64]$i
        for ($k = 0; $k -lt 8; $k++) {
            if (($c -band 1) -ne 0) { $c = [uint64]3988292384 -bxor ($c -shr 1) }
            else { $c = $c -shr 1 }
        }
        $table[$i] = [uint32]($c -band 0xFFFFFFFF)
    }
    [uint64]$crc = 4294967295
    foreach ($x in $bytes) {
        $idx = [int](($crc -bxor [uint64]$x) -band 0xFF)
        $crc = ([uint64]$table[$idx]) -bxor ($crc -shr 8)
    }
    return [uint32](($crc -bxor 4294967295) -band 4294967295)
}

# Download a loader to a temp path, verify it (SHA-256 when known, otherwise PE
# magic + optional CRC-32), keep the previous copy as phoenix.dll.bak, and swap
# it in. Returns $true on success.
function Install-LoaderFile($url, $sha, $id, $version, $crc) {
    $dll = Join-Path $install 'phoenix.dll'
    $tmp = "$dll.new"
    try {
        if (Test-Path -LiteralPath $url -PathType Leaf) {
            # Bundled loader beside the installer (offline install).
            Copy-Item $url $tmp -Force
        } else {
            Invoke-WebRequest -Uri $url -OutFile $tmp -Headers $headers -TimeoutSec 600
        }
        if ($sha) {
            $got = (Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower()
            if ($got -ne $sha) { throw "sha256 mismatch (got $got)" }
        } else {
            $bytes = [IO.File]::ReadAllBytes($tmp)
            if ($bytes.Length -lt 1MB -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) { throw 'not a PE image' }
            if ($null -ne $crc) {
                $got = Get-Crc32 $bytes
                if ([uint32]$got -ne [uint32]$crc) { throw ("crc32 mismatch (got {0} want {1})" -f $got, $crc) }
            }
        }
        if (Test-Path $dll) { Copy-Item $dll "$dll.bak" -Force -ErrorAction SilentlyContinue }
        Move-Item $tmp $dll -Force
        Set-Content -Path (Join-Path $install '.loader-id') -Value $id -Encoding ASCII -NoNewline
        $lj = Join-Path $local 'DiscordPhoenix\sunbird\locators.json'
        if (Test-Path $lj) { Remove-Item $lj -Force -ErrorAction SilentlyContinue }
        Log "loader sync: installed $version"
        return $true
    } catch {
        $line = $_.InvocationInfo.ScriptLineNumber
        Log ("loader sync failed: {0} (line {1})" -f $_.Exception.Message, $line)
        Remove-Item $tmp -Force -ErrorAction SilentlyContinue
        return $false
    }
}

function Do-Patch {
    New-Item -ItemType Directory -Force -Path $install | Out-Null
    Do-EnsurePhoenix | Out-Null
    Close-Phoenix
    # The loader swap below cannot happen while the watchdog has InfCord.exe open.
    $watchdogWasRunning = Stop-WatchdogForSwap
    $rel = Get-Release

    $exeDest  = Join-Path $install 'InfCord.exe'
    $exeLocal = Join-Path $PSScriptRoot 'InfCord.exe'
    if (Test-Path $exeLocal) {
        if (Copy-Safe $exeLocal $exeDest) { Log 'InfCord.exe (local)' }
    } else {
        $u = Get-AssetUrl $rel @('^InfCord\.exe$','InfCord.*\.exe$')
        if ($u) { try { Fetch $u $exeDest 'InfCord.exe' } catch { Log "InfCord.exe fetch failed: $($_.Exception.Message)" } }
        else { Log 'no InfCord.exe asset' }
    }

    # Taskbar / shortcut icon. Kept in the install dir, not the Phoenix app dir:
    # a Phoenix update rewrites app\ and would take the file with it.
    $icoSrc = Join-Path $PSScriptRoot 'discord.ico'
    if (Test-Path $icoSrc) {
        if (Copy-Safe $icoSrc (Join-Path $install 'discord.ico')) { Log 'discord.ico (local)' }
    } elseif (Test-Path (Join-Path $install 'InfCord.exe')) {
        # No ico shipped beside the installer: rebuild one from the installed
        # client so the shortcut still has a real icon to point at.
        try {
            $dump = Join-Path $PSScriptRoot 'icodump.exe'
            if (Test-Path $dump) { & $dump $phoenix (Join-Path $install 'discord.ico') | Out-Null }
        } catch { Log "ico rebuild fail: $($_.Exception.Message)" }
    }

    $dllDest  = Join-Path $install 'phoenix.dll'
    $dllLocal = Join-Path $PSScriptRoot 'phoenix.dll'
    if (-not (Test-Path $dllDest)) {
        # Nothing installed yet: seed with the bundled loader. The sync stage
        # (and every shim launch) replaces it with the build-matched one.
        if (Test-Path $dllLocal) {
            if (Copy-Safe $dllLocal $dllDest) { Log 'phoenix.dll (local seed)' }
        } else {
            $u = Get-AssetUrl $rel @('phoenix\.dll$','phoenix.*\.dll$')
            if ($u) { try { Fetch $u $dllDest 'phoenix.dll' } catch { Log "phoenix.dll fetch failed: $($_.Exception.Message)" } }
            else { Log 'no phoenix.dll asset' }
        }
    } else { Log 'phoenix.dll present (sync keeps it current)' }

    Do-EnsureShim
    Do-Sync
    if ($watchdogWasRunning) { Start-WatchdogIfAbsent }
}

# Install one Sunbird component plugin from the site, verified against the
# CRC-32 version.json publishes (`wasm_plugins`).
function Ensure-Plugin($name, $crc) {
    $dest = Join-Path $plugins "$name.wasm"
    if (Test-Path $dest) {
        try {
            $have = Get-Crc32 ([IO.File]::ReadAllBytes($dest))
            if ($null -eq $crc -or [uint32]$have -eq [uint32]$crc) { Log "plugin $name current"; return }
        } catch {}
    }
    $tmp = "$dest.new"
    try {
        Invoke-WebRequest -Uri "https://assets.sunbird.tools/plugins/$name.wasm" -OutFile $tmp -Headers $headers -TimeoutSec 300
        $bytes = [IO.File]::ReadAllBytes($tmp)
        # wasm component magic: 00 61 73 6D
        if ($bytes.Length -lt 8 -or $bytes[0] -ne 0 -or $bytes[1] -ne 0x61 -or $bytes[2] -ne 0x73 -or $bytes[3] -ne 0x6D) {
            throw 'not a wasm component'
        }
        if ($null -ne $crc) {
            $got = Get-Crc32 $bytes
            if ([uint32]$got -ne [uint32]$crc) { throw ("crc32 mismatch (got {0} want {1})" -f $got, $crc) }
        }
        Move-Item $tmp $dest -Force
        Log "plugin installed: $name"
    } catch {
        Log "plugin $name failed: $($_.Exception.Message)"
        Remove-Item $tmp -Force -ErrorAction SilentlyContinue
    }
}

# The two Vencord features already exist as native Sunbird components, so those
# are installed from the catalog; any plugin packed beside the installer is
# copied in as-is. The public build ships none, so nothing local is assumed.
function Do-Plugins {
    New-Item -ItemType Directory -Force -Path $plugins | Out-Null
    # Whatever the build embedded as a .js travels in the bundle; install each.
    $packed = @(Get-ChildItem -LiteralPath $PSScriptRoot -Filter *.js -File -ErrorAction SilentlyContinue)
    foreach ($f in $packed) {
        $dst = Join-Path $plugins $f.Name
        $same = $false
        if (Test-Path $dst) { try { $same = ([IO.File]::ReadAllText($dst) -eq [IO.File]::ReadAllText($f.FullName)) } catch {} }
        if ($same) { Log "packed plugin $($f.Name) current" }
        else {
            if (Copy-Safe $f.FullName $dst) { Log "packed plugin installed: $($f.Name)" }
        }
    }
    $vj = $null
    try {
        $vj = Invoke-RestMethod -Uri 'https://assets.sunbird.tools/version.json' -Headers @{ 'User-Agent' = 'InfiniteCord' } -TimeoutSec 30
    } catch { Log "plugin catalog unavailable: $($_.Exception.Message)"; return }
    foreach ($name in @('fakenitro', 'message-logger')) {
        $crc = $null
        try { $crc = [uint32]$vj.wasm_plugins.$name } catch {}
        Ensure-Plugin $name $crc
    }
}

function Do-Add {
    New-Item -ItemType Directory -Force -Path $plugins | Out-Null
    # The old updater plugin showed "update available" toasts. The shim now
    # updates the loader silently before launch, so the plugin is removed.
    foreach ($stale in @((Join-Path $plugins 'infcord-updater.js'), (Join-Path $local 'DiscordPhoenix\sunbird\storage\infcord-updater.json'))) {
        if (Test-Path $stale) { try { Remove-Item $stale -Force -ErrorAction Stop; Log "removed $([IO.Path]::GetFileName($stale))" } catch {} }
    }
    try {
        $ws = New-Object -ComObject WScript.Shell
        $sc = $ws.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Desktop')) 'InfiniteCord.lnk'))
        $sc.TargetPath = Join-Path $install 'InfCord.exe'
        $sc.WorkingDirectory = $install
        $sc.Description = 'InfiniteCord'
        # Point the shortcut at the ICO file, not at an exe resource index: a
        # rebuilt loader then cannot blank the icon.
        $ico = Join-Path $install 'discord.ico'
        if (Test-Path $ico) { $sc.IconLocation = "$ico,0" }
        $sc.Save()
        Log 'shortcut created'
    } catch { Log "shortcut fail: $($_.Exception.Message)" }

    Do-Plugins

    # Persist the worker and register the two logon entries: ensure-shim
    # re-applies the shim, and the watchdog re-applies it within a minute of a
    # Phoenix update restoring the vanilla client.
    try {
        $ps1self = Join-Path $install 'Install-InfCord.ps1'
        if (Copy-Safe $PSCommandPath $ps1self) { Log 'worker persisted to install dir' }
        $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
        $runCmd = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + $ps1self + '" -Stage ensure-shim'
        Set-ItemProperty -Path $runKey -Name 'InfiniteCordShim' -Value $runCmd -Force
        $watchExe = Join-Path $install 'InfCord.exe'
        Set-ItemProperty -Path $runKey -Name 'InfiniteCordWatch' -Value ('"' + $watchExe + '" --watch') -Force
        Log 'logon self-heal + watchdog registered (HKCU Run)'
    } catch { Log "logon setup fail: $($_.Exception.Message)" }

    Set-LauncherQuiet
    Seed-NoticeFlags

    # Start the watchdog now if it is not already running.
    Start-WatchdogIfAbsent
}

function Do-Start {
    $appDir  = Split-Path $phoenix -Parent
    $discord = Join-Path $appDir 'Discord.exe'
    $real    = Join-Path $appDir 'Discord.real.exe'
    if ((Test-Path $real) -and (Test-Path $discord)) {
        # The shim syncs the loader and injects before the client starts.
        Log 'launching Phoenix via shim (sync + auto-inject)'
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
    'sync'            { Do-Sync }
    'plugins'         { Do-Plugins }
    'all'             { Do-InstallPhoenix; Do-Patch; Do-Add; Do-Start }
}
