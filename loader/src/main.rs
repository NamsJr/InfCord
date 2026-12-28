// language: Rust, file: loader/src/main.rs
// InfCord launcher, shim, and watchdog in one binary.
//
// Roles:
//   1) Launcher (normal run): closes running *Phoenix* (matched by full image
//      path, so a normal Discord install is never touched), re-applies the shim
//      if a Phoenix update dropped the vanilla client back in, starts Phoenix
//      suspended, and injects the payload DLL via an APC on the suspended main
//      thread.
//   2) Shim: when this exe is copied to ...\DiscordPhoenix\app\Discord.exe and
//      the real binary sits beside it as Discord.real.exe, every launch of
//      Phoenix goes through here. Before injecting it re-syncs the Sunbird
//      loader for the installed Phoenix build (checksum-gated), then starts
//      Discord.real.exe suspended, injects, and resumes.
//   3) Watchdog (`--watch`, started at logon): every 45s it re-applies the
//      shim if a Phoenix update restored the vanilla Discord.exe, and every
//      second it stamps the Discord icon onto the Phoenix taskbar button.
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
    dwX: u32,
    dwY: u32,
    dwXSize: u32,
    dwYSize: u32,
    dwXCountChars: u32,
    dwYCountChars: u32,
    dwFillAttribute: u32,
    dwFlags: u32,
    wShowWindow: u16,
    cbReserved2: u16,
    lpReserved2: *mut u8,
    hStdInput: HANDLE,
    hStdOutput: HANDLE,
    hStdError: HANDLE,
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
    fn CreateProcessW(
        app: *const u16,
        cmd: *mut u16,
        pa: *mut c_void,
        ta: *mut c_void,
        inherit: i32,
        flags: u32,
        env: *mut c_void,
        cwd: *const u16,
        si: *mut StartupInfoW,
        pi: *mut ProcessInformation,
    ) -> i32;
    fn ResumeThread(h: HANDLE) -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
    fn VirtualAllocEx(
        h: HANDLE,
        addr: *mut c_void,
        size: usize,
        ty: u32,
        protect: u32,
    ) -> *mut c_void;
    fn WriteProcessMemory(
        h: HANDLE,
        addr: *mut c_void,
        buf: *const c_void,
        size: usize,
        written: *mut usize,
    ) -> i32;
    fn CreateRemoteThread(
        h: HANDLE,
        sa: *mut c_void,
        stack: usize,
        start: extern "system" fn(*mut c_void) -> u32,
        param: *mut c_void,
        flags: u32,
        id: *mut u32,
    ) -> HANDLE;
    fn QueueUserAPC(pfn: *mut c_void, thread: HANDLE, data: usize) -> u32;
    fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    fn CloseHandle(h: HANDLE) -> i32;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    fn Process32FirstW(snap: HANDLE, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snap: HANDLE, entry: *mut ProcessEntry32W) -> i32;
    fn QueryFullProcessImageNameW(
        process: HANDLE,
        flags: u32,
        name: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn TerminateProcess(process: HANDLE, code: u32) -> i32;
    fn GetExitCodeProcess(process: HANDLE, code: *mut u32) -> i32;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        sa: *mut c_void,
        disposition: u32,
        flags: u32,
        template: HANDLE,
    ) -> HANDLE;
    fn SetHandleInformation(h: HANDLE, mask: u32, flags: u32) -> i32;
    fn ReadProcessMemory(
        h: HANDLE,
        addr: *const c_void,
        buf: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
    fn VirtualProtectEx(
        h: HANDLE,
        addr: *mut c_void,
        size: usize,
        prot: u32,
        old: *mut u32,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: extern "system" fn(HANDLE, isize) -> i32, lparam: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: HANDLE, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: HANDLE) -> i32;
    fn GetClassNameW(hwnd: HANDLE, buf: *mut u16, len: i32) -> i32;
    fn SendMessageW(hwnd: HANDLE, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn LoadImageW(inst: HANDLE, name: *const u16, ty: u32, cx: i32, cy: i32, flags: u32) -> HANDLE;
}

#[link(name = "shell32")]
extern "system" {
    fn ExtractIconExW(
        file: *const u16,
        index: i32,
        big: *mut HANDLE,
        small: *mut HANDLE,
        count: u32,
    ) -> u32;
}

// Window messages / flags used by the taskbar-icon stamp.
const WM_SETICON: u32 = 0x0080;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const IMAGE_ICON: u32 = 1;
const LR_LOADFROMFILE: u32 = 0x0010;

const CREATE_SUSPENDED: u32 = 0x0000_0004;
const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
const FILE_APPEND_DATA: u32 = 0x0000_0004;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_ALWAYS: u32 = 4;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
const INVALID_HANDLE_VALUE: isize = -1;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const PROCESS_TERMINATE: u32 = 0x0001;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const MEM_COMMIT_RESERVE: u32 = 0x3000;
const PAGE_READWRITE: u32 = 0x04;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
const STILL_ACTIVE: u32 = 259;

// A real Phoenix client is hundreds of MB; the shim is ~300 KB.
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

/// Debug log folder. Order: INFCORD_DEBUG_DIR env var, then the first line of
/// %LOCALAPPDATA%\InfCord\debug-dir.txt, then %LOCALAPPDATA%\InfCord\logs.
/// Every launcher/shim/watchdog line and the injected runtime's stderr (its
/// whole log stream, including Rust panics) lands here for debugging.
fn debug_log_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("INFCORD_DEBUG_DIR") {
        let t = dir.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    let cfg = install_dir().join("debug-dir.txt");
    if let Ok(text) = fs::read_to_string(&cfg) {
        if let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
            return PathBuf::from(line);
        }
    }
    install_dir().join("logs")
}

