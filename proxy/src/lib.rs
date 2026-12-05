// language: Rust, file: proxy/src/lib.rs
// InfCord as a version.dll proxy. Phoenix imports version.dll from its own
// folder first, so dropping this DLL there makes Phoenix load InfCord on every
// normal launch -- no injector, no remote thread, nothing AV flags as injection.
//
// Every version.dll export is forwarded to the real System32\version.dll so the
// app keeps working. On load, a worker identifies the host build and logs it.
#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::{c_void, OsStr};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::OnceLock;

type DWORD = u32;
type BOOL = i32;
type LPCSTR = *const u8;
type LPCWSTR = *const u16;
type LPVOID = *mut c_void;
type LPCVOID = *const c_void;
type PUINT = *mut u32;
type HMODULE = *mut c_void;

// ---------------------------------------------------------------- Win32 FFI
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleFileNameW(h: *mut c_void, buf: *mut u16, n: u32) -> u32;
    fn CreateThread(
        sa: *mut c_void,
        stack: usize,
        start: extern "system" fn(*mut c_void) -> u32,
        param: *mut c_void,
        flags: u32,
        id: *mut u32,
    ) -> *mut c_void;
    fn GetCurrentProcess() -> *mut c_void;
    fn GetSystemDirectoryW(buf: *mut u16, n: u32) -> u32;
    fn LoadLibraryW(path: *const u16) -> HMODULE;
    fn GetProcAddress(module: HMODULE, name: *const u8) -> *mut c_void;
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

// real System32\version.dll, loaded once
fn real_mod() -> usize {
    static M: OnceLock<usize> = OnceLock::new();
    *M.get_or_init(|| unsafe {
        let mut buf = [0u16; 300];
        let n = GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) as usize;
        if n == 0 {
            return 0;
        }
        let mut path = Vec::from(&buf[..n]);
        for c in "\\version.dll".encode_utf16() {
            path.push(c);
        }
        path.push(0);
        LoadLibraryW(path.as_ptr()) as usize
    })
}

// forward an export to the real module by name
macro_rules! forward {
    ($fname:ident ( $($a:ident : $t:ty),* ) -> $r:ty) => {
        #[no_mangle]
        pub extern "system" fn $fname($($a: $t),*) -> $r {
            unsafe {
                type F = extern "system" fn($($t),*) -> $r;
                let m = real_mod();
                if m == 0 { return <$r>::default(); }
                let p = GetProcAddress(m as HMODULE, concat!(stringify!($fname), "\0").as_ptr());
                if p.is_null() { return <$r>::default(); }
                let f: F = std::mem::transmute(p);
                f($($a),*)
            }
        }
    };
}

// -------------------------------------------------- version.dll exports (x64)
forward!(GetFileVersionInfoSizeA(file: LPCSTR, handle: PUINT) -> DWORD);
forward!(GetFileVersionInfoSizeW(file: LPCWSTR, handle: PUINT) -> DWORD);
forward!(GetFileVersionInfoSizeExA(flags: DWORD, file: LPCSTR, handle: PUINT) -> DWORD);
forward!(GetFileVersionInfoSizeExW(flags: DWORD, file: LPCWSTR, handle: PUINT) -> DWORD);

forward!(GetFileVersionInfoA(file: LPCSTR, handle: DWORD, len: DWORD, data: LPVOID) -> BOOL);
forward!(GetFileVersionInfoW(file: LPCWSTR, handle: DWORD, len: DWORD, data: LPVOID) -> BOOL);
forward!(GetFileVersionInfoExA(flags: DWORD, file: LPCSTR, handle: DWORD, len: DWORD, data: LPVOID) -> BOOL);
forward!(GetFileVersionInfoExW(flags: DWORD, file: LPCWSTR, handle: DWORD, len: DWORD, data: LPVOID) -> BOOL);

forward!(VerFindFileA(flags: DWORD, file: LPCSTR, win: LPCSTR, app: LPCSTR, cur: *mut u8, cur_len: PUINT, dest: *mut u8, dest_len: PUINT) -> DWORD);
forward!(VerFindFileW(flags: DWORD, file: LPCWSTR, win: LPCWSTR, app: LPCWSTR, cur: *mut u16, cur_len: PUINT, dest: *mut u16, dest_len: PUINT) -> DWORD);

forward!(VerInstallFileA(flags: DWORD, src: LPCSTR, dest: LPCSTR, src_dir: LPCSTR, dest_dir: LPCSTR, tmp: *mut u8, tmp_len: PUINT) -> DWORD);
forward!(VerInstallFileW(flags: DWORD, src: LPCWSTR, dest: LPCWSTR, src_dir: LPCWSTR, dest_dir: LPCWSTR, tmp: *mut u16, tmp_len: PUINT) -> DWORD);

