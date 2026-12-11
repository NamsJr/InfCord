# language: PowerShell, file: infcord/tools/Build-Bundle.ps1
# Builds the single-file InfiniteCord installer.
#
#   .\Build-Bundle.ps1                                  -> dist\InfiniteCord-Setup.exe
#   .\Build-Bundle.ps1 -Extra .\a.js,.\b.js -Out C:\x\InfiniteCord.exe
#
# Every payload is gzip'd and embedded with csc /resource; installer\Bundle.cs
# decompresses it into %TEMP% and runs the six stages from there. `-Extra` embeds
# additional files verbatim (the worker picks up files it finds beside itself),
# which is how a local build gets extra plugins without this script knowing
# their names.
[CmdletBinding()]
param(
    [string[]]$Extra = @(),
    [string]$Out
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression

$root   = Split-Path -Parent $PSScriptRoot          # infcord\
$dist   = Join-Path $root 'dist'
$src    = Join-Path $root 'installer\Bundle.cs'
$csc    = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$work   = Join-Path $root 'build\bundle'
$res    = Join-Path $work 'res'

if (-not (Test-Path $csc)) { throw "csc not found at $csc" }
if (-not (Test-Path $src)) { throw "Bundle.cs not found at $src" }
if (-not $Out) { $Out = Join-Path $dist 'InfiniteCord-Setup.exe' }

$outDir = Split-Path -Parent $Out
if ($outDir -and -not (Test-Path $outDir)) { New-Item -ItemType Directory -Force -Path $outDir | Out-Null }

if (Test-Path $work) { Remove-Item $work -Recurse -Force }
New-Item -ItemType Directory -Force -Path $res | Out-Null

# name -> source path. Order is irrelevant; Bundle.cs resolves by resource name.
$payload = [ordered]@{
    'Install-InfCord.ps1' = Join-Path $dist 'Install-InfCord.ps1'
    'InfCord.exe'         = Join-Path $dist 'InfCord.exe'
    'phoenix.dll'         = Join-Path $dist 'phoenix.dll'
    'manifest.json'       = Join-Path $dist 'manifest.json'
    'discord.ico'         = Join-Path $dist 'discord.ico'
}
foreach ($file in $Extra) {
    if (-not (Test-Path $file)) { throw "extra payload missing: $file" }
    $payload[(Split-Path -Leaf $file)] = (Resolve-Path -LiteralPath $file).Path
}

function Compress-To([string]$in, [string]$out) {
    $srcStream = [IO.File]::OpenRead($in)
    try {
        $dstStream = [IO.File]::Create($out)
        try {
            $gz = New-Object System.IO.Compression.GZipStream($dstStream, [System.IO.Compression.CompressionMode]::Compress)
            try { $srcStream.CopyTo($gz) } finally { $gz.Dispose() }
        } finally { $dstStream.Dispose() }
    } finally { $srcStream.Dispose() }
}

$resources = @()
foreach ($name in $payload.Keys) {
    $in = $payload[$name]
    if (-not (Test-Path $in)) { throw "payload missing: $in" }
    $gz = Join-Path $res "$name.gz"
    Compress-To $in $gz
    Write-Host ("  {0,-20} {1,10:N0} -> {2,10:N0}" -f $name, (Get-Item $in).Length, (Get-Item $gz).Length)
    $resources += ('/resource:"{0}",{1}.gz' -f $gz, $name)
}

$args = @(
    '/nologo'
    '/target:exe'
    '/platform:anycpu'
    '/optimize+'
    '/debug-'
    "/win32icon:$dist\discord.ico"
    "/out:$Out"
) + $resources + @($src)

Write-Host "compiling bundle ..."
& $csc @args
if ($LASTEXITCODE -ne 0) { throw "csc failed ($LASTEXITCODE)" }
if (-not (Test-Path $Out)) { throw "no output at $Out" }

$fi = Get-Item $Out
Write-Host ""
Write-Host ("built : {0}" -f $Out)
Write-Host ("size  : {0:N0} bytes" -f $fi.Length)
Write-Host ("sha256: {0}" -f (Get-FileHash $Out -Algorithm SHA256).Hash.ToLower())
