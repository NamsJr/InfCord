@echo off
REM language: batch, file: infcord/dist/Run-InfCord.bat
REM Starts Phoenix through InfCord with the Sunbird runtime injected.
set "EXE=%LOCALAPPDATA%\InfCord\InfCord.exe"
if not exist "%EXE%" set "EXE=%~dp0InfCord.exe"
"%EXE%"
echo.
pause
