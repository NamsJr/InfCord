<#!
    Import-DiscordSession.ps1
    Pulls the logged-in Discord *user token* out of the normal (Electron) Discord
    client and installs it into Phoenix / RustCord's Windows Credential Manager
    slots so the new client opens already logged in. Discord user settings are
    server-synced, so they follow automatically once the token is in place.

    Mechanism
      - RustCord keeps its auth token as a plain UTF-16 string in Credential Manager
        under three targets:
             <id>:token.com.discord.libdiscord.storage
             multi:<id>:token.com.discord.libdiscord.storage
             discord-token:<id>.RustCord
      - The Electron client keeps the same kind of token in its renderer. We read it
        through the DevTools protocol (CDP): briefly relaunch stable Discord with
        --remote-debugging-port, Runtime.evaluate localStorage['token'], then put it
        back the way it was.
      - A standard Discord user token is a bearer token; any client accepts it.

    Safety
      - Skips silently if RustCord is already credentialed (unless -Force).
      - Backs up any existing credentials to a .bak file before overwriting.
      - Never deletes the old Discord's data; only reads its token.
      - If Discord wasn't running, the debug instance is closed and not relaunched.

    Usage
      powershell -ExecutionPolicy Bypass -File Import-DiscordSession.ps1
      powershell ... -Force        # re-import even if RustCord already has a token
      powershell ... -DryRun       # extract + validate only, do not write creds
#>
[CmdletBinding()]
param(
    [switch]$Force,
    [switch]$DryRun,
    [int]$Port = 9333
)

$ErrorActionPreference = 'Stop'
function Info($m){ Write-Host "  $m" -ForegroundColor DarkGray }
function Ok($m){ Write-Host "  + $m" -ForegroundColor Green }
function Warn($m){ Write-Host "  ! $m" -ForegroundColor Yellow }

# ---------------------------------------------------------------------------
# Windows interop: Credential Manager read/write + process helpers
# ---------------------------------------------------------------------------
if (-not ('ICred' -as [type])) {
Add-Type -Language CSharp -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class ICred {
    [DllImport("advapi32.dll", SetLastError=true, CharSet=CharSet.Unicode)]
    public static extern bool CredReadW(string target, int type, int flags, out IntPtr credential);
    [DllImport("advapi32.dll", SetLastError=true, CharSet=CharSet.Unicode)]
    public static extern bool CredWriteW(ref CREDENTIAL credential, int flags);
    [DllImport("advapi32.dll", SetLastError=true)]
    public static extern bool CredDeleteW(string target, int type, int flags);
    [DllImport("advapi32.dll")] public static extern void CredFree(IntPtr buf);

    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    public struct CREDENTIAL {
        public int Flags;
        public int Type;
        public IntPtr TargetName;
        public IntPtr Comment;
        public long LastWritten;
        public int CredentialBlobSize;
        public IntPtr CredentialBlob;
        public int Persist;
        public int AttributeCount;
        public IntPtr Attributes;
        public IntPtr TargetAlias;
        public IntPtr UserName;
    }
    const int GENERIC = 1;
    const int PERSIST_LOCAL = 2;
    const int PERSIST_ENTERPRISE = 3;

    // Returns the UTF-16 token string, or null.
    public static string ReadToken(string target) {
        IntPtr p;
        if (!CredReadW(target, GENERIC, 0, out p)) return null;
        try {
            CREDENTIAL c = (CREDENTIAL)Marshal.PtrToStructure(p, typeof(CREDENTIAL));
            if (c.CredentialBlobSize <= 0) return "";
            byte[] b = new byte[c.CredentialBlobSize];
            Marshal.Copy(c.CredentialBlob, b, 0, b.Length);
            return System.Text.Encoding.Unicode.GetString(b).TrimEnd('\0');
        } finally { CredFree(p); }
    }

    public static bool WriteToken(string target, string userName, string token, bool enterprise) {
        byte[] blob = System.Text.Encoding.Unicode.GetBytes(token);
        IntPtr blobPtr = Marshal.AllocHGlobal(blob.Length);
        Marshal.Copy(blob, 0, blobPtr, blob.Length);
        IntPtr tPtr = Marshal.StringToHGlobalUni(target);
        IntPtr uPtr = Marshal.StringToHGlobalUni(userName);
        try {
            CREDENTIAL c = new CREDENTIAL();
            c.Type = GENERIC;
            c.TargetName = tPtr;
            c.CredentialBlob = blobPtr;
            c.CredentialBlobSize = blob.Length;
            c.Persist = enterprise ? PERSIST_ENTERPRISE : PERSIST_LOCAL;
            c.UserName = uPtr;
            return CredWriteW(ref c, 0);
        } finally {
            Marshal.FreeHGlobal(blobPtr); Marshal.FreeHGlobal(tPtr); Marshal.FreeHGlobal(uPtr);
        }
    }
}
'@
}