/// Append one line to %LOCALAPPDATA%\InfCord\shim.log, trimming the file so a
/// long-lived watchdog cannot grow it without bound, and mirror the line into
/// the debug log folder.
fn log(msg: &str) {
    let line = format!("[{}] {}", now_secs(), msg);
    let dir = install_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("shim.log");
    if fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > 512 * 1024 {
        let _ = fs::remove_file(&path);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
    let dbg = debug_log_dir();
    if dbg != dir {
        let _ = fs::create_dir_all(&dbg);
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dbg.join("shim.log"))
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Open `path` append-only with the inherit flag set, so a child spawned with
/// bInheritHandles can use it as stdout/stderr. Returns null on failure.
fn open_inheritable_log(path: &Path) -> HANDLE {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let w = wide_os(path.as_os_str());
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            FILE_APPEND_DATA,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null_mut(),
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if h.is_null() || h as isize == INVALID_HANDLE_VALUE {
        return std::ptr::null_mut();
    }
    unsafe {
        SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    }
    h
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Payload: prefers the persistent copy the installer drops in
/// %LOCALAPPDATA%\InfCord, so it works the same as launcher or shim.
fn payload_path() -> PathBuf {
    let p = install_dir().join("phoenix.dll");
    if p.exists() {
        return p;
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("phoenix.dll")))
        .unwrap_or_else(|| PathBuf::from("phoenix.dll"))
}

fn default_target() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(base)
        .join("DiscordPhoenix")
        .join("app")
        .join("Discord.exe")
}

fn exe_name_of(entry: &ProcessEntry32W) -> String {
    let len = entry
        .szExeFile
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(entry.szExeFile.len());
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
    unsafe {
        CloseHandle(h);
    }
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
    unsafe {
        CloseHandle(snap);
    }
    out
}

/// Terminate only processes whose image lives in the same folder as `target`.
/// A normal Discord install is under a different folder, so it is untouched,
/// and the helper exes (DiscordHookHelper*) are not matched.
fn close_running_phoenix(target: &Path) {
    for pid in pids_running_image(target, &["Discord.exe", "Discord.real.exe"]) {
        let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if !h.is_null() {
            log(&format!("closing running Phoenix pid {}", pid));
            unsafe {
                TerminateProcess(h, 0);
            }
            unsafe {
                WaitForSingleObject(h, 5000);
                CloseHandle(h);
            }
        }
    }
}

/// Allocate + write the DLL path in the target. Returns the remote pointer.
unsafe fn push_path(hproc: HANDLE, dll: &Path) -> Option<*mut c_void> {
    let dll_w = wide_os(dll.as_os_str());
    let bytes = dll_w.len() * 2;
    let remote = VirtualAllocEx(
        hproc,
        std::ptr::null_mut(),
        bytes,
        MEM_COMMIT_RESERVE,
        PAGE_READWRITE,
    );
    if remote.is_null() {
        log(&format!("VirtualAllocEx failed (err {})", GetLastError()));
        return None;
    }
    let mut written = 0usize;
    if WriteProcessMemory(
        hproc,
        remote,
        dll_w.as_ptr() as *const c_void,
        bytes,
        &mut written,
    ) == 0
    {
        log(&format!(
            "WriteProcessMemory failed (err {})",
            GetLastError()
        ));
        return None;
    }
    Some(remote)
}

/// Inject by queueing LoadLibraryW as an APC on the suspended main thread, then
/// resuming it. This is the sequence the loader's DllMain expects: it queues
/// its own hook APC and that runs before Phoenix's entry point.
unsafe fn inject_apc(hproc: HANDLE, hthread: HANDLE, dll: &Path) -> bool {
    let Some(remote) = push_path(hproc, dll) else {
        return false;
    };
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
    let Some(remote) = push_path(hproc, dll) else {
        return false;
    };
    let k32 = GetModuleHandleW(wide("kernel32.dll").as_ptr());
    let load_lib = GetProcAddress(k32, b"LoadLibraryW\0".as_ptr());
    if load_lib.is_null() {
        log("could not resolve LoadLibraryW");
        return false;
    }
    let start: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(load_lib);
    let thread = CreateRemoteThread(
        hproc,
        std::ptr::null_mut(),
        0,
        start,
        remote,
        0,
        std::ptr::null_mut(),
    );
    if thread.is_null() {
        log(&format!(
            "CreateRemoteThread failed (err {})",
            GetLastError()
        ));
        return false;
    }
    WaitForSingleObject(thread, 0xFFFF_FFFF);
    CloseHandle(thread);
    true
}

// ---- Phoenix voice-message reentrancy fix ----------------------------------
//
// Phoenix 0.1.0.2383 (discord-desktop 0.1.0, build ef01fa9) aborts the UI thread
// when the voice-message recorder is opened:
//
//   thread 'main' panicked at gpui-pre/src/app/entity_map.rs:196:32:
//   cannot read discord_desktop_workspace::workspace::Workspace while it is
//   already being updated
//
// The click handler runs Workspace::update (rva 0x40bf103), which nests the
// ChatPaneView (0xdd8eb98) and RecordingBar (0x36a7d26) updates, and that inner
// closure reads Workspace again through the type-specialized EntityMap read
// wrapper (0x36a6389), which calls the generic read at 0x79760f0. The update
// borrow (0x79761b0) marks the entity's slot state byte at slot+0 as 1 while
// the update is live; the generic read only accepts state 0 (0x7976164:
// `cmp byte [rcx],0 / jne`), so it returns null and the wrapper panics
// ("cannot read <T> while it is already being updated") -> 0xc0000409.
// Everything runs on the same UI thread that already owns the entity, so the
// data the borrow returned is valid to read.
//
// Four byte-verified sites, applied while the process is still suspended:
//   0x7976109  75 77                     jne panic          -> nop nop
//   0x7976110  48 c7 41 48 ff ff ff ff   mov [rcx+0x48],-1  -> nop * 8
//   0x797614c  48 ff 42 48               inc [rdx+0x48]     -> nop * 4
//   0x7976164  80 39 00 75 0f            cmp byte [rcx],0 / jne -> cmp byte [rcx],2 / jae
// The last site lets the read accept slot state 1 (update live) and still
// reject 2+, returning the stored entity pointer from the borrowed slot. RVAs
// are tied to this build; every site is verified against its expected bytes
// first, so any other Phoenix build is skipped untouched.
const PHOENIX_READ_GUARD_SITES: [(u32, &[u8], &[u8]); 4] = [
    (0x7976109, &[0x75, 0x77], &[0x90, 0x90]),
    (
        0x7976110,
        &[0x48, 0xc7, 0x41, 0x48, 0xff, 0xff, 0xff, 0xff],
        &[0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90],
    ),
    (
        0x797614c,
        &[0x48, 0xff, 0x42, 0x48],
        &[0x90, 0x90, 0x90, 0x90],
    ),
    (
        0x7976164,
        &[0x80, 0x39, 0x00, 0x75, 0x0f],
        &[0x80, 0x39, 0x02, 0x73, 0x0f],
    ),
];

#[repr(C)]
struct ProcessBasicInformation {
    exit_status: i32,
    peb_base_address: *mut c_void,
    affinity_mask: usize,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
}

/// Read the main image base out of the child's PEB. Works while the process is
/// still CREATE_SUSPENDED, before ntdll has filled the loader module list.
unsafe fn suspended_image_base(hproc: HANDLE) -> Option<usize> {
    let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
    if ntdll.is_null() {
        return None;
    }
    let q = GetProcAddress(ntdll, b"NtQueryInformationProcess\0".as_ptr());
    if q.is_null() {
        return None;
    }
    let query: extern "system" fn(HANDLE, u32, *mut c_void, u32, *mut u32) -> i32 =
        std::mem::transmute(q);
    let mut pbi: ProcessBasicInformation = std::mem::zeroed();
    let mut ret = 0u32;
    // ProcessBasicInformation = 0
    let st = query(
        hproc,
        0,
        &mut pbi as *mut _ as *mut c_void,
        std::mem::size_of::<ProcessBasicInformation>() as u32,
        &mut ret,
    );
    if st != 0 || pbi.peb_base_address.is_null() {
        return None;
    }
    // x64 PEB.ImageBaseAddress sits at +0x10.
    let mut base = 0usize;
    let mut got = 0usize;
    let rd = ReadProcessMemory(
        hproc,
        (pbi.peb_base_address as *const u8).add(0x10) as *const c_void,
        &mut base as *mut _ as *mut c_void,
        std::mem::size_of::<usize>(),
        &mut got,
    );
    if rd == 0 || got != std::mem::size_of::<usize>() || base == 0 {
        return None;
    }
    Some(base)
}

/// Apply the read-guard patch to the suspended Phoenix image. Returns how many
/// of the three sites are in the patched state (3 = full fix).
unsafe fn patch_voice_message_crash(hproc: HANDLE) -> u32 {
    let Some(base) = suspended_image_base(hproc) else {
        log("patch: could not resolve suspended image base; voice fix skipped");
        return 0;
    };
    let mut applied = 0u32;
    for (rva, orig, patched) in PHOENIX_READ_GUARD_SITES {
        let n = orig.len();
        let addr = (base + rva as usize) as *mut c_void;
        let mut cur = [0u8; 16];
        let mut got = 0usize;
        if ReadProcessMemory(
            hproc,
            addr as *const c_void,
            cur.as_mut_ptr() as *mut c_void,
            n,
            &mut got,
        ) == 0
            || got != n
        {
            log(&format!(
                "patch: read failed at {rva:#x} (err {})",
                GetLastError()
            ));
            continue;
        }
        if &cur[..n] == patched {
            applied += 1;
            continue;
        }
        if &cur[..n] != orig {
            log(&format!(
                "patch: unexpected bytes at {rva:#x}: {:02x?}; build not patched",
                &cur[..n]
            ));
            continue;
        }
        let mut old_prot = 0u32;
        if VirtualProtectEx(hproc, addr, n, PAGE_EXECUTE_READWRITE, &mut old_prot) == 0 {
            log(&format!(
                "patch: VirtualProtectEx failed at {rva:#x} (err {})",
                GetLastError()
            ));
            continue;
        }
        let mut wrote = 0usize;
        let w = WriteProcessMemory(
            hproc,
            addr,
            patched.as_ptr() as *const c_void,
            n,
            &mut wrote,
        );
        let mut restore = 0u32;
        VirtualProtectEx(hproc, addr, n, old_prot, &mut restore);
        if w == 0 || wrote != n {
            log(&format!(
                "patch: WriteProcessMemory failed at {rva:#x} (err {})",
                GetLastError()
            ));
            continue;
        }
        applied += 1;
    }
    log(&format!(
        "patch: voice-message read guard {applied}/{} sites at base {base:#x}",
        PHOENIX_READ_GUARD_SITES.len()
    ));
    applied
}

// ---- shim plumbing ---------------------------------------------------------

/// True when this exe sits at ...\DiscordPhoenix\app\Discord.exe.
fn is_phoenix_app_exe(cur: &Path) -> bool {
    let name_ok = cur
        .file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("Discord.exe"))
        .unwrap_or(false);
    let app_ok = cur
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("app"))
        .unwrap_or(false);
    let phx_ok = cur
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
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

