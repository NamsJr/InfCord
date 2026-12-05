// language: Rust, file: payload/src/gui.rs
// InfCord integrated overlay: a Discord-styled, frameless settings page that
// docks onto the host (Phoenix) window. Left sidebar has a "USER SETTINGS" list
// with an InfCord entry; the right pane has the Settings and Plugins tabs.
// Pure user32/gdi32 FFI, no crates. Toggles persist to
// %LOCALAPPDATA%\InfCord\config.ini. Toggle with Ctrl+Shift+I, close with the X.
#![allow(non_snake_case, non_camel_case_types, static_mut_refs)]

use std::ffi::{c_void, OsStr};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HICON = *mut c_void;
type HCURSOR = *mut c_void;
type HBRUSH = *mut c_void;
type HFONT = *mut c_void;
type HMENU = *mut c_void;
type HDC = *mut c_void;
type HGDIOBJ = *mut c_void;
type LRESULT = isize;
type WPARAM = usize;
type LPARAM = isize;

const WS_POPUP: u32 = 0x80000000;
const WS_VISIBLE: u32 = 0x10000000;
const WS_EX_TOPMOST: u32 = 0x00000008;
const WS_EX_TOOLWINDOW: u32 = 0x00000080;
const CW_USEDEFAULT: i32 = -2147483648i32;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_TIMER: u32 = 0x0113;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_KEYDOWN: u32 = 0x0100;
const WM_DESTROY: u32 = 0x0002;
const WM_HOTKEY: u32 = 0x0312;
const WM_CLOSE: u32 = 0x0010;
const GWLP_USERDATA: i32 = -21;
const HWND_TOPMOST: isize = -1;
const SWP_NOACTIVATE: u32 = 0x0010;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const VK_I: u32 = 0x49;
const VK_ESCAPE: u32 = 0x1B;
const TRANSPARENT_BK: i32 = 1;
const DEFAULT_CHARSET: u32 = 1;
const CLEARTYPE_QUALITY: u32 = 5;

// COLORREF = 0x00BBGGRR
const C_SIDEBAR: u32 = 0x00312D2B; // #2B2D31
const C_CONTENT: u32 = 0x00383331; // #313338
const C_TEXT: u32 = 0x00E1DEDB; // #DBDEE1
const C_MUTED: u32 = 0x00A49B94; // #949BA4
const C_SEL: u32 = 0x00494240; // #404249
const C_ACCENT: u32 = 0x00F2413A; // #5865F2
const C_GREEN: u32 = 0x005AA523; // #23A55A
const C_GRAY: u32 = 0x004A3F3E; // #3E3F4A-ish track
const C_WHITE: u32 = 0x00FFFFFF;

#[repr(C)]
#[derive(Clone, Copy)]
struct RECT { left: i32, top: i32, right: i32, bottom: i32 }

#[repr(C)]
struct POINT { x: i32, y: i32 }

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    fErase: i32,
    rcPaint: RECT,
    fRestore: i32,
    fIncUpdate: i32,
    rgbReserved: [u8; 32],
}

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfnWndProc: extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: HICON,
    hCursor: HCURSOR,
    hbrBackground: HBRUSH,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: WPARAM,
    lParam: LPARAM,
    time: u32,
    pt_x: i32,
    pt_y: i32,
    lPrivate: u32,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(c: *const WNDCLASSW) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32,
        x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HMENU,
        inst: HINSTANCE, param: *mut c_void) -> HWND;
    fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    fn ShowWindow(h: HWND, cmd: i32) -> i32;
    fn UpdateWindow(h: HWND) -> i32;
    fn GetMessageW(m: *mut MSG, h: HWND, min: u32, max: u32) -> i32;
    fn TranslateMessage(m: *const MSG) -> i32;
    fn DispatchMessageW(m: *const MSG) -> LRESULT;
    fn SetWindowLongPtrW(h: HWND, idx: i32, v: isize) -> isize;
    fn GetWindowLongPtrW(h: HWND, idx: i32) -> isize;
    fn PostQuitMessage(code: i32);
    fn InvalidateRect(h: HWND, r: *const RECT, erase: i32) -> i32;
    fn SetTimer(h: HWND, id: usize, ms: u32, f: *mut c_void) -> usize;
    fn KillTimer(h: HWND, id: usize) -> i32;
    fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn RegisterHotKey(h: HWND, id: i32, mods: u32, vk: u32) -> i32;
    fn UnregisterHotKey(h: HWND, id: i32) -> i32;
    fn EnumWindows(cb: extern "system" fn(HWND, LPARAM) -> i32, l: LPARAM) -> i32;
    fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    fn IsWindowVisible(h: HWND) -> i32;
    fn IsWindow(h: HWND) -> i32;
    fn GetWindowTextW(h: HWND, buf: *mut u16, n: i32) -> i32;
    fn GetClientRect(h: HWND, r: *mut RECT) -> i32;
    fn GetWindowRect(h: HWND, r: *mut RECT) -> i32;
    fn ClientToScreen(h: HWND, p: *mut POINT) -> i32;
    fn LoadCursorW(inst: HINSTANCE, name: *const u16) -> HCURSOR;
}

