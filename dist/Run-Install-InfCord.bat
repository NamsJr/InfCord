@echo off
REM language: batch, file: infcord/dist/Run-Install-InfCord.bat
REM One-click installer: copies InfCord.exe + phoenix.dll into %LOCALAPPDATA%\InfCord.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install-InfCord.ps1"
echo.
pause
