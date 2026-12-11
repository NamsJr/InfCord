# language: PowerShell, file: tools/Check-InfCord.ps1, target: Windows 10/11
# Reports which loader is installed and whether the icon work is in it.
# Prints one line per check, no changes to the machine.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File Check-InfCord.ps1

$ErrorActionPreference = 'Continue'

$inst = Join-Path $env:LOCALAPPDATA 'InfCord'
$app  = Join-Path $env:LOCALAPPDATA 'DiscordPhoenix\app'
$log  = Join-Path $inst 'shim.log'
$ico  = Join-Path $inst 'discord.ico'

function Line($name, $value) { "{0,-24} {1}" -f $name, $value }

$shim = Join-Path $app 'Discord.exe'
$real = Join-Path $app 'Discord.real.exe'
$loader = Join-Path $inst 'InfCord.exe'

Line 'install dir' $inst
Line 'loader present' (Test-Path $loader)
if (Test-Path $loader) {
    $len = (Get-Item $loader).Length
    # 0.1.2 with the icon stamped is ~320-330 KB; the published 1.1 was ~230 KB.
    $verdict = if ($len -ge 300KB) { 'current (icon build)' } else { 'OLD loader - icon work missing' }
    Line 'loader size' ("{0:N0} bytes  -> {1}" -f $len, $verdict)
    Line 'loader sha256' ((Get-FileHash $loader -Algorithm SHA256).Hash.Substring(0, 24))
}

Line 'patch state' $(if (-not (Test-Path $shim)) { 'app\Discord.exe missing' }
    elseif ((Get-Item $shim).Length -ge 10MB) { 'VANILLA client at app\Discord.exe (shim lost)' }
    elseif (Test-Path $real) { 'shim applied, real client preserved' }
    else { 'shim present but Discord.real.exe missing' })

Line 'discord.ico' $(if (Test-Path $ico) { "{0} bytes" -f (Get-Item $ico).Length } else { 'MISSING - shortcuts and stamp have nothing to read' })

$hb = Join-Path $inst '.watch-heartbeat'
if (Test-Path $hb) {
    $age = [math]::Round(((Get-Date) - (Get-Item $hb).LastWriteTime).TotalSeconds, 1)
    Line 'watchdog heartbeat' ("{0}s ago -> {1}" -f $age, $(if ($age -lt 15) { 'alive' } else { 'STALE (not running)' }))
} else {
    Line 'watchdog heartbeat' 'none recorded (never ran)'
}

if (Test-Path $log) {
    $stamps = @(Select-String -Path $log -Pattern 'icon: stamped' -ErrorAction SilentlyContinue)
    $loaded = @(Select-String -Path $log -Pattern 'icon: loaded' -ErrorAction SilentlyContinue)
    Line 'shim.log size' ("{0:N0} bytes" -f (Get-Item $log).Length)
    Line 'icon lines in log' ("loaded={0} stamped={1}" -f $loaded.Count, $stamps.Count)
    if ($stamps.Count -eq 0) {
        Line 'verdict' 'no stamp ever ran -> this loader has no icon code, or never launched through it'
    } elseif ($stamps.Count -gt 0) {
        Line 'last stamp' $stamps[-1].Line.Trim()
    }
} else {
    Line 'shim.log' 'MISSING - the shim has never run on this machine'
}

$p = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -eq 'Discord.real.exe' -and $_.CommandLine -notlike '*--multi-instance*' } |
    Select-Object -First 1
if ($p) {
    $injected = [bool]((Get-Process -Id $p.ProcessId).Modules | Where-Object { $_.ModuleName -eq 'phoenix.dll' })
    Line 'phoenix running' ("pid {0} injected={1}" -f $p.ProcessId, $injected)
} else {
    Line 'phoenix running' 'no'
}