$stableRoot = Join-Path $env:LOCALAPPDATA 'Discord'
$rustRoot   = Join-Path $env:LOCALAPPDATA 'DiscordPhoenix'
$accountsJson = Join-Path $rustRoot 'accounts.json'

# ---------------------------------------------------------------------------
# 0. Already logged in to RustCord? (a credential exists)
# ---------------------------------------------------------------------------
$probeTargets = @()
if (Test-Path $accountsJson) {
    try {
        $ids = @((Get-Content $accountsJson -Raw | ConvertFrom-Json) | ForEach-Object { $_.id })
        foreach ($id in $ids) {
            $probeTargets += "discord-token:$id.RustCord"
        }
    } catch {}
}
$already = $false
foreach ($t in $probeTargets) {
    $v = [ICred]::ReadToken($t)
    if ($v) { $already = $true; break }
}
if ($already -and -not $Force) {
    Ok "RustCord already has a credential - nothing to import (use -Force to overwrite)."
    exit 0
}

# ---------------------------------------------------------------------------
# 1. Locate stable Discord (Electron) executable
# ---------------------------------------------------------------------------
$exe = $null
if (Test-Path $stableRoot) {
    $exe = Get-ChildItem $stableRoot -Directory -Filter 'app-*' |
        Sort-Object { [version]($_.Name -replace '^app-','') } -ErrorAction SilentlyContinue |
        Select-Object -Last 1 |
        ForEach-Object { Join-Path $_.FullName 'Discord.exe' }
    if ($exe -and -not (Test-Path $exe)) { $exe = $null }
}
if (-not $exe) { Warn "normal Discord (Electron) not found under $stableRoot"; exit 1 }
Info "stable Discord: $exe"

$stableProcs = @(Get-Process Discord -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and ($_.Path -like "$stableRoot\app-*") })
$wasRunning = $stableProcs.Count -gt 0

# ---------------------------------------------------------------------------
# 2. Restart stable Discord with remote debugging so we can read the token
# ---------------------------------------------------------------------------
if ($wasRunning) {
    Info "closing $($stableProcs.Count) running Discord (stable) process(es) to relaunch with debug port..."
    $stableProcs | ForEach-Object { try { Stop-Process -Id $_.Id -Force } catch {} }
    Start-Sleep -Milliseconds 1500
}

Info "launching Discord with --remote-debugging-port=$Port ..."
$debugArgs = @("--remote-debugging-port=$Port")
$proc = Start-Process -FilePath $exe -ArgumentList $debugArgs -PassThru

$token = $null
$deadline = (Get-Date).AddSeconds(40)
$pageWs = $null
while ((Get-Date) -lt $deadline -and -not $token) {
    Start-Sleep -Milliseconds 800
    try {
        $targets = Invoke-RestMethod "http://127.0.0.1:$Port/json" -TimeoutSec 3
    } catch { continue }
    $page = $targets | Where-Object { $_.type -eq 'page' -and $_.url -match 'discord\.com' } | Select-Object -First 1
    if (-not $page) { $page = $targets | Where-Object { $_.type -eq 'page' } | Select-Object -First 1 }
    if (-not $page -or -not $page.webSocketDebuggerUrl) { continue }
    $pageWs = $page.webSocketDebuggerUrl
    try {
        $ws = New-Object System.Net.WebSockets.ClientWebSocket
        $ct = [Threading.CancellationToken]::None
        $ws.ConnectAsync([Uri]$pageWs, $ct).Wait(4000) | Out-Null
        if ($ws.State -ne [System.Net.WebSockets.WebSocketState]::Open) { continue }
        $expr = "JSON.stringify({token:localStorage.getItem('token'),u:localStorage.getItem('token')?localStorage.getItem('token').split('.')[0]:null})"
        $payload = @{ id=1; method='Runtime.evaluate'; params=@{ expression=$expr; returnByValue=$true } } |
            ConvertTo-Json -Depth 6 -Compress
        $bytes = [Text.Encoding]::UTF8.GetBytes($payload)
        $seg = New-Object System.ArraySegment[byte] -ArgumentList @(,$bytes)
        $ws.SendAsync($seg, [System.Net.WebSockets.WebSocketMessageType]::Text, $true, $ct).Wait(4000) | Out-Null
        $buf = New-Object byte[] 65536
        $rs = New-Object System.ArraySegment[byte] -ArgumentList @(,$buf)
        $ms = New-Object System.IO.MemoryStream
        do {
            $r = $ws.ReceiveAsync($rs, $ct).Result
            $ms.Write($buf, 0, $r.Count)
        } while (-not $r.EndOfMessage -and $r.Count -gt 0)
        $resp = [Text.Encoding]::UTF8.GetString($ms.ToArray())
        $obj = $resp | ConvertFrom-Json
        $val = $obj.result.result.value
        if ($val) {
            $parsed = $val | ConvertFrom-Json
            if ($parsed.token -and $parsed.token -match '^[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$') {
                $token = $parsed.token
            }
        }
        $ws.Dispose()
    } catch { }
}

