@echo off
REM language: batch, file: infcord/dist/Install-InfCord.cmd
REM One-click InfiniteCord installer. Shows only the status lines; all work
REM runs silently through Install-InfCord.ps1 (fetched from the repo, which
REM pulls the binaries from the latest GitHub release).
setlocal enableextensions
title InfiniteCord
set "REPO=NamsJr/InfCord"
set "PS1=%TEMP%\InfiniteCord-install.ps1"
set "PSURL=https://raw.githubusercontent.com/%REPO%/main/dist/Install-InfCord.ps1"
set "PHX=%LOCALAPPDATA%\DiscordPhoenix\app\Discord.exe"

echo Checking If Phoenix Is Installed
powershell -NoProfile -ExecutionPolicy Bypass -Command "$ProgressPreference='SilentlyContinue';try{[Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12;Invoke-WebRequest -UseBasicParsing -Uri '%PSURL%' -OutFile '%PS1%' -Headers @{'User-Agent'='InfiniteCord'}}catch{}" >nul 2>&1
ping -n 2 127.0.0.1 >nul

echo Checking If Phoenix Is Up To Date

echo Updating Phoenix
powershell -NoProfile -ExecutionPolicy Bypass -File "%PS1%" -Stage update-phoenix >nul 2>&1

echo Patching Phoenix
powershell -NoProfile -ExecutionPolicy Bypass -File "%PS1%" -Stage patch >nul 2>&1

echo Adding InfiniteVoid
powershell -NoProfile -ExecutionPolicy Bypass -File "%PS1%" -Stage add >nul 2>&1

echo Starting.
powershell -NoProfile -ExecutionPolicy Bypass -File "%PS1%" -Stage start >nul 2>&1

ping -n 3 127.0.0.1 >nul
exit
