// language: Rust, file: loader/src/main.rs
// InfCord launcher, shim, and watchdog in one binary.
//
// Roles:
//   1) Launcher (normal run): closes running *Phoenix* (matched by full image
//      path, so a normal Discord install is never touched), starts Phoenix
//      suspended, and injects the payload DLL via an APC on the suspended
//      main thread.
//   2) Shim: when this exe is copied to ...\DiscordPhoenix\app\Discord.exe and
//      the real binary sits beside it as Discord.real.exe, every launch of
//      Phoenix goes through here. Before injecting it re-syncs the Sunbird
//      loader for the installed Phoenix build (checksum-gated), then starts
//      Discord.real.exe suspended, injects, and resumes.
//   3) Watchdog (`--watch`, started at logon): every 45s it re-applies the
//      shim if a Phoenix update restored the vanilla Discord.exe, so the next
//      launch is patched again.
//
//   InfCord                       -> close running Phoenix, launch+inject
//   InfCord [target] [dll]        -> explicit paths
//   InfCord --no-kill             -> do not close a running Phoenix
//   InfCord --pid <N> [dll]       -> inject into an already-running process
//   InfCord --watch               -> watchdog loop (used by the logon entry)
//   InfCord --sync                -> run the loader sync stage and exit
#![allow(non_snake_case, non_camel_case_types)]
#![windows_subsystem = "windows"]

use std::ffi::{c_void, OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type HANDLE = *mut c_void;

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    lpReserved: *mut u16,
    lpDesktop: *mut u16,
    lpTitle: *mut u16,
    dwX: u32, dwY: u32, dwXSize: u32, dwYSize: u32,
    dwXCountChars: u32, dwYCountChars: u32, dwFillAttribute: u32, dwFlags: u32,
    wShowWindow: u16, cbReserved2: u16,
    lpReserved2: *mut u8,
    hStdInput: HANDLE, hStdOutput: HANDLE, hStdError: HANDLE,
}

#[repr(C)]
struct ProcessInformation {
    hProcess: HANDLE,
    hThread: HANDLE,
    dwProcessId: u32,
    dwThreadId: u32,
}

#[repr(C)]
struct ProcessEntry32W {
    dwSize: u32,
    cntUsage: u32,
    th32ProcessID: u32,
    th32DefaultHeapID: usize,
    th32ModuleID: u32,
    cntThreads: u32,
    th32ParentProcessID: u32,
    pcPriClassBase: i32,
    dwFlags: u32,
    szExeFile: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateProcessW(app: *const u16, cmd: *mut u16, pa: *mut c_void, ta: *mut c_void,
        inherit: i32, flags: u32, env: *mut c_void, cwd: *const u16,
        si: *mut StartupInfoW, pi: *mut ProcessInformation) -> i32;
    fn ResumeThread(h: HANDLE) -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
    fn VirtualAllocEx(h: HANDLE, addr: *mut c_void, size: usize, ty: u32, protect: u32) -> *mut c_void;
    fn WriteProcessMemory(h: HANDLE, addr: *mut c_void, buf: *const c_void, size: usize, written: *mut usize) -> i32;
    fn CreateRemoteThread(h: HANDLE, sa: *mut c_void, stack: usize,
        start: extern "system" fn(*mut c_void) -> u32, param: *mut c_void, flags: u32, id: *mut u32) -> HANDLE;
    fn QueueUserAPC(pfn: *mut c_void, thread: HANDLE, data: usize) -> u32;
    fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    fn CloseHandle(h: HANDLE) -> i32;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    fn Process32FirstW(snap: HANDLE, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snap: HANDLE, entry: *mut ProcessEntry32W) -> i32;
    fn QueryFullProcessImageNameW(process: HANDLE, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    fn TerminateProcess(process: HANDLE, code: u32) -> i32;
}

const CREATE_SUSPENDED: u32 = 0x0000_0004;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const PROCESS_TERMINATE: u32 = 0x0001;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const MEM_COMMIT_RESERVE: u32 = 0x3000;
const PAGE_READWRITE: u32 = 0x04;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// A real Phoenix client is hundreds of MB; the shim is ~150 KB.
const REAL_MIN_BYTES: u64 = 10 * 1024 * 1024;
// Re-check the loader at most this often unless the client binary changed.
const SYNC_MAX_AGE_SECS: u64 = 6 * 60 * 60;
// The sync helper is PowerShell; never stall a launch longer than this.
const SYNC_TIMEOUT: Duration = Duration::from_secs(30);
const WATCH_INTERVAL: Duration = Duration::from_secs(45);

fn wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}
fn wide(s: &str) -> Vec<u16> {
    wide_os(OsStr::new(s))
}