# put stable Discord back the way we found it
Info "restoring Discord (stable)..."
Get-Process Discord -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and ($_.Path -like "$stableRoot\app-*") } |
    ForEach-Object { try { Stop-Process -Id $_.Id -Force } catch {} }
Start-Sleep -Milliseconds 1200
if ($wasRunning) { Start-Process -FilePath $exe | Out-Null; Info "Discord relaunched normally" }

if (-not $token) { Warn "could not read a token from Discord (not logged in, or CDP blocked)"; exit 1 }
Ok ("token captured ({0} chars)" -f $token.Length)

# ---------------------------------------------------------------------------
# 3. Validate the token + fetch account identity
# ---------------------------------------------------------------------------
$userId = $null
try { $userId = [Text.Encoding]::ASCII.GetString([Convert]::FromBase64String(($token.Split('.')[0] + '==').Substring(0, [Math]::Ceiling($token.Split('.')[0].Length/4)*4))) } catch {}
$me = $null
try {
    $h = @{ Authorization = $token; 'User-Agent' = 'Mozilla/5.0' }
    $me = Invoke-RestMethod 'https://discord.com/api/v9/users/@me' -Headers $h -TimeoutSec 10
} catch {
    Warn "token did not authenticate against discord.com ($($_.Exception.Message))"
    exit 1
}
if (-not $userId) { $userId = $me.id }
Ok ("authenticated as {0} ({1})" -f $me.username, $userId)

if ($DryRun) {
    Ok "dry run - token is valid; not writing credentials."
    exit 0
}

# ---------------------------------------------------------------------------
# 4. Backup existing RustCord credentials, then write the new token
# ---------------------------------------------------------------------------
$targets = @(
    @{ T = "$userId`:token.com.discord.libdiscord.storage"; U = "$userId`:token"; E = $false },
    @{ T = "multi:$userId`:token.com.discord.libdiscord.storage"; U = "multi:$userId`:token"; E = $false },
    @{ T = "discord-token:$userId.RustCord"; U = "discord-token:$userId"; E = $true }
)
$backup = Join-Path $PSScriptRoot 'rustcord-creds.bak.json'
$dump = @{}
foreach ($x in $targets) {
    $old = [ICred]::ReadToken($x.T)
    if ($old) { $dump[$x.T] = $old }
}
if ($dump.Count) { $dump | ConvertTo-Json | Set-Content $backup -Encoding UTF8; Info "backed up existing creds -> $backup" }

$written = 0
foreach ($x in $targets) {
    if ([ICred]::WriteToken($x.T, $x.U, $token, $x.E)) { $written++ }
    else { Warn "CredWrite failed for $($x.T) (err $([Runtime.InteropServices.Marshal]::GetLastWin32Error()))" }
}
Ok "wrote $written/3 credentials"

# ---------------------------------------------------------------------------
# 5. Account stub so RustCord shows the right profile before it re-fetches
# ---------------------------------------------------------------------------
$acct = @(@{
    id = "$userId"
    username = $me.username
    discriminator = $me.discriminator
    global_name = $me.global_name
    avatar = $me.avatar
})
$acct | ConvertTo-Json -Depth 5 | Set-Content $accountsJson -Encoding UTF8
Ok "wrote accounts.json"

Write-Host ""
Ok "Done. Launch InfiniteCord / Phoenix - it should open already logged in as $($me.username)."
Info "server-side settings (theme, notifications, privacy, most UI prefs) sync automatically on connect."