/// Put the shim back at app\Discord.exe when a Phoenix update dropped the
/// vanilla client there, so the next launch is patched again. Returns true when
/// the shim ends up in place.
///
/// `rename` is preferred over copy+delete: same volume, atomic, no 500 MB pass.
fn ensure_shim(target: &Path) -> bool {
    let dir = match target.parent() {
        Some(d) => d,
        None => return false,
    };
    let real = dir.join("Discord.real.exe");
    let shim = install_dir().join("InfCord.exe");
    let len = fs::metadata(target).map(|m| m.len()).unwrap_or(0);
    if len < REAL_MIN_BYTES {
        return is_shim_target(target);
    }
    if !pids_running_image(target, &["Discord.exe"]).is_empty() {
        log("ensure-shim: vanilla client is running; leaving it alone");
        return false;
    }
    if !shim.exists() {
        log("ensure-shim: no shim binary to apply");
        return false;
    }
    log("ensure-shim: vanilla client at app\\Discord.exe, re-applying shim");
    if !real.exists() {
        if let Err(e) = fs::rename(target, &real) {
            log(&format!(
                "ensure-shim: rename failed ({e}); copying instead"
            ));
            if let Err(e2) = fs::copy(target, &real) {
                log(&format!("ensure-shim: copy failed: {e2}"));
                return false;
            }
            let _ = fs::remove_file(target);
        }
    }
    match fs::copy(&shim, target) {
        Ok(_) => {
            // Whatever build is installed now needs a matching loader again.
            let _ = fs::remove_file(install_dir().join(".sync-state"));
            log("ensure-shim: shim applied");
            true
        }
        Err(e) => {
            log(&format!("ensure-shim: shim copy failed: {e}"));
            false
        }
    }
}