#[link(name = "gdi32")]
extern "system" {
    fn BeginPaint(h: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(h: HWND, ps: *const PAINTSTRUCT) -> i32;
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn FillRect(hdc: HDC, r: *const RECT, b: HBRUSH) -> i32;
    fn DeleteObject(o: HGDIOBJ) -> i32;
    fn SelectObject(hdc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    fn SetTextColor(hdc: HDC, c: u32) -> u32;
    fn SetBkMode(hdc: HDC, m: i32) -> i32;
    fn CreateFontW(ch: i32, cw: i32, esc: i32, ori: i32, weight: i32, italic: u32,
        under: u32, strike: u32, charset: u32, outp: u32, clipp: u32, qual: u32,
        pitch: u32, face: *const u16) -> HFONT;
    fn TextOutW(hdc: HDC, x: i32, y: i32, s: *const u16, c: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn GetCurrentProcessId() -> u32;
}

fn w(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

static OVERLAY: AtomicIsize = AtomicIsize::new(0);
static HOST: AtomicIsize = AtomicIsize::new(0);

// ---------------------------------------------------------------- config
const PLUGINS: &[&str] = &[
    "Message Logger",
    "Hide Attachments",
    "Theme Editor",
    "No Track",
    "Custom Timestamps",
    "Better Embeds",
];

struct State { open_on_launch: bool, verbose: bool, plugins: Vec<bool>, tab: i32 }

impl State {
    fn load() -> State {
        let mut s = State { open_on_launch: true, verbose: false,
            plugins: vec![false; PLUGINS.len()], tab: 0 };
        if let Ok(text) = fs::read_to_string(cfg_path()) {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    let on = v.trim() == "1" || v.trim().eq_ignore_ascii_case("true");
                    let k = k.trim();
                    if k == "open_on_launch" { s.open_on_launch = on; }
                    else if k == "verbose" { s.verbose = on; }
                    else if let Some(rest) = k.strip_prefix("plugin.") {
                        if let Ok(i) = rest.parse::<usize>() {
                            if i < s.plugins.len() { s.plugins[i] = on; }
                        }
                    }
                }
            }
        }
        s
    }
    fn save(&self) {
        let mut out = String::new();
        out.push_str(&format!("open_on_launch={}\n", self.open_on_launch as u8));
        out.push_str(&format!("verbose={}\n", self.verbose as u8));
        for (i, on) in self.plugins.iter().enumerate() {
            out.push_str(&format!("plugin.{}={}\n", i, *on as u8));
        }
        let _ = fs::write(cfg_path(), out);
    }
}

fn cfg_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    let dir = PathBuf::from(base).join("InfCord");
    let _ = fs::create_dir_all(&dir);
    dir.join("config.ini")
}

struct App { state: State }

// ------------------------------------------------------------- drawing
unsafe fn fill(hdc: HDC, r: RECT, color: u32) {
    let b = CreateSolidBrush(color);
    FillRect(hdc, &r, b);
    DeleteObject(b);
}

unsafe fn text(hdc: HDC, font: HFONT, color: u32, x: i32, y: i32, s: &str) {
    let old = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT_BK);
    let u: Vec<u16> = s.encode_utf16().collect();
    TextOutW(hdc, x, y, u.as_ptr(), u.len() as i32);
    SelectObject(hdc, old);
}

unsafe fn font(size: i32, weight: i32) -> HFONT {
    let face = w("Segoe UI");
    CreateFontW(size, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, 0, 0,
        CLEARTYPE_QUALITY, 0, face.as_ptr())
}

unsafe fn toggle_switch(hdc: HDC, x: i32, y: i32, on: bool) {
    fill(hdc, RECT { left: x, top: y, right: x + 40, bottom: y + 20 },
        if on { C_GREEN } else { C_GRAY });
    let kx = if on { x + 22 } else { x + 2 };
    fill(hdc, RECT { left: kx, top: y + 2, right: kx + 16, bottom: y + 18 }, C_WHITE);
}

fn sidebar_w(cw: i32) -> i32 {
    let w = (cw as f32 * 0.28) as i32;
    w.clamp(240, 380)
}