fn install_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(base).join("InfCord")
}

/// Append one line to %LOCALAPPDATA%\InfCord\infcord.log, trimming the file so
/// a long-lived watchdog cannot grow it without bound.
fn log(msg: &str) {
    let dir = install_dir();
    let _ = fs::create_dir_all(&dir);
    // Keep the shim's log separate from the payload's own infcord.log.
    let path = dir.join("shim.log");
    if fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > 512 * 1024 {
        let _ = fs::remove_file(&path);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{}] {}", now_secs(), msg);
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Payload: prefers the persistent copy the installer drops in
/// %LOCALAPPDATA%\InfCord, so it works the same as launcher or shim.
fn payload_path() -> PathBuf {
    let p = install_dir().join("phoenix.dll");
    if p.exists() {
        return p;
    }
    std::env::current_exe().ok()
        .and_then(|e| e.parent().map(|d| d.join("phoenix.dll")))
        .unwrap_or_else(|| PathBuf::from("phoenix.dll"))
}

fn default_target() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(base).join("DiscordPhoenix").join("app").join("Discord.exe")
}

fn exe_name_of(entry: &ProcessEntry32W) -> String {
    let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
    String::from_utf16_lossy(&entry.szExeFile[..len])
}

fn image_path(pid: u32) -> Option<String> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return None;
    }
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) };
    unsafe { CloseHandle(h); }
    if ok == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..size as usize]))
}

/// Every process whose image name matches one of `names` and whose full path
/// equals `image` (case-insensitive).
fn pids_running_image(image: &Path, names: &[&str]) -> Vec<u32> {
    let mut out = Vec::new();
    let want = image.to_string_lossy().to_lowercase();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap as isize == -1 {
        return out;
    }
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut more = unsafe { Process32FirstW(snap, &mut entry) } != 0;
    while more {
        let name = exe_name_of(&entry);
        if names.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            let pid = entry.th32ProcessID;
            if let Some(path) = image_path(pid) {
                if path.to_lowercase() == want {
                    out.push(pid);
                }
            }
        }
        more = unsafe { Process32NextW(snap, &mut entry) } != 0;
    }
    unsafe { CloseHandle(snap); }
    out
}

/// Terminate only processes whose image lives in the same folder as `target`.
/// A normal Discord install is under a different folder, so it is untouched,
/// and the helper exes (DiscordHookHelper*) are not matched.
fn close_running_phoenix(target: &Path) {
    let app_dir = match target.parent() {
        Some(p) => p.to_path_buf(),
        None => return,
    };
    for pid in pids_running_image(&target, &["Discord.exe", "Discord.real.exe"]) {
        let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if !h.is_null() {
            log(&format!("closing running Phoenix pid {}", pid));
            unsafe { TerminateProcess(h, 0); }
            unsafe { WaitForSingleObject(h, 5000); CloseHandle(h); }
        }
    }
    let _ = app_dir;
}

/// Allocate + write the DLL path in the target. Returns the remote pointer.
unsafe fn push_path(hproc: HANDLE, dll: &Path) -> Option<*mut c_void> {
    let dll_w = wide_os(dll.as_os_str());
    let bytes = dll_w.len() * 2;
    let remote = VirtualAllocEx(hproc, std::ptr::null_mut(), bytes, MEM_COMMIT_RESERVE, PAGE_READWRITE);
    if remote.is_null() {
        log(&format!("VirtualAllocEx failed (err {})", GetLastError()));
        return None;
    }
    let mut written = 0usize;
    if WriteProcessMemory(hproc, remote, dll_w.as_ptr() as *const c_void, bytes, &mut written) == 0 {
        log(&format!("WriteProcessMemory failed (err {})", GetLastError()));
        return None;
    }
    Some(remote)
}

/// Inject by queueing LoadLibraryW as an APC on the suspended main thread, then
/// resuming it. This is the sequence the loader's DllMain expects: it queues
/// its own hook APC and that runs before Phoenix's entry point.
unsafe fn inject_apc(hproc: HANDLE, hthread: HANDLE, dll: &Path) -> bool {
    let Some(remote) = push_path(hproc, dll) else { return false; };
    let k32 = GetModuleHandleW(wide("kernel32.dll").as_ptr());
    let load = GetProcAddress(k32, b"LoadLibraryW\0".as_ptr());
    if load.is_null() {
        log("could not resolve LoadLibraryW");
        return false;
    }
    if QueueUserAPC(load, hthread, remote as usize) == 0 {
        log(&format!("QueueUserAPC failed (err {})", GetLastError()));
        return false;
    }
    ResumeThread(hthread);
    true
}

