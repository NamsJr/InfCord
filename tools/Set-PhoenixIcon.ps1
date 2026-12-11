# language: PowerShell, file: tools/Set-PhoenixIcon.ps1, target: Windows 10/11
# Manual fallback: put %LOCALAPPDATA%\InfCord\discord.ico on the Phoenix window
# without the installer or the watchdog.
#
# *The icon handle belongs to THIS process. Close the window and the handle dies
#  with it, so the script has to stay open while Phoenix runs - that is exactly
#  the job the --watch watchdog does in the background.*
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File Set-PhoenixIcon.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File Set-PhoenixIcon.ps1 -Ico "C:\path\other.ico"

param(
    [string]$Ico = (Join-Path $env:LOCALAPPDATA 'InfCord\discord.ico'),
    [int]$IntervalSeconds = 2
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path $Ico)) { throw "no icon file at $Ico" }

Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class PhoenixIcon {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr LoadImageW(IntPtr i, string n, uint t, int cx, int cy, uint f);
  const uint WM_GETICON = 0x7F, WM_SETICON = 0x80;

  // Phoenix's window class is Zed::Window; vanilla Discord is Chrome_WidgetWin_1.
  public static IntPtr Find(uint p) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid != p || !IsWindowVisible(h)) return true;
      var c = new StringBuilder(128);
      GetClassNameW(h, c, 128);
      if (!c.ToString().StartsWith("Zed::")) return true;
      found = h; return false;
    }, IntPtr.Zero);
    return found;
  }

  public static IntPtr Big = IntPtr.Zero;
  public static IntPtr Small = IntPtr.Zero;

  public static string Stamp(uint p, string ico) {
    if (Big == IntPtr.Zero) {
      Big = LoadImageW(IntPtr.Zero, ico, 1, 32, 32, 0x10);
      Small = LoadImageW(IntPtr.Zero, ico, 1, 16, 16, 0x10);
      if (Big == IntPtr.Zero) return "could not load " + ico;
    }
    IntPtr w = Find(p);
    if (w == IntPtr.Zero) return "no Zed:: window yet";
    IntPtr before = SendMessage(w, WM_GETICON, new IntPtr(1), IntPtr.Zero);
    if (before == Big) return "already stamped";
    SendMessage(w, WM_SETICON, new IntPtr(1), Big);
    if (Small != IntPtr.Zero) SendMessage(w, WM_SETICON, new IntPtr(0), Small);
    return "stamped hwnd 0x" + w.ToString("X");
  }

  public static string Read(uint p) {
    IntPtr w = Find(p);
    if (w == IntPtr.Zero) return "no Zed:: window";
    return "big=0x" + SendMessage(w, WM_GETICON, new IntPtr(1), IntPtr.Zero).ToString("X")
         + " small=0x" + SendMessage(w, WM_GETICON, new IntPtr(0), IntPtr.Zero).ToString("X");
  }
}
'@

function Get-PhoenixPid {
    $p = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -eq 'Discord.real.exe' -and $_.CommandLine -notlike '*--multi-instance*' } |
        Select-Object -First 1
    if ($p) { return [uint32]$p.ProcessId }
    return 0
}

$big = [IntPtr]::Zero
$small = [IntPtr]::Zero
Write-Host "icon : $Ico"
Write-Host "waiting for a Phoenix window (Ctrl+C to stop, keep this open while Phoenix runs)"

$done = @{}
while ($true) {
    $pidOf = Get-PhoenixPid
    if ($pidOf -eq 0) {
        Start-Sleep -Seconds $IntervalSeconds
        continue
    }
    $hwnd = [PhoenixIcon]::Find($pidOf)
    if ($hwnd -eq [IntPtr]::Zero) {
        Start-Sleep -Seconds $IntervalSeconds
        continue
    }
    $key = ('0x{0:X}' -f $hwnd.ToInt64())
    if (-not $done.ContainsKey($key)) {
        $result = [PhoenixIcon]::Stamp($pidOf, $Ico)
        Write-Host "pid $pidOf -> $result"
        $done[$key] = $true
    }
    Start-Sleep -Seconds $IntervalSeconds
}
