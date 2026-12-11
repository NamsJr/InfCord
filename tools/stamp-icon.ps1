# language: PowerShell, file: tools/stamp-icon.ps1, target: Windows 10/11 + .NET 4.x
# Regenerates discord.ico from the installed client, then makes every shipped
# binary carry it. Run after any rebuild of InfCord.exe.
#
# *Two paths on purpose: the Rust loader has no .rc step, so its icon is injected
#  post-build with iconcopy; the C# tools are compiled with /win32icon so their
#  icon group is correct from the start. Both end up with one RT_GROUP_ICON.*

$ErrorActionPreference = 'Stop'

$base    = Split-Path -Parent $PSScriptRoot
$real    = Join-Path $env:LOCALAPPDATA 'DiscordPhoenix\app\Discord.real.exe'
$app     = Join-Path $env:LOCALAPPDATA 'DiscordPhoenix\app'
$inst    = Join-Path $env:LOCALAPPDATA 'InfCord'
$csc     = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$ico     = Join-Path $base 'dist\discord.ico'
$copy    = Join-Path $PSScriptRoot 'iconcopy.exe'
$dump    = Join-Path $PSScriptRoot 'icodump.exe'
$downloads = Join-Path $env:USERPROFILE 'Downloads'
$pkg     = Join-Path ([Environment]::GetFolderPath('Desktop')) 'InfiniteCord Installer'

function Build-Tool($source, $target, [string[]]$extra) {
    $argv = @('/nologo', '/target:exe', '/platform:anycpu', '/optimize+')
    if (Test-Path $ico) { $argv += "/win32icon:$ico" }
    $argv += $extra
    $argv += "/out:$target", $source
    & $csc @argv | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "build failed: $source" }
}

if (-not (Test-Path $real)) { throw "no icon source: $real" }
if (-not (Test-Path $dump)) { Build-Tool (Join-Path $PSScriptRoot 'icodump.cs') $dump @() }
if (-not (Test-Path $copy)) { Build-Tool (Join-Path $PSScriptRoot 'iconcopy.cs') $copy @() }

# One icon file both binaries and shortcuts can point at.
& $dump $real $ico
Copy-Item $ico (Join-Path $inst 'discord.ico') -Force -ErrorAction SilentlyContinue
Copy-Item $ico (Join-Path $app 'discord.ico')  -Force -ErrorAction SilentlyContinue

# C# entries: icon baked in at compile time.
Build-Tool (Join-Path $base 'installer\Program.cs') (Join-Path $base 'dist\Install-InfCord.exe') @()
Build-Tool (Join-Path $PSScriptRoot 'AddSunbirdPlugin.cs') (Join-Path $PSScriptRoot 'Add-SunbirdPlugin.exe') @('/r:System.Web.Extensions.dll')

# Rust loader: inject the group after the build.
$loader = Join-Path $base 'target\release\InfCord.exe'
$targets = @(
    (Join-Path $base 'dist\InfCord.exe'),
    $loader,
    (Join-Path $inst 'InfCord.exe'),
    (Join-Path $app 'Discord.exe')
)
foreach ($t in $targets) {
    if (-not (Test-Path $t)) { continue }
    $tmp = "$t.icon"
    Copy-Item $t $tmp -Force
    & $copy $real $tmp | Out-Null
    if ($LASTEXITCODE -ne 0) { Remove-Item $tmp -Force -EA SilentlyContinue; Write-Host "stamp failed $t"; continue }
    try { Move-Item $tmp $t -Force }
    catch {
        $old = "$t.old"
        Remove-Item $old -Force -EA SilentlyContinue
        Move-Item $t $old -Force
        Move-Item $tmp $t -Force
    }
    Write-Host ("stamped {0}" -f $t)
}

# Copies the operator keeps: Downloads and the Desktop package.
Copy-Item $loader (Join-Path $downloads 'InfCord 0.1.2.exe') -Force -ErrorAction SilentlyContinue
Copy-Item (Join-Path $base 'dist\Install-InfCord.exe') (Join-Path $downloads 'Install-InfCord.exe') -Force -ErrorAction SilentlyContinue
if (Test-Path $pkg) {
    Copy-Item $loader (Join-Path $pkg 'InfCord.exe') -Force -ErrorAction SilentlyContinue
    Copy-Item (Join-Path $base 'dist\Install-InfCord.exe') (Join-Path $pkg 'Install-InfCord.exe') -Force -ErrorAction SilentlyContinue
    Copy-Item $ico (Join-Path $pkg 'discord.ico') -Force -ErrorAction SilentlyContinue
}

# Shell caches the icon per path.
try { & "$env:WINDIR\System32\ie4uinit.exe" -show } catch {}
