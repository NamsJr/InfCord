@echo off
REM language: batch, file: infcord/dist/Install-InfCord.cmd
REM One-click installer bootstrap. Pulls Install-InfCord.ps1 from the GitHub repo
REM and runs it; the installer then downloads InfCord.exe + phoenix.dll from the
REM latest release. Safe to double-click; no admin needed for the install itself.
setlocal
set "REPO=NamsJr/InfCord"
set "URL=https://raw.githubusercontent.com/%REPO%/main/dist/Install-InfCord.ps1"

echo Installing InfCord from GitHub (%REPO%) ...
echo.
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$ProgressPreference='SilentlyContinue'; [Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12; $s=Invoke-RestMethod -Uri '%URL%' -Headers @{'User-Agent'='InfCord-Installer'}; & ([ScriptBlock]::Create($s))"
echo.
pause
