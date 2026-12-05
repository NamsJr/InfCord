// language: Rust, file: loader/src/main.rs
// InfCord launcher/injector. Closes any running *Phoenix* (matched by full
// image path, so a normal Discord install is never touched), starts Phoenix
// suspended, and injects the payload DLL via an APC on the suspended main
// thread — the sequence Sunbird's loader needs so its hooks install before
// Phoenix's entry point. Payload defaults to phoenix.dll next to this exe.
//
//   InfCord                       -> close running Phoenix, launch+inject phoenix.dll
//   InfCord [target] [dll]        -> explicit paths
//   InfCord --no-kill             -> do not close a running Phoenix
//   InfCord --pid <N> [dll]       -> inject into an already-running process
#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::{c_void, OsStr};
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

fn default_target() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(base).join("DiscordPhoenix").join("app").join("Discord.exe")
}

fn dll_default() -> PathBuf {
    std::env::current_exe().ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("phoenix.dll")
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

/// Terminate only processes whose full image path matches `target` exactly.
/// A normal Discord install lives under a different path, so it is untouched.
fn close_running_phoenix(target: &Path) {
    let target_str = target.to_string_lossy().to_lowercase();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap as isize == -1 {
        return;
    }
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut more = unsafe { Process32FirstW(snap, &mut entry) } != 0;
    while more {
        if exe_name_of(&entry).eq_ignore_ascii_case("Discord.exe") {
            let pid = entry.th32ProcessID;
            if let Some(path) = image_path(pid) {
                if path.to_lowercase() == target_str {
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

/// Inject into an already-running process via CreateRemoteThread. Fine for a
/// plain payload; a loader that bootstraps from an APC wants `inject_apc`.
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

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();

    // --pid N [dll] : inject into a running process
    if args.peek().is_some_and(|a| a == OsStr::new("--pid")) {
        args.next();
        let pid: u32 = args.next()
            .and_then(|s| s.to_str().and_then(|x| x.parse().ok()))
            .unwrap_or_else(|| { eprintln!("usage: InfCord --pid <pid> [dll]"); std::process::exit(2) });
        let dll = args.next().map(PathBuf::from).unwrap_or_else(dll_default);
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
    let dll = args.next().map(PathBuf::from).unwrap_or_else(dll_default);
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

    let cwd = target.parent().map(|p| wide_os(p.as_os_str())).unwrap_or_else(|| wide("."));
    let app = wide_os(target.as_os_str());
    let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<StartupInfoW>() as u32;
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
    let ok = unsafe { CreateProcessW(app.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(),
        std::ptr::null_mut(), 0, CREATE_SUSPENDED, std::ptr::null_mut(), cwd.as_ptr(), &mut si, &mut pi) };
    if ok == 0 {
        eprintln!("CreateProcessW failed (err {})", unsafe { GetLastError() });
        std::process::exit(3);
    }
    println!("  started Phoenix pid {}", pi.dwProcessId);
    let ok = unsafe { inject_apc(pi.hProcess, pi.hThread, &dll) };
    unsafe { CloseHandle(pi.hThread); CloseHandle(pi.hProcess); }
    println!("{}", if ok {
        "injected (APC), Phoenix resumed — runtime loading"
    } else {
        "injection failed"
    });
    std::process::exit(if ok { 0 } else { 4 });
}