/// Inject into an already-running process via CreateRemoteThread.
unsafe fn inject_remote(hproc: HANDLE, dll: &Path) -> bool {
    let Some(remote) = push_path(hproc, dll) else { return false; };
    let k32 = GetModuleHandleW(wide("kernel32.dll").as_ptr());
    let load_lib = GetProcAddress(k32, b"LoadLibraryW\0".as_ptr());
    if load_lib.is_null() {
        log("could not resolve LoadLibraryW");
        return false;
    }
    let start: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(load_lib);
    let thread = CreateRemoteThread(hproc, std::ptr::null_mut(), 0, start, remote, 0, std::ptr::null_mut());
    if thread.is_null() {
        log(&format!("CreateRemoteThread failed (err {})", GetLastError()));
        return false;
    }
    WaitForSingleObject(thread, 0xFFFF_FFFF);
    CloseHandle(thread);
    true
}

// ---- shim plumbing ---------------------------------------------------------

/// True when this exe sits at ...\DiscordPhoenix\app\Discord.exe.
fn is_phoenix_app_exe(cur: &Path) -> bool {
    let name_ok = cur.file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("Discord.exe"))
        .unwrap_or(false);
    let app_ok = cur.parent().and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("app"))
        .unwrap_or(false);
    let phx_ok = cur.parent().and_then(|p| p.parent()).and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("DiscordPhoenix"))
        .unwrap_or(false);
    name_ok && app_ok && phx_ok
}

/// True when `target` is our shim (app\Discord.exe with Discord.real.exe beside it).
fn is_shim_target(target: &Path) -> bool {
    match (target.file_name(), target.parent()) {
        (Some(n), Some(dir)) => {
            n.to_string_lossy().eq_ignore_ascii_case("Discord.exe")
                && dir.join("Discord.real.exe").exists()
        }
        _ => false,
    }
}

/// Helper/child invocations that must NOT be injected (pass straight through).
fn is_helper_arg(s: &str) -> bool {
    s.starts_with("--type=")
        || s.starts_with("--utility-sub-type")
        || s.starts_with("--crash")
        || s == "--phoenix-setup-quit"
        || s == "--uninstall"
        || s == "--from-temp"
}

fn should_inject(args: &[OsString]) -> bool {
    for a in args {
        if let Some(s) = a.to_str() {
            if is_helper_arg(s) {
                return false;
            }
        }
    }
    true
}

/// Append a properly quoted Windows argument (wide) to `buf`.
fn append_quoted(buf: &mut Vec<u16>, arg: &OsStr) {
    let w: Vec<u16> = arg.encode_wide().collect();
    let needs = w.is_empty() || w.iter().any(|&c| c == 32 || c == 9 || c == 34);
    if !needs {
        buf.extend_from_slice(&w);
        return;
    }
    buf.push(b'"' as u16);
    let mut i = 0;
    while i < w.len() {
        let mut bs = 0;
        while i < w.len() && w[i] == b'\\' as u16 {
            bs += 1;
            i += 1;
        }
        if i == w.len() {
            for _ in 0..(bs * 2) {
                buf.push(b'\\' as u16);
            }
            break;
        } else if w[i] == b'"' as u16 {
            for _ in 0..(bs * 2 + 1) {
                buf.push(b'\\' as u16);
            }
            buf.push(b'"' as u16);
            i += 1;
        } else {
            for _ in 0..bs {
                buf.push(b'\\' as u16);
            }
            buf.push(w[i]);
            i += 1;
        }
    }
    buf.push(b'"' as u16);
}

fn build_cmdline(real: &Path, args: &[OsString]) -> Vec<u16> {
    let mut buf = Vec::new();
    append_quoted(&mut buf, real.as_os_str());
    for a in args {
        buf.push(b' ' as u16);
        append_quoted(&mut buf, a);
    }
    buf.push(0);
    buf
}