fn in_rect(x: i32, y: i32, rx: i32, ry: i32, rw: i32, rh: i32) -> bool {
    x >= rx && x < rx + rw && y >= ry && y < ry + rh
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let cw = rc.right;
    let ch = rc.bottom;
    if cw <= 0 || ch <= 0 { EndPaint(hwnd, &ps); return; }

    let sw = sidebar_w(cw);

    // backgrounds
    fill(hdc, RECT { left: 0, top: 0, right: cw, bottom: ch }, C_CONTENT);
    fill(hdc, RECT { left: 0, top: 0, right: sw, bottom: ch }, C_SIDEBAR);

    let f_small = font(-13, 600);
    let f_body = font(-14, 400);
    let f_title = font(-15, 600);
    let f_head = font(-11, 700);

    // ---- sidebar
    text(hdc, f_head, C_MUTED, 20, 22, "USER SETTINGS");
    // divider under header
    fill(hdc, RECT { left: 12, top: 46, right: sw - 12, bottom: 48 }, 0x00403C3A);

    let cats = ["Account", "Profile", "Devices", "Privacy & Safety",
        "Authorized Apps", "Connections", "Friend Requests", "InfCord", "Advanced"];
    let mut y = 62;
    for (i, name) in cats.iter().enumerate() {
        let row = RECT { left: 8, top: y - 4, right: sw - 8, bottom: y + 28 };
        if *name == "InfCord" {
            fill(hdc, row, C_SEL);
            text(hdc, f_title, C_ACCENT, 24, y, name);
        } else {
            text(hdc, f_body, C_TEXT, 24, y, name);
        }
        let _ = i;
        y += 34;
    }

    // ---- right pane
    let px = sw + 32;
    // tabs
    let tab_active = if let Ok(ptr) = {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if p.is_null() { Err(()) } else { Ok(p) }
    } { Ok::<*mut App, ()>(ptr) } else { Err(()) };
    let tab = match tab_active { Ok(p) => (*p).state.tab, Err(_) => 0 };

    text(hdc, f_title, if tab == 0 { C_TEXT } else { C_MUTED }, px, 22, "Settings");
    text(hdc, f_title, if tab == 1 { C_TEXT } else { C_MUTED }, px + 108, 22, "Plugins");
    let ux = if tab == 0 { px } else { px + 108 };
    fill(hdc, RECT { left: ux, top: 48, right: ux + 64, bottom: 51 }, C_ACCENT);
    fill(hdc, RECT { left: sw + 1, top: 0, right: sw + 2, bottom: ch }, 0x00282422);

    // close X
    text(hdc, f_title, C_MUTED, cw - 40, 18, "X");

    // content
    if tab == 0 {
        text(hdc, f_body, C_TEXT, px, 104, "Open InfCord panel on launch");
        toggle_switch(hdc, cw - 84, 100,
            match tab_active { Ok(p) => (*p).state.open_on_launch, Err(_) => false });
        text(hdc, f_body, C_TEXT, px, 154, "Verbose logging");
        toggle_switch(hdc, cw - 84, 150,
            match tab_active { Ok(p) => (*p).state.verbose, Err(_) => false });
        text(hdc, f_small, C_MUTED, px, 210,
            "InfCord native overlay - toggled with Ctrl+Shift+I");
    } else {
        for (i, name) in PLUGINS.iter().enumerate() {
            let yy = 104 + (i as i32) * 46;
            text(hdc, f_body, C_TEXT, px, yy, name);
            let on = match tab_active { Ok(p) => (&(*p).state.plugins)[i], Err(_) => false };
            toggle_switch(hdc, cw - 84, yy - 4, on);
        }
    }

    let _ = f_small;
    DeleteObject(f_small as HGDIOBJ);
    DeleteObject(f_body as HGDIOBJ);
    DeleteObject(f_title as HGDIOBJ);
    DeleteObject(f_head as HGDIOBJ);

    EndPaint(hwnd, &ps);
}

// ------------------------------------------------------------- host finder
static mut FOUND: isize = 0;
static mut FOUND_AREA: i64 = -1;

extern "system" fn enum_cb(h: HWND, _l: LPARAM) -> i32 {
    unsafe {
        if h as isize == OVERLAY.load(Ordering::Relaxed) { return 1; }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid != GetCurrentProcessId() || IsWindowVisible(h) == 0 { return 1; }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), 256);
        if n <= 0 { return 1; }
        let mut rc: RECT = std::mem::zeroed();
        GetWindowRect(h, &mut rc);
        let area = ((rc.right - rc.left) as i64) * ((rc.bottom - rc.top) as i64);
        if area > FOUND_AREA { FOUND_AREA = area; FOUND = h as isize; }
    }
    1
}