forward!(VerLanguageNameA(lang: DWORD, out: *mut u8, cch: DWORD) -> DWORD);
forward!(VerLanguageNameW(lang: DWORD, out: *mut u16, cch: DWORD) -> DWORD);

forward!(VerQueryValueA(block: LPCVOID, sub: LPCSTR, out: *mut LPVOID, len: PUINT) -> BOOL);
forward!(VerQueryValueW(block: LPCVOID, sub: LPCWSTR, out: *mut LPVOID, len: PUINT) -> BOOL);

// ---------------------------------------------------- host identification
fn host_path() -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

struct TextRange { rva: u32, file_off: usize, size: usize }

fn parse_text(data: &[u8]) -> Option<TextRange> {
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        return None;
    }
    let e = u32::from_le_bytes(data[0x3C..0x40].try_into().ok()?) as usize;
    if data.get(e..e + 4)? != b"PE\0\0" {
        return None;
    }
    let coff = e + 4;
    let nsec = u16::from_le_bytes(data.get(coff + 2..coff + 4)?.try_into().ok()?) as usize;
    let optsz = u16::from_le_bytes(data.get(coff + 16..coff + 18)?.try_into().ok()?) as usize;
    let sec = coff + 20 + optsz;
    for i in 0..nsec {
        let s = sec + i * 40;
        if data.get(s..s + 8)?.starts_with(b".text") {
            let va = u32::from_le_bytes(data.get(s + 12..s + 16)?.try_into().ok()?);
            let rsz = u32::from_le_bytes(data.get(s + 16..s + 20)?.try_into().ok()?);
            let rp = u32::from_le_bytes(data.get(s + 20..s + 24)?.try_into().ok()?);
            return Some(TextRange { rva: va, file_off: rp as usize, size: rsz as usize });
        }
    }
    None
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn file_version(path: &PathBuf) -> Option<String> {
    let w = wide(&path.to_string_lossy());
    let mut dummy = 0u32;
    let size = GetFileVersionInfoSizeW(w.as_ptr(), &mut dummy);
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    if GetFileVersionInfoW(w.as_ptr(), 0, size, data.as_mut_ptr() as LPVOID) == 0 {
        return None;
    }
    let sub = wide("\\");
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    if VerQueryValueW(data.as_ptr() as LPCVOID, sub.as_ptr(), &mut ptr, &mut len) == 0
        || ptr.is_null()
        || len < 16
    {
        return None;
    }
    let base = ptr as *const u32;
    let (ms, ls) = unsafe { (*base.add(2), *base.add(3)) };
    Some(format!("{}.{}.{}.{}", ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff))
}

fn log_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    let dir = PathBuf::from(base).join("InfCord");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn log(lines: &[String]) {
    let path = log_dir().join("infcord.log");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        for l in lines {
            let _ = writeln!(f, "{}", l);
        }
        let _ = f.flush();
    }
}

fn identify() {
    let mut out = vec!["==== InfCord 0.2 (version.dll proxy, no injection) ====".to_string()];
    let host = host_path();
    out.push(format!(
        "host        : {}",
        host.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "<unknown>".into())
    ));
    if let Some(p) = host.as_ref() {
        if let Ok(m) = fs::metadata(p) {
            out.push(format!("size        : {} bytes", m.len()));
        }
        out.push(format!("build       : {}", file_version(p).unwrap_or_else(|| "<none>".into())));
        if let Ok(data) = fs::read(p) {
            if let Some(t) = parse_text(&data) {
                let end = (t.file_off + t.size).min(data.len());
                let slice = &data[t.file_off.min(end)..end];
                out.push(format!("text        : rva 0x{:X}  size 0x{:X}  id {:016x}", t.rva, t.size, fnv1a64(slice)));
            }
        }
    }
    out.push("mode        : loaded natively as version.dll (no remote thread)".to_string());
    out.push(String::new());
    log(&out);
}

extern "system" fn worker(_: *mut c_void) -> u32 {
    identify();
    0
}

// ------------------------------------------------------------------- DllMain
#[no_mangle]
pub extern "system" fn DllMain(_inst: *mut c_void, reason: u32, _res: *mut c_void) -> i32 {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        unsafe {
            let _ = GetCurrentProcess();
            let mut tid = 0u32;
            CreateThread(std::ptr::null_mut(), 0, worker, std::ptr::null_mut(), 0, &mut tid);
        }
    }
    1
}