/// Start `real` (optionally suspended + injected) and return whether we injected.
/// `abort_on_fail` kills the just-started process instead of resuming it, so
/// the caller can roll the loader back and start once more.
fn start_real(real: &Path, args: &[OsString], inject: bool, dll: &Path, abort_on_fail: bool) -> bool {
    let mut cmd = build_cmdline(real, args);
    let cwd = real.parent().map(|p| wide_os(p.as_os_str())).unwrap_or_else(|| wide("."));
    let app = wide_os(real.as_os_str());
    let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<StartupInfoW>() as u32;
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
    let flags = if inject { CREATE_SUSPENDED } else { 0 };
    let ok = unsafe {
        CreateProcessW(app.as_ptr(), cmd.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut(),
            0, flags, std::ptr::null_mut(), cwd.as_ptr(), &mut si, &mut pi)
    };
    if ok == 0 {
        log(&format!("CreateProcessW failed (err {}) for {}", unsafe { GetLastError() }, real.display()));
        return false;
    }
    let mut injected = false;
    if inject {
        injected = unsafe { inject_apc(pi.hProcess, pi.hThread, dll) };
        if !injected {
            if abort_on_fail {
                unsafe { TerminateProcess(pi.hProcess, 0); WaitForSingleObject(pi.hProcess, 5000); }
            } else {
                // thread is still suspended; let Phoenix run unpatched rather than hang
                unsafe { ResumeThread(pi.hThread); }
            }
        }
    }
    unsafe { CloseHandle(pi.hThread); CloseHandle(pi.hProcess); }
    injected
}

// ---- loader sync ----------------------------------------------------------

fn stat_key(real: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(real).ok()?;
    let mtime = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some((m.len(), mtime))
}

/// Read the `ts=`, `size=` and `mtime=` lines the sync stage writes.
fn read_sync_state(path: &Path) -> Option<(u64, u64, u64)> {
    let text = fs::read_to_string(path).ok()?;
    let mut ts = None;
    let mut size = None;
    let mut mtime = None;
    for line in text.lines() {
        let (k, v) = line.split_once('=')?;
        match k.trim() {
            "ts" => ts = v.trim().parse().ok(),
            "size" => size = v.trim().parse().ok(),
            "mtime" => mtime = v.trim().parse().ok(),
            _ => {}
        }
    }
    Some((ts?, size?, mtime?))
}

/// True when the loader should be re-checked: never synced, client binary
/// changed (an update), or the last check is old.
fn sync_needed(state: &Path, real: &Path) -> bool {
    let Some((ts, size, mtime)) = read_sync_state(state) else { return true };
    let Some((now_size, now_mtime)) = stat_key(real) else { return false };
    if size != now_size || mtime != now_mtime {
        return true;
    }
    now_secs().saturating_sub(ts) > SYNC_MAX_AGE_SECS
}