// ---- taskbar icon ----------------------------------------------------------

/// Where the multi-size ICO lives. `%LOCALAPPDATA%\InfCord` survives a Phoenix
/// update; the app folder does not.
fn icon_path() -> Option<PathBuf> {
    let installed = install_dir().join("discord.ico");
    if installed.exists() {
        return Some(installed);
    }
    let beside_app = default_target().parent()?.join("discord.ico");
    if beside_app.exists() {
        return Some(beside_app);
    }
    None
}

struct IconState {
    big: usize,
    small: usize,
    /// HWNDs already stamped. Windows does not hand our HICON back through
    /// WM_GETICON (cross-process icons are marshalled into the target), so the
    /// window list is the only reliable "done" marker.
    done: Vec<usize>,
}

#[repr(C)]
struct FindWindow {
    pid: u32,
    hwnd: usize,
}

/// Electron/Chromium class check: Phoenix's main window is `Zed::Window`,
/// vanilla Discord is `Chrome_WidgetWin_1`. Matching on the class keeps the
/// stamp off a normal Discord install even when one is running.
extern "system" fn enum_window_cb(hwnd: HANDLE, lparam: isize) -> i32 {
    let ctx = unsafe { &mut *(lparam as *mut FindWindow) };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid != ctx.pid {
        return 1;
    }
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), 128) };
    if n <= 0 {
        return 1;
    }
    let class = String::from_utf16_lossy(&buf[..n as usize]);
    if !class.starts_with("Zed::") {
        return 1;
    }
    ctx.hwnd = hwnd as usize;
    0
}

