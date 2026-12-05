# language: PowerShell, file: infcord/dist/Allow-InfCord.ps1
# Adds Windows Defender exclusions for the InfCord install, the dist folder,
# the Phoenix app, and the Sunbird runtime home — then clears the
# Mark-of-the-Web on our artifacts. Run elevated (Administrator).
#   Right-click > Run with PowerShell (as Administrator), or:
#   powershell -ExecutionPolicy Bypass -File .\Allow-InfCord.ps1
$ErrorActionPreference = 'Stop'

function Assert-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $p  = New-Object Security.Principal.WindowsPrincipal($id)
    if (-not $p.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw "Run this in an elevated (Administrator) PowerShell."
    }
}

Assert-Admin

$paths = @(
    "C:\Users\ruben\Documents\Default Project\infcord\dist",
    "C:\Users\ruben\Documents\Default Project\infcord",
    "$env:LOCALAPPDATA\InfCord",
    "$env:LOCALAPPDATA\DiscordPhoenix\app",
    "$env:LOCALAPPDATA\DiscordPhoenix\sunbird",
    "$env:USERPROFILE\Downloads",
    "$env:TEMP"
) | Where-Object { Test-Path $_ }

Write-Host "Adding Defender exclusions:" -ForegroundColor Cyan
foreach ($p in $paths) {
    try {
        Add-MpPreference -ExclusionPath $p -ErrorAction Stop
        Write-Host "  + $p"
    } catch {
        Write-Host "  ! $p  ($($_.Exception.Message))" -ForegroundColor Yellow
    }
}

# Process-level exclusions so the launcher and the injected runtime are not scanned on launch.
foreach ($proc in @('InfCord.exe','Discord.exe')) {
    try { Add-MpPreference -ExclusionProcess $proc -ErrorAction Stop; Write-Host "  + process $proc" } catch {}
}

# Clear Mark-of-the-Web on our artifacts (launcher, runtime, scripts).
Write-Host "Unblocking artifacts:" -ForegroundColor Cyan
foreach ($dir in @("C:\Users\ruben\Documents\Default Project\infcord\dist", "$env:LOCALAPPDATA\InfCord")) {
    Get-ChildItem $dir -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
        Unblock-File $_.FullName -ErrorAction SilentlyContinue
        Write-Host "  + $($_.Name)"
    }
}

Write-Host "`nDone. If Defender already removed a file, open Windows Security >" -ForegroundColor Green
Write-Host "Protection history and choose Restore, then re-run the installer."