unsafe fn discover_host() -> isize {
    FOUND = 0;
    FOUND_AREA = -1;
    EnumWindows(enum_cb, 0);
    FOUND
}

unsafe fn sync_to_host(hwnd: HWND) {
    let mut host = HOST.load(Ordering::Relaxed);
    if host == 0 || IsWindow(host as HWND) == 0 {
        host = discover_host();
        if host == 0 { return; }
        HOST.store(host, Ordering::Relaxed);
    }
    if IsWindowVisible(hwnd) == 0 { return; }
    let mut rcc: RECT = std::mem::zeroed();
    GetClientRect(host as HWND, &mut rcc);
    let w = rcc.right;
    let h = rcc.bottom;
    if w <= 0 || h <= 0 { return; }
    let mut pt = POINT { x: 0, y: 0 };
    ClientToScreen(host as HWND, &mut pt);
    SetWindowPos(hwnd, HWND_TOPMOST as HWND, pt.x, pt.y, w, h, SWP_NOACTIVATE);
}

// --------------------------------------------------------------- wndproc
fn app_of(hwnd: HWND) -> *mut App {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => { paint(hwnd); return 0; }
            WM_ERASEBKGND => return 1,
            WM_TIMER => { sync_to_host(hwnd); return 0; }
            WM_HOTKEY => {
                if IsWindowVisible(hwnd) != 0 { ShowWindow(hwnd, SW_HIDE); }
                else { sync_to_host(hwnd); ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
                return 0;
            }
            WM_CLOSE => { ShowWindow(hwnd, SW_HIDE); return 0; }
            WM_KEYDOWN => {
                if wp as u32 == VK_ESCAPE { ShowWindow(hwnd, SW_HIDE); return 0; }
            }
            WM_LBUTTONDOWN => {
                let x = (lp & 0xffff) as i16 as i32;
                let y = ((lp >> 16) & 0xffff) as i16 as i32;
                let p = app_of(hwnd);
                if !p.is_null() {
                    let app = &mut *p;
                    let mut rc: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rc);
                    let cw = rc.right;
                    let sw = sidebar_w(cw);
                    let px = sw + 32;
                    if in_rect(x, y, cw - 52, 12, 40, 32) {
                        ShowWindow(hwnd, SW_HIDE);
                    } else if x >= sw {
                        if in_rect(x, y, px - 8, 14, 100, 40) {
                            app.state.tab = 0; InvalidateRect(hwnd, std::ptr::null(), 1);
                        } else if in_rect(x, y, px + 100, 14, 100, 40) {
                            app.state.tab = 1; InvalidateRect(hwnd, std::ptr::null(), 1);
                        } else if app.state.tab == 0 {
                            if in_rect(x, y, px - 8, 92, cw - sw, 44) {
                                app.state.open_on_launch = !app.state.open_on_launch;
                                app.state.save(); InvalidateRect(hwnd, std::ptr::null(), 1);
                            } else if in_rect(x, y, px - 8, 142, cw - sw, 44) {
                                app.state.verbose = !app.state.verbose;
                                app.state.save(); InvalidateRect(hwnd, std::ptr::null(), 1);
                            }
                        } else {
                            for i in 0..PLUGINS.len() {
                                let yy = 92 + (i as i32) * 46;
                                if in_rect(x, y, px - 8, yy, cw - sw, 44) {
                                    app.state.plugins[i] = !app.state.plugins[i];
                                    app.state.save(); InvalidateRect(hwnd, std::ptr::null(), 1);
                                    break;
                                }
                            }
                        }
                    }
                }
                return 0;
            }
            WM_DESTROY => { PostQuitMessage(0); return 0; }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn ui_thread() {
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let cls_name = w("InfCordOverlay");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: wndproc,
            cbClsExtra: 0, cbWndExtra: 0,
            hInstance: inst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let title = w("InfCord");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls_name.as_ptr(), title.as_ptr(), WS_POPUP,
            100, 100, 960, 640,
            std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null_mut(),
        );
        if hwnd.is_null() { return; }
        OVERLAY.store(hwnd as isize, Ordering::Relaxed);

        let app = Box::into_raw(Box::new(App { state: State::load() }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);

        RegisterHotKey(hwnd, 1, MOD_CONTROL | MOD_SHIFT, VK_I);
        SetTimer(hwnd, 1, 100, std::ptr::null_mut());

        // try to attach right away, then show
        HOST.store(discover_host(), Ordering::Relaxed);
        sync_to_host(hwnd);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnregisterHotKey(hwnd, 1);
    }
}

pub fn run() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.get().is_none() {
        let _ = STARTED.set(());
        ui_thread();
    }
}
