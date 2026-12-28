# InfCord

A Vencord-style mod loader for **Discord Phoenix** (the native Rust/GPUI client).
InfCord is a native launcher + injector that loads a TypeScript plugin runtime
into Phoenix and mounts plugin settings **inside User Settings**.

> Not a fork of Vencord. Phoenix is a native client, so this hooks compiled
> functions by byte signature and runs plugins in a sandboxed QuickJS runtime
> against a `phoenix` API — same idea, different engine.

## What's in the box

| piece | what it is |
|---|---|
| `InfiniteCord-Setup.exe` | the whole installer in one file (release asset) |
| `InfCord.exe` | our launcher/injector (built from `loader/`) |
| `phoenix.dll` | the plugin runtime engine (built from Sunbird, EUPL-1.2 — see `NOTICE`) |
| `dist/` | install + run scripts, worker, build helpers |
| `loader/`, `payload/`, `proxy/` | InfCord's own Rust source |

## How it works

1. `InfCord.exe` finds the **Phoenix** install by its full image path
   (`%LOCALAPPDATA%\DiscordPhoenix\app\Discord.exe`) and closes only that — a
   normal Discord install (stable/canary/ptb) is never touched.
2. It relaunches Phoenix **suspended** and injects `phoenix.dll` via an **APC on
   the suspended main thread** (`QueueUserAPC(LoadLibraryW)` -> `ResumeThread`).
   That ordering is what the runtime's `DllMain` expects, so its hooks install
   before Phoenix's entry point runs.
3. Plugins live in `%LOCALAPPDATA%\DiscordPhoenix\sunbird\plugins\` as `.js`
   and run in the sandboxed `phoenix` runtime.

### Permanent patch

`app\Discord.exe` is replaced by the InfCord shim and the real client is kept
beside it as `Discord.real.exe`. Every launch path — desktop, Start menu, the
Phoenix updater, a hand-typed path — goes through the shim, which syncs the
loader, injects, then resumes the client. A Phoenix update that restores the
vanilla binary is detected on the next launch and re-shimmed, so the patch is
never stripped. A watchdog (`InfCord.exe --watch`) re-applies it within a second
and keeps the taskbar/shortcut icon on the Phoenix mark.

## Install

Download **`InfiniteCord-Setup.exe`** from the latest release and run it. It is a
single file: the worker script, launcher, loader, manifest and icon are embedded
inside, so nothing else needs to be beside it and nothing is fetched from this
repo. It prints only:

```
Checking If Phoenix Is Installed
Checking If Phoenix Is Up To Date
Updating Phoenix
Patching Phoenix
Adding InfiniteVoid
Starting.
```

On a machine with no **Discord Phoenix** it fetches the Phoenix setup from the
`runtime` prerelease, installs it, then continues. It then drops `InfCord.exe`,
`phoenix.dll`, the manifest and `discord.ico` into `%LOCALAPPDATA%\InfCord`,
applies the shim, makes a desktop shortcut, registers the logon self-heal and
watchdog, and launches Phoenix with the runtime injected. No admin required.

> The runtime hooks another process, so Defender may flag the class. If it gets
> quarantined, add exclusions for `%LOCALAPPDATA%\InfCord` and
> `%LOCALAPPDATA%\DiscordPhoenix` (this build is compiled locally to reduce the
> false positive).

Install log: `%TEMP%\InfiniteCord-install.log`.

## Updates

The shim updates the loader itself before Phoenix starts: it reads `manifest.json`
for a build-pinned loader and otherwise tracks the official Sunbird loader from
`assets.sunbird.tools/version.json`. There is no in-Discord update notice and no
updater plugin — re-running `InfiniteCord-Setup.exe` refreshes the launcher and
the shim.

## Debug logs

The launcher/shim captures the injected runtime's stdout+stderr — the full
Sunbird log stream, including Rust panic messages — into `runtime.log`, and
mirrors its own lines into `shim.log`, inside a debug folder. Folder resolution
order:

1. `INFCORD_DEBUG_DIR` environment variable
2. first non-empty line of `%LOCALAPPDATA%\InfCord\debug-dir.txt`
3. `%LOCALAPPDATA%\InfCord\logs` (default)

The sync stage's console output goes to `install-sync.log` in the same folder.
No folder has to pre-exist; it is created on first launch.

## Build the installer

```powershell
# rebuilds dist\InfiniteCord-Setup.exe from dist\ + installer\Bundle.cs
powershell -ExecutionPolicy Bypass -File tools\Build-Bundle.ps1
```

## Build (from source)

```powershell
# infra: Rust MSVC toolchain + LLVM (clang-cl) for the runtime's C++ hook crate
cargo build --release -p infcord-launcher --offline
# -> target/release/InfCord.exe
```

`phoenix.dll` is a separate build (see `NOTICE` for source).

## License

InfCord's own code: MIT (see `LICENSE`).
Bundled `phoenix.dll`: EUPL-1.2, (c) the Sunbird authors — see `NOTICE`.
