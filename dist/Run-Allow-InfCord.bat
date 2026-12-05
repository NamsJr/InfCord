@echo off
REM language: batch, file: infcord/dist/Run-Allow-InfCord.bat
REM One-click: relaunch the exclusion script elevated (UAC prompt), so Defender
REM stops flagging InfCord.exe. Double-click this file.
powershell -NoProfile -Command "Start-Process powershell -Verb RunAs -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','\"%~dp0Allow-InfCord.ps1\"'"
echo.
echo A UAC prompt should have appeared. Approve it to add the exclusions.
pause