/// The Phoenix `app` folder, owned by a local so callers can borrow it.
fn icon_target_dir() -> Option<PathBuf> {
    let target = default_target();
    target.parent().map(|p| p.to_path_buf())
}

fn find_main_window(pid: u32) -> Option<HANDLE> {
    let mut ctx = FindWindow { pid, hwnd: 0 };
    unsafe {
        EnumWindows(enum_window_cb, &mut ctx as *mut FindWindow as isize);
    }
    if ctx.hwnd == 0 {
        None
    } else {
        Some(ctx.hwnd as HANDLE)
    }
}

/// Keep the Discord mark on the Phoenix taskbar button.
///
/// The client's window normally resolves its icon from its own resources, but a
/// window created through the shim can come up without one ??? Windows then paints
/// the generic page glyph and keeps that result for the life of the window.
/// `WM_SETICON` puts our ICO on the HWND instead. The handle belongs to this
/// process, so the stamp has to come from a process that lives as long as the
/// client: the watchdog.
fn icon_tick(state: &mut IconState) {
    if state.big == 0 {
        if let Some(ref p) = icon_path() {
            let w = wide_os(p.as_os_str());
            let big = unsafe {
                LoadImageW(
                    std::ptr::null_mut(),
                    w.as_ptr(),
                    IMAGE_ICON,
                    32,
                    32,
                    LR_LOADFROMFILE,
                )
            };
            let small = unsafe {
                LoadImageW(
                    std::ptr::null_mut(),
                    w.as_ptr(),
                    IMAGE_ICON,
                    16,
                    16,
                    LR_LOADFROMFILE,
                )
            };
            if !big.is_null() {
                state.big = big as usize;
                // A missing 16px entry still leaves the big icon usable.
                state.small = small as usize;
                log(&format!("icon: loaded {}", p.display()));
            } else {
                log(&format!("icon: could not load {}", p.display()));
            }
        }
    }
    if state.big == 0 {
        // No ICO on disk: take the pair straight out of the client's resources.
        let Some(dir) = icon_target_dir() else { return };
        let real = dir.join("Discord.real.exe");
        if !real.exists() {
            return;
        }
        let w = wide_os(real.as_os_str());
        let mut big: HANDLE = std::ptr::null_mut();
        let mut small: HANDLE = std::ptr::null_mut();
        let got = unsafe { ExtractIconExW(w.as_ptr(), 0, &mut big, &mut small, 1) };
        if got > 0 && !big.is_null() {
            state.big = big as usize;
            state.small = small as usize;
            log("icon: extracted from Discord.real.exe");
        } else {
            return;
        }
    }
    let dir = match default_target().parent() {
        Some(d) => d.to_path_buf(),
        None => return,
    };
    let real = dir.join("Discord.real.exe");
    if !real.exists() {
        return;
    }
    for pid in pids_running_image(&real, &["Discord.real.exe"]) {
        let Some(hwnd) = find_main_window(pid) else {
            continue;
        };
        let key = hwnd as usize;
        if state.done.contains(&key) {
            continue;
        }
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG, state.big as isize);
        }
        if state.small != 0 {
            unsafe {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL, state.small as isize);
            }
        }
        state.done.push(key);
        log(&format!("icon: stamped taskbar button of pid {pid}"));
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

