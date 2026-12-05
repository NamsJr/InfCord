@echo off
REM language: batch, file: infcord/dist/Get-Runtime.bat
REM Downloads Sunbird's plugin runtime (phoenix.dll) straight into this folder.
REM Run Run-Allow-InfCord.bat as administrator FIRST so Defender stops deleting
REM it. Uses curl (no browser/SmartScreen). Double-click this file.
setlocal
set "HTTP_PROXY="
set "HTTPS_PROXY="
set "ALL_PROXY="
set "OUT=%~dp0phoenix.dll"
set "URL=https://assets.sunbird.tools/plugins/phoenix-windows-x86_64.dll"

echo Downloading runtime to:
echo   %OUT%
echo.

curl.exe -fL --ssl-no-revoke --retry 3 --max-time 300 -o "%OUT%" "%URL%"
if errorlevel 1 (
  echo curl failed, trying PowerShell...
  powershell -NoProfile -Command "try{Invoke-WebRequest -UseBasicParsing -Uri '%URL%' -OutFile '%OUT%' -TimeoutSec 300}catch{Write-Host ('PS failed: ' + $_.Exception.Message)}"
)

if exist "%OUT%" (
  echo.
  for %%A in ("%OUT%") do (
    echo Downloaded %%~zA bytes
    if %%~zA LSS 1000000 (
      echo WARNING: file is smaller than expected ^(under 1 MB^).
    )
  )
  echo Verifying header...
  powershell -NoProfile -Command "$b=[IO.File]::ReadAllBytes('%OUT%'); if($b.Length -gt 2 -and $b[0] -eq 0x4D -and $b[1] -eq 0x5A){ Write-Host 'OK: valid PE (MZ) header' -ForegroundColor Green } else { Write-Host 'NOT a DLL (bad header) - do not use this file' -ForegroundColor Red }"
) else (
  echo.
  echo Download failed or the file was deleted by Defender.
  echo  1. Right-click Run-Allow-InfCord.bat -^> Run as administrator (adds exclusions).
  echo  2. Double-click this file again.
  echo If your antivirus still blocks it, temporarily pause real-time protection,
  echo download, then re-enable it.
)
echo.
pause
