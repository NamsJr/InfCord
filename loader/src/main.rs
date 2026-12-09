// language: Rust, file: loader/src/main.rs
// InfCord launcher/injector AND persistent shim.
//
// Two roles, one binary:
//   1) Launcher (normal): closes running *Phoenix* (matched by full image path,
//      so a normal Discord install is never touched), starts Phoenix suspended,
//      and injects the payload DLL via an APC on the suspended main thread.
//   2) Shim: when this exe is copied to ...\DiscordPhoenix\app\Discord.exe and
//      the real binary sits beside it as Discord.real.exe, every launch of
//      Phoenix goes through here, which starts Discord.real.exe suspended,
//      injects the payload, and resumes. Invisible to the user, applied on
//      every launch with no manual step.
//
//   InfCord                       -> close running Phoenix, launch+inject phoenix.dll
//   InfCord [target] [dll]        -> explicit paths
//   InfCord --no-kill             -> do not close a running Phoenix
//   InfCord --pid <N> [dll]       -> inject into an already-running process
#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::{c_void, OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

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

fn wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}
fn wide(s: &str) -> Vec<u16> {
    wide_os(OsStr::new(s))
}

/// Payload: prefers the persistent copy the installer drops in %LOCALAPPDATA%\InfCord,
/// so it works the same whether we run as the launcher or as the shim in app\.
fn payload_path() -> PathBuf {
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(base).join("InfCord").join("phoenix.dll");
        if p.exists() {
            return p;
        }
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

/// Terminate only processes whose image lives in the same folder as `target`
/// (Discord.exe or Discord.real.exe under ...\DiscordPhoenix\app). A normal
/// Discord install is under a different folder, so it is untouched, and the
/// helper exes (DiscordHookHelper*) are not matched.
fn close_running_phoenix(target: &Path) {
    let app_dir = match target.parent() {
        Some(p) => p.to_string_lossy().to_lowercase(),
        None => return,
    };
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap as isize == -1 {
        return;
    }
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut more = unsafe { Process32FirstW(snap, &mut entry) } != 0;
    while more {
        let name = exe_name_of(&entry);
        if name.eq_ignore_ascii_case("Discord.exe") || name.eq_ignore_ascii_case("Discord.real.exe") {
            let pid = entry.th32ProcessID;
            if let Some(path) = image_path(pid) {
                let parent = Path::new(&path).parent()
                    .map(|p| p.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if parent == app_dir {
                    let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
                    if !h.is_null() {
                        println!("  closing running Phoenix pid {} ({})", pid, path);
                        unsafe { TerminateProcess(h, 0); }
                        unsafe { WaitForSingleObject(h, 5000); CloseHandle(h); }
                    }
                }
            }
        }
        more = unsafe { Process32NextW(snap, &mut entry) } != 0;
    }
    unsafe { CloseHandle(snap); }
}

/// Allocate + write the DLL path in the target. Returns the remote pointer.
unsafe fn push_path(hproc: HANDLE, dll: &Path) -> Option<*mut c_void> {
    let dll_w = wide_os(dll.as_os_str());
    let bytes = dll_w.len() * 2;
    let remote = VirtualAllocEx(hproc, std::ptr::null_mut(), bytes, MEM_COMMIT_RESERVE, PAGE_READWRITE);
    if remote.is_null() {
        eprintln!("VirtualAllocEx failed (err {})", GetLastError());
        return None;
    }
    let mut written = 0usize;
    if WriteProcessMemory(hproc, remote, dll_w.as_ptr() as *const c_void, bytes, &mut written) == 0 {
        eprintln!("WriteProcessMemory failed (err {})", GetLastError());
        return None;
    }
    Some(remote)
}

/// Inject by queueing LoadLibraryW as an APC on the suspended main thread, then
/// resuming it. This is the sequence Sunbird's loader DllMain expects: it queues
/// its own hook APC and that runs before Phoenix's entry point.
unsafe fn inject_apc(hproc: HANDLE, hthread: HANDLE, dll: &Path) -> bool {
    let Some(remote) = push_path(hproc, dll) else { return false; };
    let k32 = GetModuleHandleW(wide("kernel32.dll").as_ptr());
    let load = GetProcAddress(k32, b"LoadLibraryW\0".as_ptr());
    if load.is_null() {
        eprintln!("could not resolve LoadLibraryW");
        return false;
    }
    if QueueUserAPC(load, hthread, remote as usize) == 0 {
        eprintln!("QueueUserAPC failed (err {})", GetLastError());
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
        eprintln!("could not resolve LoadLibraryW");
        return false;
    }
    let start: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(load_lib);
    let thread = CreateRemoteThread(hproc, std::ptr::null_mut(), 0, start, remote, 0, std::ptr::null_mut());
    if thread.is_null() {
        eprintln!("CreateRemoteThread failed (err {})", GetLastError());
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
fn start_real(real: &Path, args: &[OsString], inject: bool, dll: &Path) -> bool {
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
        eprintln!("CreateProcessW failed (err {})", unsafe { GetLastError() });
        std::process::exit(3);
    }
    let mut injected = false;
    if inject {
        injected = unsafe { inject_apc(pi.hProcess, pi.hThread, dll) };
        if !injected {
            // thread is still suspended; let Phoenix run unpatched rather than hang
            unsafe { ResumeThread(pi.hThread); }
        }
    }
    unsafe { CloseHandle(pi.hThread); CloseHandle(pi.hProcess); }
    injected
}

/// Shim role: launch Discord.real.exe (suspended + injected unless it is a helper
/// invocation), then exit. The real process runs independently.
fn run_shim(cur: &Path, real: &Path, dll: &Path) -> ! {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let inject = should_inject(&args) && dll.exists();
    println!("InfCord shim: {} -> {}", cur.display(), real.display());
    let injected = start_real(real, &args, inject, dll);
    println!("{}", if inject {
        if injected { "injected (APC), Phoenix resumed" } else { "injection failed; launched unpatched" }
    } else {
        "launched (no injection)"
    });
    std::process::exit(0);
}

fn main() {
    let cur = std::env::current_exe().ok();

    // Role 1: shim, when placed at ...\DiscordPhoenix\app\Discord.exe.
    if let Some(cur) = cur.as_deref() {
        if is_phoenix_app_exe(cur) {
            let real = cur.parent().unwrap().join("Discord.real.exe");
            if real.exists() {
                let dll = payload_path();
                run_shim(cur, &real, &dll);
            } else {
                // shim installed but the real binary is gone; never recurse into self
                eprintln!("InfCord shim: Discord.real.exe missing next to {}. Reinstall Phoenix.", cur.display());
                std::process::exit(5);
            }
        }
    }

    let mut args = std::env::args_os().skip(1).peekable();

    // --pid N [dll] : inject into a running process
    if args.peek().is_some_and(|a| a == OsStr::new("--pid")) {
        args.next();
        let pid: u32 = args.next()
            .and_then(|s| s.to_str().and_then(|x| x.parse().ok()))
            .unwrap_or_else(|| { eprintln!("usage: InfCord --pid <pid> [dll]"); std::process::exit(2) });
        let dll = args.next().map(PathBuf::from).unwrap_or_else(payload_path);
        println!("InfCord: injecting (remote thread) into pid {}  payload {}", pid, dll.display());
        let h = unsafe { OpenProcess(0x001F_FFFF, 0, pid) };
        if h.is_null() {
            eprintln!("OpenProcess failed (err {})", unsafe { GetLastError() });
            std::process::exit(3);
        }
        let ok = unsafe { inject_remote(h, &dll) };
        unsafe { CloseHandle(h); }
        println!("{}", if ok { "injected" } else { "failed" });
        std::process::exit(if ok { 0 } else { 4 });
    }

    let mut no_kill = false;
    while args.peek().is_some_and(|a| a == OsStr::new("--no-kill")) {
        args.next();
        no_kill = true;
    }

    let target = args.next().map(PathBuf::from).unwrap_or_else(default_target);

    // If the target is already our shim, launch it normally and let it inject.
    if is_shim_target(&target) {
        println!("InfCord: target is the shim; launching it (it self-injects)");
        start_real(&target, &[], false, &payload_path());
        std::process::exit(0);
    }

    let dll = args.next().map(PathBuf::from).unwrap_or_else(payload_path);
    println!("InfCord launcher\n  target : {}\n  payload: {}", target.display(), dll.display());
    if !target.exists() {
        eprintln!("target not found: {}", target.display());
        std::process::exit(2);
    }
    if !dll.exists() {
        eprintln!("\npayload not found: {}", dll.display());
        eprintln!("  -> put phoenix.dll next to InfCord.exe (download: https://assets.sunbird.tools/plugins/phoenix-windows-x86_64.dll)");
        std::process::exit(2);
    }

    if !no_kill {
        println!("closing running Phoenix (this build only; other Discord installs are left alone)...");
        close_running_phoenix(&target);
    }

    let injected = start_real(&target, &[], true, &dll);
    println!("{}", if injected {
        "injected (APC), Phoenix resumed — runtime loading"
    } else {
        "injection failed"
    });
    std::process::exit(if injected { 0 } else { 4 });
}