/// Build a CREATE_UNICODE_ENVIRONMENT block: `KEY=VALUE\0` pairs and a final
/// `\0`. `extra` overrides or adds to this process's own environment.
fn build_env_block(extra: &[(OsString, OsString)]) -> Vec<u16> {
    let mut map: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    for (k, v) in extra {
        map.insert(k.clone(), v.clone());
    }
    let mut out = Vec::new();
    for (k, v) in map {
        let mut line = k.to_string_lossy().into_owned();
        line.push('=');
        line.push_str(&v.to_string_lossy());
        out.extend(line.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

/// Start `real` (optionally suspended + injected) and return the new pid plus
/// whether the injection took. `extra_env` replaces those variables in the
/// child's environment (`LIBDISCORD_DATA_DIR` picks a separate data root).
fn start_real_with_env(
    real: &Path,
    args: &[OsString],
    inject: bool,
    dll: &Path,
    abort_on_fail: bool,
    extra_env: &[(OsString, OsString)],
) -> Option<(u32, bool)> {
    let mut cmd = build_cmdline(real, args);
    let cwd = real
        .parent()
        .map(|p| wide_os(p.as_os_str()))
        .unwrap_or_else(|| wide("."));
    let app = wide_os(real.as_os_str());
    let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<StartupInfoW>() as u32;
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
    let mut flags = if inject { CREATE_SUSPENDED } else { 0 };
    let env_block = if extra_env.is_empty() {
        Vec::new()
    } else {
        flags |= CREATE_UNICODE_ENVIRONMENT;
        build_env_block(extra_env)
    };
    let env_ptr: *mut c_void = if env_block.is_empty() {
        std::ptr::null_mut()
    } else {
        env_block.as_ptr() as *mut c_void
    };
    // Capture the child's stdout/stderr (the injected runtime's whole log,
    // including Rust panic messages) into the debug folder. Without this the
    // runtime's stderr goes nowhere when launched from the shim.
    let runtime_log = debug_log_dir().join("runtime.log");
    let log_h = open_inheritable_log(&runtime_log);
    let mut inherit: i32 = 0;
    if !log_h.is_null() {
        si.dwFlags |= STARTF_USESTDHANDLES;
        si.hStdInput = std::ptr::null_mut();
        si.hStdOutput = log_h;
        si.hStdError = log_h;
        inherit = 1;
        log(&format!(
            "runtime log: {} (requested {})",
            runtime_log.display(),
            real.display()
        ));
    } else {
        log(&format!(
            "runtime log unavailable at {} (err {})",
            runtime_log.display(),
            unsafe { GetLastError() }
        ));
    }
    let ok = unsafe {
        CreateProcessW(
            app.as_ptr(),
            cmd.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inherit,
            flags,
            env_ptr,
            cwd.as_ptr(),
            &mut si,
            &mut pi,
        )
    };
    if !log_h.is_null() {
        unsafe {
            CloseHandle(log_h);
        }
    }
    if ok == 0 {
        log(&format!(
            "CreateProcessW failed (err {}) for {}",
            unsafe { GetLastError() },
            real.display()
        ));
        return None;
    }
    let pid = pi.dwProcessId;
    let mut injected = false;
    if inject {
        // The process is still suspended here: patch the Phoenix read guard
        // before the first instruction runs.
        unsafe {
            patch_voice_message_crash(pi.hProcess);
        }
        injected = unsafe { inject_apc(pi.hProcess, pi.hThread, dll) };
        if !injected {
            if abort_on_fail {
                unsafe {
                    TerminateProcess(pi.hProcess, 0);
                    WaitForSingleObject(pi.hProcess, 5000);
                }
            } else {
                // The thread is still suspended; let Phoenix run unpatched
                // rather than hang.
                unsafe {
                    ResumeThread(pi.hThread);
                }
            }
        }
    }
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Some((pid, injected))
}

/// Start `real` (optionally suspended + injected) and return whether we injected.
/// `abort_on_fail` kills the just-started process instead of resuming it, so the
/// caller can roll the loader back and start once more.
fn start_real(
    real: &Path,
    args: &[OsString],
    inject: bool,
    dll: &Path,
    abort_on_fail: bool,
) -> bool {
    start_real_with_env(real, args, inject, dll, abort_on_fail, &[])
        .map(|(_, injected)| injected)
        .unwrap_or(false)
}

// ---- loader sync -----------------------------------------------------------

fn stat_key(real: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(real).ok()?;
    let mtime = m
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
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
    let Some((ts, size, mtime)) = read_sync_state(state) else {
        return true;
    };
    let Some((now_size, now_mtime)) = stat_key(real) else {
        return false;
    };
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
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
    ])
    .arg(&script)
    .args(["-Stage", "sync"])
    .stdin(Stdio::null())
    .creation_flags(CREATE_NO_WINDOW);
    // Mirror the sync stage's console output into the debug folder too.
    let sync_log_path = debug_log_dir().join("install-sync.log");
    let sync_out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&sync_log_path)
        .ok();
    match sync_out {
        Some(f) => {
            match f.try_clone() {
                Ok(f2) => {
                    cmd.stdout(Stdio::from(f));
                    cmd.stderr(Stdio::from(f2));
                }
                Err(_) => {
                    cmd.stdout(Stdio::from(f));
                    cmd.stderr(Stdio::null());
                }
            };
        }
        None => {
            cmd.stdout(Stdio::null());
            cmd.stderr(Stdio::null());
        }
    }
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

// ---- watchdog --------------------------------------------------------------

/// The watchdog writes this once a second while it lives. The shim and the
/// launcher use it to tell "a watchdog exists" from "the Run key silently
/// failed", without needing command lines.
fn watchdog_heartbeat_path() -> PathBuf {
    install_dir().join(".watch-heartbeat")
}

fn watchdog_alive() -> bool {
    let fresh = fs::metadata(watchdog_heartbeat_path())
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| now_secs().saturating_sub(d.as_secs()) < 15)
        .unwrap_or(false);
    fresh
}

