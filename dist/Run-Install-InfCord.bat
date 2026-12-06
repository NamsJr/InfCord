@echo off
REM language: batch, file: infcord/dist/Run-Install-InfCord.bat
REM One-click installer: pulls InfCord.exe + phoenix.dll from the GitHub release.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install-InfCord.ps1"
echo.
pause