/// Run the installer's `sync` stage (PowerShell, hidden, bounded wait). It
/// resolves the installed Phoenix build, picks the matching loader from the
/// runtime manifest, verifies its SHA-256, and swaps it in with a `.bak`.
fn run_sync(wait: bool) {
    let script = install_dir().join("Install-InfCord.ps1");
    if !script.exists() {
        log("sync skipped: Install-InfCord.ps1 not installed");
        return;
    }
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
        .arg(&script)
        .args(["-Stage", "sync"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            log(&format!("sync spawn failed: {e}"));
            return;
        }
    };
    if !wait {
        return;
    }
    let started = SystemTime::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                log(&format!("sync finished ({status})"));
                return;
            }
            Ok(None) => {}
            Err(e) => {
                log(&format!("sync wait failed: {e}"));
                return;
            }
        }
        if started.elapsed().unwrap_or_default() > SYNC_TIMEOUT {
            log("sync timed out; continuing with the current loader");
            return;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

// ---- watchdog -------------------------------------------------------------

/// Re-apply the shim if the vanilla client is back at app\Discord.exe (an
/// update), and keep the shim binary current. Never touches a running client.
fn watch_tick() {
    let app_dir = match default_target().parent() {
        Some(p) => p.to_path_buf(),
        None => return,
    };
    let discord = app_dir.join("Discord.exe");
    let real = app_dir.join("Discord.real.exe");
    let shim = install_dir().join("InfCord.exe");
    if !discord.exists() || !shim.exists() {
        return;
    }
    // A live process at app\Discord.exe means vanilla Phoenix is running (the
    // shim exits right after starting the real exe); wait for it to close.
    if !pids_running_image(&discord, &["Discord.exe"]).is_empty() {
        return;
    }

    let discord_len = fs::metadata(&discord).map(|m| m.len()).unwrap_or(0);
    if discord_len >= REAL_MIN_BYTES {
        // An update restored the vanilla client. Preserve it, then re-shim.
        match fs::copy(&discord, &real) {
            Ok(_) => log("watch: preserved updated vanilla client as Discord.real.exe"),
            Err(e) => {
                log(&format!("watch: could not preserve vanilla client: {e}"));
                return;
            }
        }
    } else if !real.exists() {
        log("watch: app\\Discord.exe is the shim but Discord.real.exe is missing");
        return;
    }

    let shim_len = fs::metadata(&shim).map(|m| m.len()).unwrap_or(0);
    if discord_len >= REAL_MIN_BYTES || discord_len != shim_len {
        match fs::copy(&shim, &discord) {
            Ok(_) => {
                log("watch: shim applied");
                // Force the loader check for whatever build is now installed.
                let _ = fs::remove_file(install_dir().join(".sync-state"));
            }
            Err(e) => log(&format!("watch: shim copy failed: {e}")),
        }
    }
}

fn run_watch() -> ! {
    log("watchdog started");
    loop {
        watch_tick();
        std::thread::sleep(WATCH_INTERVAL);
    }
}

// ---- roles ----------------------------------------------------------------

/// Shim role: sync the loader, launch Discord.real.exe (suspended + injected
/// unless it is a helper invocation), then exit. The real process runs on.
fn run_shim(cur: &Path, real: &Path) -> ! {
    let state = install_dir().join(".sync-state");
    if sync_needed(&state, real) {
        log("shim: loader sync required");
        run_sync(true);
    }
    let dll = payload_path();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let inject = should_inject(&args) && dll.exists();
    log(&format!("shim: {} -> {} (inject={})", cur.display(), real.display(), inject));
    if !dll.exists() {
        log(&format!("shim: payload missing at {}", dll.display()));
    }
    let bak = dll.with_file_name("phoenix.dll.bak");
    let have_bak = bak.exists();
    let mut injected = start_real(real, &args, inject, &dll, inject && have_bak);
    if inject && !injected && have_bak {
        // The freshly synced loader did not take; restore the previous one and
        // start once more, so a bad update never blocks the client.
        log("shim: injection failed; rolling back to phoenix.dll.bak");
        if fs::copy(&bak, &dll).is_ok() {
            injected = start_real(real, &args, true, &dll, false);
        }
    }
    if inject {
        log(if injected { "shim: injected, Phoenix resumed" } else { "shim: injection failed; launched unpatched" });
    }
    std::process::exit(0);
}

fn run_launcher() -> ! {
    let mut args = std::env::args_os().skip(1).peekable();

    if args.peek().is_some_and(|a| a == OsStr::new("--pid")) {
        args.next();
        let pid: u32 = args.next()
            .and_then(|s| s.to_str().and_then(|x| x.parse().ok()))
            .unwrap_or_else(|| std::process::exit(2));
        let dll = args.next().map(PathBuf::from).unwrap_or_else(payload_path);
        log(&format!("inject into pid {} with {}", pid, dll.display()));
        let h = unsafe { OpenProcess(0x001F_FFFF, 0, pid) };
        if h.is_null() {
            log(&format!("OpenProcess failed (err {})", unsafe { GetLastError() }));
            std::process::exit(3);
        }
        let ok = unsafe { inject_remote(h, &dll) };
        unsafe { CloseHandle(h); }
        std::process::exit(if ok { 0 } else { 4 });
    }

    let mut no_kill = false;
    while args.peek().is_some_and(|a| a == OsStr::new("--no-kill")) {
        args.next();
        no_kill = true;
    }

    let target = args.next().map(PathBuf::from).unwrap_or_else(default_target);

    if is_shim_target(&target) {
        log("target is the shim; launching it");
        start_real(&target, &[], false, &payload_path(), false);
        std::process::exit(0);
    }

    let dll = args.next().map(PathBuf::from).unwrap_or_else(payload_path);
    log(&format!("launcher: target {} payload {}", target.display(), dll.display()));
    if !target.exists() || !dll.exists() {
        log("launcher: target or payload missing");
        std::process::exit(2);
    }

    if !no_kill {
        close_running_phoenix(&target);
    }

    let injected = start_real(&target, &[], true, &dll, false);
    log(if injected { "launcher: injected, Phoenix resumed" } else { "launcher: injection failed" });
    std::process::exit(if injected { 0 } else { 4 });
}

fn main() {
    let mut argv = std::env::args_os().skip(1);
    let first = argv.next();
    match first.as_deref().and_then(|s| s.to_str()) {
        Some("--watch") => run_watch(),
        Some("--sync") => {
            run_sync(true);
            std::process::exit(0);
        }
        _ => {}
    }

    let cur = std::env::current_exe().ok();

    // Shim role, when placed at ...\DiscordPhoenix\app\Discord.exe.
    if let Some(cur) = cur.as_deref() {
        if is_phoenix_app_exe(cur) {
            let real = cur.parent().unwrap().join("Discord.real.exe");
            if real.exists() {
                run_shim(cur, &real);
            } else {
                log("shim: Discord.real.exe missing; reinstall Phoenix");
                std::process::exit(5);
            }
        }
    }

    run_launcher();
}