/// Start the watchdog if nobody else has. The taskbar-icon stamp lives in that
/// process, so a launch without one leaves the button as the shell drew it.
fn ensure_watchdog() {
    if watchdog_alive() {
        return;
    }
    let exe = install_dir().join("InfCord.exe");
    if !exe.exists() {
        log("watchdog: no InfCord.exe in the install dir");
        return;
    }
    match Command::new(&exe)
        .arg("--watch")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(_) => log("watchdog: started by the launcher"),
        Err(e) => log(&format!("watchdog: spawn failed: {e}")),
    }
}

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
    // Size is enough: the shim is ~300 KB, the vanilla client is hundreds of
    // MB, so a rebuild never looks like an already-applied shim.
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

// ---- extra windows ---------------------------------------------------------

/// `%LOCALAPPDATA%\DiscordPhoenix\sunbird\storage\MultiPhoenix.json`, the file
/// the MultiPhoenix plugin writes its request into.
fn multi_request_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(base)
        .join("DiscordPhoenix")
        .join("sunbird")
        .join("storage")
        .join("MultiPhoenix.json")
}

fn extras_path() -> PathBuf {
    install_dir().join("extras.txt")
}

fn read_extras() -> Vec<u32> {
    fs::read_to_string(extras_path())
        .map(|text| text.lines().filter_map(|l| l.trim().parse().ok()).collect())
        .unwrap_or_default()
}

fn write_extras(pids: &[u32]) {
    let text = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let _ = fs::write(extras_path(), text);
}

fn pid_alive(pid: u32) -> bool {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return false;
    }
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(h, &mut code) };
    unsafe {
        CloseHandle(h);
    }
    ok != 0 && code == STILL_ACTIVE
}

fn kill_pid(pid: u32) {
    let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if h.is_null() {
        return;
    }
    unsafe {
        TerminateProcess(h, 0);
        WaitForSingleObject(h, 3000);
        CloseHandle(h);
    }
}

