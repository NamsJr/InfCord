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
| `InfCord.exe` | our launcher/injector (built from `loader/`) |
| `phoenix.dll` | the plugin runtime engine (built from Sunbird, EUPL-1.2 — see `NOTICE`) |
| `dist/` | install + run scripts, updater plugin |
| `loader/`, `payload/`, `proxy/` | InfCord's own Rust source |

## How it works

1. `InfCord.exe` finds the **Phoenix** install by its full image path
   (`…\DiscordPhoenix\app\Discord.exe`) and closes only that — a normal
   Discord install (stable/canary/ptb) is never touched.
2. It relaunches Phoenix **suspended** and injects `phoenix.dll` via an **APC on
   the suspended main thread** (`QueueUserAPC(LoadLibraryW)` → `ResumeThread`).
   That ordering is what the runtime's `DllMain` expects, so its hooks install
   before Phoenix's entry point runs.
3. Plugins live in `%LOCALAPPDATA%\DiscordPhoenix\sunbird\plugins\` as `.js`
   and run in the sandboxed `phoenix` runtime.

## Install

Grab **`Install-InfCord.cmd`** from the latest release and double-click it. It
shows only:

```
Checking If Phoenix Is Installed
Patching Phoenix
Adding InfiniteVoid
Starting.
```

If **Discord Phoenix** is not installed, it prints `Installing Phoenix` first and
installs it, then continues. Under the hood it pulls `InfCord.exe` + `phoenix.dll`
from the latest release into `%LOCALAPPDATA%\InfCord`, drops the runtime plugin,
makes a desktop shortcut, and launches Phoenix with the runtime injected. The
window closes itself when it is done.

> The runtime hooks another process, so Defender may flag the class. If it gets
> quarantined, add exclusions for `%LOCALAPPDATA%\InfCord` and
> `%LOCALAPPDATA%\DiscordPhoenix` (this build is compiled locally to reduce the
> false positive).

## Updates

The bundled plugin `dist/plugins/infcord-updater.js` runs at launch, checks the
latest GitHub release, and shows an in-Discord toast when a newer version exists;
clicking it opens the release page. Set `REPO` and `CURRENT` at the top of that
file. Publish by tagging a release and attaching the new binaries.

## Build (from source)

```powershell
# infra: Rust MSVC toolchain + LLVM (clang-cl) for the runtime's C++ hook crate
cargo build --release -p infcord-launcher --offline
# -> target/release/InfCord.exe
```

`phoenix.dll` is a separate build (see `NOTICE` for source).

## License

InfCord's own code: MIT (see `LICENSE`).
Bundled `phoenix.dll`: EUPL-1.2, © the Sunbird authors — see `NOTICE`.
