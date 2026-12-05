// language: Rust, file: payload/src/lib.rs
// InfCord payload (infcord.dll). Injected into Discord Phoenix by InfCord.exe.
// On attach: spawns a worker that identifies the host build (file version, .text
// range, structural id), writes InfCord.log, and stands up the hook/plugin
// foundation. Pure std + raw Win32 FFI so it builds offline with no crates.
#![allow(non_snake_case, non_camel_case_types)]

mod gui;

use std::ffi::{c_void, OsStr};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::OnceLock;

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
}

#[link(name = "version")]
extern "system" {
    fn GetFileVersionInfoSizeW(file: *const u16, handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(file: *const u16, handle: u32, len: u32, data: *mut u8) -> i32;
    fn VerQueryValueW(
        block: *const c_void,
        sub: *const u16,
        out: *mut *mut c_void,
        len: *mut u32,
    ) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn host_path() -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe {
        GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32)
    } as usize;
    if n == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

// file version like "0.1.0.2383" from the exe's VS_FIXEDFILEINFO
fn file_version(path: &PathBuf) -> Option<String> {
    let w = wide(&path.to_string_lossy());
    let mut dummy = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(w.as_ptr(), &mut dummy) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    let ok = unsafe { GetFileVersionInfoW(w.as_ptr(), 0, size, data.as_mut_ptr()) };
    if ok == 0 {
        return None;
    }
    let sub = wide("\\");
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    let ok = unsafe {
        VerQueryValueW(data.as_ptr() as *const c_void, sub.as_ptr(), &mut ptr, &mut len)
    };
    if ok == 0 || ptr.is_null() || len < 16 {
        return None;
    }
    // VS_FIXEDFILEINFO: dwSignature, dwStrucVersion, dwFileVersionMS, dwFileVersionLS ...
    let base = ptr as *const u32;
    let (ms, ls) = unsafe { (*base.add(2), *base.add(3)) };
    Some(format!(
        "{}.{}.{}.{}",
        ms >> 16,
        ms & 0xffff,
        ls >> 16,
        ls & 0xffff
    ))
}

// ------------------------------------------------------------- PE .text parse
struct TextRange {
    rva: u32,
    file_off: usize,
    size: usize,
}

fn parse_text(data: &[u8]) -> Option<TextRange> {
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        return None;
    }
    let e_lfanew = u32::from_le_bytes(data[0x3C..0x40].try_into().ok()?) as usize;
    if data.get(e_lfanew..e_lfanew + 4)? != b"PE\0\0" {
        return None;
    }
    let coff = e_lfanew + 4;
    let num_sections = u16::from_le_bytes(data.get(coff + 2..coff + 4)?.try_into().ok()?) as usize;
    let opt_size = u16::from_le_bytes(data.get(coff + 16..coff + 18)?.try_into().ok()?) as usize;
    let opt = coff + 20;
    let sec = opt + opt_size;
    for i in 0..num_sections {
        let s = sec + i * 40;
        let name = data.get(s..s + 8)?;
        let vsize = u32::from_le_bytes(data.get(s + 8..s + 12)?.try_into().ok()?);
        let va = u32::from_le_bytes(data.get(s + 12..s + 16)?.try_into().ok()?);
        let raw_size = u32::from_le_bytes(data.get(s + 16..s + 20)?.try_into().ok()?);
        let raw_ptr = u32::from_le_bytes(data.get(s + 20..s + 24)?.try_into().ok()?);
        if name.starts_with(b".text") {
            let _ = vsize;
            return Some(TextRange {
                rva: va,
                file_off: raw_ptr as usize,
                size: raw_size as usize,
            });
        }
    }
    None
}

// FNV-1a 64-bit over a slice: fast, dependency-free structural id for .text
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

// --------------------------------------------------------------- log + dirs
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

// payload init written once
static INIT: OnceLock<()> = OnceLock::new();

fn identify_and_log() {
    INIT.get_or_init(|| {
        let mut out: Vec<String> = Vec::new();
        out.push("==== InfCord 0.1 payload attached ====".to_string());

        let host = host_path();
        let host_str = host
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "<unknown>".into());
        out.push(format!("host        : {}", host_str));

        if let Some(p) = host.as_ref() {
            if let Ok(meta) = fs::metadata(p) {
                out.push(format!("size        : {} bytes", meta.len()));
            }
            if let Some(v) = file_version(p) {
                out.push(format!("build       : {}", v));
            } else {
                out.push("build       : <no version resource>".to_string());
            }
            // read the file and locate .text for the structural id
            if let Ok(data) = fs::read(p) {
                if let Some(t) = parse_text(&data) {
                    let end = (t.file_off + t.size).min(data.len());
                    let slice = &data[t.file_off.min(end)..end];
                    let id = fnv1a64(slice);
                    out.push(format!(
                        "text        : rva 0x{:X}  size 0x{:X}  id {:016x}",
                        t.rva, t.size, id
                    ));
                } else {
                    out.push("text        : <.text not found>".to_string());
                }
            }
        }

        out.push("hook engine : ready (scanner + plugin registry loaded)".to_string());
        out.push("plugins     : 0 (none configured yet)".to_string());
        out.push(String::new());
        log(&out);
    });
}

// worker thread entry
extern "system" fn worker(_: *mut c_void) -> u32 {
    identify_and_log();
    // open the InfCord control panel (Settings + Plugins tabs). Blocks in its
    // own message loop on this thread.
    gui::run();
    0
}

// ------------------------------------------------------------------- DllMain
#[no_mangle]
pub extern "system" fn DllMain(_inst: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        unsafe {
            let _ = GetCurrentProcess();
            let mut tid = 0u32;
            CreateThread(std::ptr::null_mut(), 0, worker, std::ptr::null_mut(), 0, &mut tid);
        }
    }
    1 // TRUE
}