/// Read a `"key": "value"` string field from a JSON fragment.
fn json_str(scope: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let at = scope.find(&pat)?;
    let after = &scope[at + pat.len()..];
    let colon = after.find(':')?;
    let after = &after[colon + 1..];
    let quote = after.find('"')?;
    let rest = &after[quote + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

/// Launch one more Phoenix window, suspended and injected like the main one.
/// `mode == "other"` gives it `%LOCALAPPDATA%\InfCord\accounts\alternate` as its
/// data root (`LIBDISCORD_DATA_DIR`), so it starts signed out and can hold
/// another account without touching the main session.
fn spawn_extra(mode: &str) -> Option<u32> {
    let real = default_target().parent()?.join("Discord.real.exe");
    let dll = payload_path();
    if !real.exists() || !dll.exists() {
        log(&format!(
            "multi: missing {} or {}",
            real.display(),
            dll.display()
        ));
        return None;
    }
    let mut extra: Vec<(OsString, OsString)> = Vec::new();
    if mode == "other" {
        let dir = install_dir().join("accounts").join("alternate");
        let _ = fs::create_dir_all(&dir);
        extra.push((OsString::from("LIBDISCORD_DATA_DIR"), dir.into_os_string()));
    }
    let args = vec![OsString::from("--multi-instance")];
    let (pid, injected) = start_real_with_env(&real, &args, true, &dll, false, &extra)?;
    log(&format!(
        "multi: spawned pid {} mode={} injected={}",
        pid, mode, injected
    ));
    Some(pid)
}

/// One second of multi-window bookkeeping: act on a new plugin request, drop
/// dead PIDs, and close extras once the main window is gone.
fn multi_tick(last_id: &mut Option<String>, missing_ticks: &mut u32, first_tick: &mut bool) {
    if let Ok(text) = fs::read_to_string(multi_request_path()) {
        if let Some(at) = text.find("\"request\"") {
            let scope = &text[at..];
            if let Some(id) = json_str(scope, "id") {
                let known = last_id.clone();
                if known.as_deref() != Some(id.as_str()) {
                    // A request already on disk before the watchdog's first
                    // tick is adopted, not replayed.
                    if !*first_tick {
                        let mode = json_str(scope, "mode").unwrap_or_else(|| "same".to_owned());
                        if let Some(pid) = spawn_extra(&mode) {
                            let mut extras = read_extras();
                            extras.push(pid);
                            write_extras(&extras);
                        }
                    }
                    *last_id = Some(id.clone());
                    let _ = fs::write(install_dir().join(".multi-last"), &id);
                }
            }
        }
    }
    *first_tick = false;

    let mut extras = read_extras();
    let before = extras.len();
    extras.retain(|pid| pid_alive(*pid));
    if extras.len() != before {
        write_extras(&extras);
    }
    if extras.is_empty() {
        *missing_ticks = 0;
        return;
    }
    let real = default_target()
        .parent()
        .map(|p| p.join("Discord.real.exe"));
    let Some(real) = real else { return };
    let running = pids_running_image(&real, &["Discord.real.exe"]);
    let main_alive = running.iter().any(|pid| !extras.contains(pid));
    if main_alive {
        *missing_ticks = 0;
        return;
    }
    // Grace period: a relaunch or update swaps the main process for a moment.
    *missing_ticks += 1;
    if *missing_ticks >= 6 {
        for pid in &extras {
            kill_pid(*pid);
        }
        log("multi: main window closed; closed extra windows");
        write_extras(&[]);
        *missing_ticks = 0;
    }
}

fn run_watch() -> ! {
    log("watchdog started");
    std::thread::spawn(|| {
        let mut last_id = fs::read_to_string(install_dir().join(".multi-last"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let mut missing_ticks = 0u32;
        let mut first_tick = true;
        loop {
            multi_tick(&mut last_id, &mut missing_ticks, &mut first_tick);
            let _ = fs::write(watchdog_heartbeat_path(), now_secs().to_string());
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    // Taskbar icon: fast cadence, because the button is painted blank the
    // moment the window appears and Windows keeps that result per window.
    std::thread::spawn(|| {
        let mut state = IconState { big: 0, small: 0, done: Vec::new() };
        loop {
            icon_tick(&mut state);
            std::thread::sleep(Duration::from_secs(1));
        }
    });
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
    log(&format!(
        "shim: {} -> {} (inject={})",
        cur.display(),
        real.display(),
        inject
    ));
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
        log(if injected {
            "shim: injected, Phoenix resumed"
        } else {
            "shim: injection failed; launched unpatched"
        });
    }
    // The icon stamp and the re-shim loop live in the watchdog; make sure one
    // is running even if the logon entry never fired on this machine.
    ensure_watchdog();
    std::process::exit(0);
}

fn run_launcher() -> ! {
    let mut args = std::env::args_os().skip(1).peekable();

    if args.peek().is_some_and(|a| a == OsStr::new("--pid")) {
        args.next();
        let pid: u32 = args
            .next()
            .and_then(|s| s.to_str().and_then(|x| x.parse().ok()))
            .unwrap_or_else(|| std::process::exit(2));
        let dll = args.next().map(PathBuf::from).unwrap_or_else(payload_path);
        log(&format!("inject into pid {} with {}", pid, dll.display()));
        let h = unsafe { OpenProcess(0x001F_FFFF, 0, pid) };
        if h.is_null() {
            log(&format!("OpenProcess failed (err {})", unsafe {
                GetLastError()
            }));
            std::process::exit(3);
        }
        let ok = unsafe { inject_remote(h, &dll) };
        unsafe {
            CloseHandle(h);
        }
        std::process::exit(if ok { 0 } else { 4 });
    }

    let mut no_kill = false;
    while args.peek().is_some_and(|a| a == OsStr::new("--no-kill")) {
        args.next();
        no_kill = true;
    }

    let target = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(default_target);

    // A Phoenix update swaps the vanilla client back in at app\Discord.exe.
    // Close whatever runs there first, re-shim, and only then launch, so the
    // permanent patch survives the update even when the watchdog has not
    // reached it yet.
    let is_app_path = target
        .file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("Discord.exe"))
        .unwrap_or(false);
    if is_app_path {
        if !no_kill {
            close_running_phoenix(&target);
        }
        ensure_shim(&target);
    }

    if is_shim_target(&target) {
        log("target is the shim; launching it");
        start_real(&target, &[], false, &payload_path(), false);
        ensure_watchdog();
        std::process::exit(0);
    }

    let dll = args.next().map(PathBuf::from).unwrap_or_else(payload_path);
    log(&format!(
        "launcher: target {} payload {}",
        target.display(),
        dll.display()
    ));
    if !target.exists() || !dll.exists() {
        log("launcher: target or payload missing");
        std::process::exit(2);
    }

    if !no_kill {
        close_running_phoenix(&target);
    }

    let injected = start_real(&target, &[], true, &dll, false);
    log(if injected {
        "launcher: injected, Phoenix resumed"
    } else {
        "launcher: injection failed"
    });
    ensure_watchdog();
    std::process::exit(if injected { 0 } else { 4 });
}

fn main() {
    // Own panics also land in the shim log + debug folder instead of vanishing
    // on a windows-subsystem process.
    std::panic::set_hook(Box::new(|info| {
        log(&format!("launcher panic: {info}"));
    }));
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


