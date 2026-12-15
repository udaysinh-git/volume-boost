//! Volume Boost: a tray slider that raises system volume past 100%.
//!
//! The audio work happens inside Equalizer APO. This app only writes
//! `boost.txt` in Equalizer APO's config folder, which loads our limiter
//! plugin (boost_limiter.dll) with the chosen gain. Equalizer APO notices the
//! file change and reloads on its own.
//!
//! Modes add an EQ curve (Equalizer APO filters, before the plugin) and set
//! how much the plugin compresses.
#![windows_subsystem = "windows"]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW, TTM_SETMAXTIPWIDTH, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const MIN: i32 = 100;
const MAX: i32 = 400;
const MAX_GAIN_DB: f64 = 12.0; // must match the limiter plugin
const PLUGIN: &str = "boost_limiter.dll";

const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_POPUP: u32 = WM_APP + 2;
const TIMER_WRITE: usize = 1;
const TRAY_ID: u32 = 1;
const WM_MOUSELEAVE_: u32 = 0x02A3;

const ID_PRESET: usize = 100; // 100 + percent / 10
const ID_STARTUP: usize = 10;
const ID_DEVICES: usize = 11;
const ID_QUIT: usize = 12;
const ID_MODE: usize = 200; // 200 + mode index

struct Mode {
    name: &'static str,
    tip: &'static str,
    comp: f32,
    punch: f32,
    dir: f32,
    filters: &'static [&'static str],
}

const MODES: [Mode; 5] = [
    Mode { name: "Standard", tip: "Standard (1): plain boost", comp: 0.0, punch: 0.0, dir: 0.0, filters: &[] },
    Mode {
        // Tuned on Valorant footstep recordings (tools/valorant). Steps carry
        // their weight at 100-500 Hz; direction is carried by the game's HRTF,
        // mostly as level and spectral differences above 1 kHz. So: a little
        // body, presence for clarity, Punch to sharpen each step and Dir to
        // push the left/right level difference out about 1.5x (measured: highs
        // 5.0 -> 8.1 dB and 8.5 -> 13.1 dB on two directional clips). Timing
        // between the ears is never touched. Compression stays moderate
        // because Valorant uses step loudness for distance.
        name: "Game",
        tip: "Game (2): Valorant footsteps, sharper and more directional",
        comp: 0.4,
        punch: 0.8,
        dir: 0.75,
        filters: &[
            "Filter: ON HPQ Fc 45 Hz Q 0.71",
            "Filter: ON PK Fc 350 Hz Gain 2.5 dB Q 0.9",
            "Filter: ON PK Fc 3500 Hz Gain 2.5 dB Q 1.0",
            "Filter: ON PK Fc 6500 Hz Gain 2 dB Q 1.2",
            "Filter: ON HSC Fc 12000 Hz Gain -2 dB Q 0.71",
        ],
    },
    Mode {
        name: "Voice",
        tip: "Voice (3): calls and voice chat, clearer speech, even levels",
        comp: 0.8,
        punch: 0.0,
        dir: 0.0,
        filters: &[
            "Filter: ON HPQ Fc 90 Hz Q 0.71",
            "Filter: ON PK Fc 300 Hz Gain -2 dB Q 1.0",
            "Filter: ON PK Fc 2500 Hz Gain 4 dB Q 0.9",
            "Filter: ON HSC Fc 9000 Hz Gain -2 dB Q 0.71",
        ],
    },
    Mode {
        name: "Movie",
        tip: "Movie (4): dialogue lifted, explosions kept in check",
        comp: 0.7,
        punch: 0.0,
        dir: 0.25,
        filters: &[
            "Filter: ON LSC Fc 80 Hz Gain 2 dB Q 0.71",
            "Filter: ON PK Fc 2200 Hz Gain 3 dB Q 0.8",
        ],
    },
    Mode {
        name: "Music",
        tip: "Music (5): a little more bass and air",
        comp: 0.15,
        punch: 0.0,
        dir: 0.0,
        filters: &[
            "Filter: ON LSC Fc 105 Hz Gain 3.5 dB Q 0.71",
            "Filter: ON HSC Fc 10000 Hz Gain 2.5 dB Q 0.71",
        ],
    },
];

const REG_APP: &str = "Software\\VolumeBoost";
const REG_RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "Volume Boost";
const CLASS: &str = "VolumeBoostPopup";

// Base layout in 96-dpi pixels.
const W: i32 = 300;
const H: i32 = 184;
const MODE_Y: i32 = 122; // top of the mode buttons
const MODE_W: i32 = 40;
const MODE_H: i32 = 32;
const MODE_ICON: i32 = 20;
const PAD: i32 = 20;
const TRACK_Y: i32 = 78;

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
const BG: u32 = rgb(31, 32, 35);
const TEXT: u32 = rgb(226, 222, 214);
const MUTED: u32 = rgb(150, 147, 140);
const FAINT: u32 = rgb(110, 108, 103);
const TRACK: u32 = rgb(58, 59, 64);
const ACCENT: u32 = rgb(226, 164, 82);
const WARN: u32 = rgb(214, 140, 110);
const BORDER: u32 = rgb(60, 61, 66);
const CHIP: u32 = rgb(50, 51, 56);
const CHIP_HOVER: u32 = rgb(42, 43, 47);

struct State {
    hwnd: Cell<HWND>,
    percent: Cell<i32>,
    dragging: Cell<bool>,
    write_pending: Cell<bool>,
    hidden_at: Cell<Option<Instant>>,
    icon_on: Cell<HICON>,
    icon_off: Cell<HICON>,
    taskbar_created: Cell<u32>,
    status: RefCell<String>,
    mode: Cell<usize>,
    hover: Cell<i32>,
    tooltip: Cell<HWND>,
}

thread_local! {
    static S: State = State {
        hwnd: Cell::new(null_mut()),
        percent: Cell::new(MIN),
        dragging: Cell::new(false),
        write_pending: Cell::new(false),
        hidden_at: Cell::new(None),
        icon_on: Cell::new(null_mut()),
        icon_off: Cell::new(null_mut()),
        taskbar_created: Cell::new(0),
        status: RefCell::new(String::new()),
        mode: Cell::new(0),
        hover: Cell::new(-1),
        tooltip: Cell::new(null_mut()),
    };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hiword(v: usize) -> u16 {
    ((v >> 16) & 0xffff) as u16
}

// ---------------------------------------------------------------- registry

fn reg_get_dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let (k, n) = (wide(key), wide(name));
    let mut v: u32 = 0;
    let mut len = size_of::<u32>() as u32;
    let r = unsafe { RegGetValueW(root, k.as_ptr(), n.as_ptr(), RRF_RT_REG_DWORD, null_mut(), &mut v as *mut u32 as *mut c_void, &mut len) };
    (r == ERROR_SUCCESS).then_some(v)
}

fn reg_get_string(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (k, n) = (wide(key), wide(name));
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(root, k.as_ptr(), n.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as *mut c_void, &mut len) };
    if r != ERROR_SUCCESS {
        return None;
    }
    let chars = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..chars]))
}

fn reg_set_dword(key: &str, name: &str, v: u32) {
    let (k, n) = (wide(key), wide(name));
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), REG_DWORD, &v as *const u32 as *const c_void, 4);
    }
}

fn reg_set_string(key: &str, name: &str, v: &str) {
    let (k, n, d) = (wide(key), wide(name), wide(v));
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), REG_SZ, d.as_ptr() as *const c_void, (d.len() * 2) as u32);
    }
}

fn reg_delete(key: &str, name: &str) {
    let (k, n) = (wide(key), wide(name));
    unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr());
    }
}

fn startup_enabled() -> bool {
    reg_get_string(HKEY_CURRENT_USER, REG_RUN, RUN_NAME).is_some()
}

fn set_startup(on: bool) {
    if on {
        if let Ok(exe) = std::env::current_exe() {
            reg_set_string(REG_RUN, RUN_NAME, &format!("\"{}\"", exe.display()));
        }
    } else {
        reg_delete(REG_RUN, RUN_NAME);
    }
}

// ------------------------------------------------------------ boost config

fn eq_apo_dir() -> Option<String> {
    reg_get_string(HKEY_LOCAL_MACHINE, "SOFTWARE\\EqualizerAPO", "InstallPath")
}

fn gain_db(percent: i32) -> f64 {
    20.0 * (percent as f64 / 100.0).log10()
}

fn boost_text(percent: i32, mode: usize) -> String {
    let m = &MODES[mode.min(MODES.len() - 1)];
    if percent <= MIN && m.comp == 0.0 && m.punch == 0.0 && m.dir == 0.0 && m.filters.is_empty() {
        return "# Volume Boost: off\r\n".to_string();
    }
    let norm = (gain_db(percent.max(MIN)) / MAX_GAIN_DB).clamp(0.0, 1.0);
    let mut t = format!("# Volume Boost: {percent}%, {}\r\n", m.name);
    for f in m.filters {
        t.push_str(f);
        t.push_str("\r\n");
    }
    t.push_str(&format!(
        "VSTPlugin: Library {PLUGIN} Gain {norm:.5} Comp {:.2} Punch {:.2} Dir {:.2}\r\n",
        m.comp, m.punch, m.dir
    ));
    t
}

/// Writes boost.txt and makes sure config.txt includes it.
fn write_config(percent: i32, mode: usize) -> Result<(), String> {
    let base = eq_apo_dir().ok_or("Equalizer APO is not installed")?;
    let cfg = std::path::Path::new(&base).join("config");
    if !std::path::Path::new(&base).join("VSTPlugins").join(PLUGIN).exists() {
        return Err(format!("{PLUGIN} is missing from Equalizer APO's VSTPlugins folder"));
    }
    let main = cfg.join("config.txt");
    let current = std::fs::read_to_string(&main).unwrap_or_default();
    if !current.lines().any(|l| l.trim().eq_ignore_ascii_case("Include: boost.txt")) {
        let joined = format!("{}\r\nInclude: boost.txt\r\n", current.trim_end());
        std::fs::write(&main, joined).map_err(|e| format!("Can't write config.txt: {e}"))?;
    }
    let path = cfg.join("boost.txt");
    let text = boost_text(percent, mode);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&path, text).map_err(|e| format!("Can't write boost.txt: {e}"))?;
    }
    Ok(())
}

fn apply_now() {
    S.with(|s| {
        s.write_pending.set(false);
        let r = write_config(s.percent.get(), s.mode.get());
        *s.status.borrow_mut() = r.err().unwrap_or_default();
        let hwnd = s.hwnd.get();
        unsafe {
            KillTimer(hwnd, TIMER_WRITE);
            InvalidateRect(hwnd, null(), 0);
        }
    });
}

/// Updates the value. While dragging, writes are throttled so Equalizer APO
/// doesn't reload on every mouse move.
fn set_percent(p: i32, immediate: bool) {
    let p = p.clamp(MIN, MAX);
    S.with(|s| {
        let hwnd = s.hwnd.get();
        if p != s.percent.get() {
            s.percent.set(p);
            reg_set_dword(REG_APP, "Percent", p as u32);
            update_tray(false);
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        if immediate {
            apply_now();
        } else if !s.write_pending.get() {
            s.write_pending.set(true);
            unsafe { SetTimer(hwnd, TIMER_WRITE, 120, None) };
        }
    });
}

fn set_mode(i: usize) {
    if i >= MODES.len() {
        return;
    }
    S.with(|s| {
        s.mode.set(i);
        unsafe { InvalidateRect(s.hwnd.get(), null(), 0) };
    });
    reg_set_dword(REG_APP, "Mode", i as u32);
    update_tray(false);
    apply_now();
}

// -------------------------------------------------------------------- tray

fn tray_data() -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = S.with(|s| s.hwnd.get());
    nid.uID = TRAY_ID;
    nid
}

fn update_tray(add: bool) {
    let mut nid = tray_data();
    let p = S.with(|s| s.percent.get());
    nid.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = S.with(|s| if p > MIN { s.icon_on.get() } else { s.icon_off.get() });
    let mode = MODES[S.with(|s| s.mode.get())].name;
    let tip = if p > MIN { format!("Volume boost: {p}%, {mode}") } else { format!("Volume boost: off, {mode}") };
    for (d, c) in nid.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *d = c;
    }
    unsafe {
        Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &nid);
    }
}

fn remove_tray() {
    let nid = tray_data();
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn show_menu(hwnd: HWND) {
    let p = S.with(|s| s.percent.get());
    unsafe {
        let m = CreatePopupMenu();
        for (v, label) in [(100, "Off"), (150, "150%"), (200, "200%"), (250, "250%"), (300, "300%"), (400, "400%")] {
            let flags = MF_STRING | if p == v { MF_CHECKED } else { 0 };
            AppendMenuW(m, flags, ID_PRESET + (v / 10) as usize, wide(label).as_ptr());
        }
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        let cur = S.with(|s| s.mode.get());
        for (i, md) in MODES.iter().enumerate() {
            let flags = MF_STRING | if i == cur { MF_CHECKED } else { 0 };
            AppendMenuW(m, flags, ID_MODE + i, wide(md.name).as_ptr());
        }
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        let st = MF_STRING | if startup_enabled() { MF_CHECKED } else { 0 };
        AppendMenuW(m, st, ID_STARTUP, wide("Start with Windows").as_ptr());
        AppendMenuW(m, MF_STRING, ID_DEVICES, wide("Choose devices…").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, ID_QUIT, wide("Quit").as_ptr());

        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null()) as usize;
        DestroyMenu(m);

        match cmd {
            0 => {}
            ID_STARTUP => set_startup(!startup_enabled()),
            ID_DEVICES => {
                if let Some(dir) = eq_apo_dir() {
                    // It loads its Qt plugins from "qt" relative to the working
                    // directory, so it must start in its own folder.
                    let exe = wide(&format!("{dir}\\DeviceSelector.exe"));
                    let cwd = wide(&dir);
                    ShellExecuteW(hwnd, wide("runas").as_ptr(), exe.as_ptr(), null(), cwd.as_ptr(), SW_SHOWNORMAL);
                }
            }
            ID_QUIT => {
                // Quitting turns the boost off so nothing stays loud by surprise.
                S.with(|s| s.percent.set(MIN));
                let _ = write_config(MIN, 0);
                DestroyWindow(hwnd);
            }
            c if c >= ID_MODE => set_mode(c - ID_MODE),
            c if c > ID_PRESET => set_percent(((c - ID_PRESET) * 10) as i32, true),
            _ => {}
        }
    }
}

// ------------------------------------------------------------------- popup

fn scale(hwnd: HWND) -> f64 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 }
}

fn px(v: i32, k: f64) -> i32 {
    (v as f64 * k).round() as i32
}

fn place_popup(hwnd: HWND) {
    unsafe {
        let mut nii: NOTIFYICONIDENTIFIER = zeroed();
        nii.cbSize = size_of::<NOTIFYICONIDENTIFIER>() as u32;
        nii.hWnd = hwnd;
        nii.uID = TRAY_ID;
        let mut icon: RECT = zeroed();
        if Shell_NotifyIconGetRect(&nii, &mut icon) != 0 {
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            icon = RECT { left: pt.x, top: pt.y, right: pt.x, bottom: pt.y };
        }
        let anchor = POINT { x: (icon.left + icon.right) / 2, y: (icon.top + icon.bottom) / 2 };
        let mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let work = mi.rcWork;

        // Move onto the right monitor first so GetDpiForWindow reports its DPI.
        SetWindowPos(hwnd, null_mut(), anchor.x, anchor.y, 1, 1, SWP_NOZORDER | SWP_NOACTIVATE);
        let k = scale(hwnd);
        let (w, h, gap) = (px(W, k), px(H, k), px(12, k));
        let mut x = anchor.x - w / 2;
        x = x.clamp(work.left + gap, work.right - gap - w);
        let y = if anchor.y > (work.top + work.bottom) / 2 { work.bottom - gap - h } else { work.top + gap };
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        update_tooltip_rects(hwnd);
    }
}

/// Mode buttons, spread across the popup width.
fn mode_rects(hwnd: HWND) -> [RECT; 5] {
    let k = scale(hwnd);
    let (l, r) = track_bounds(hwnd);
    let (bw, bh, top) = (px(MODE_W, k), px(MODE_H, k), px(MODE_Y, k));
    let step = (r - l - bw) as f64 / (MODES.len() - 1) as f64;
    let mut out = [RECT { left: 0, top: 0, right: 0, bottom: 0 }; 5];
    for (i, o) in out.iter_mut().enumerate() {
        let x = l + (step * i as f64).round() as i32;
        *o = RECT { left: x, top, right: x + bw, bottom: top + bh };
    }
    out
}

fn mode_at(hwnd: HWND, x: i32, y: i32) -> Option<usize> {
    mode_rects(hwnd).iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

unsafe fn tool_info(hwnd: HWND, i: usize, rect: RECT) -> TTTOOLINFOW {
    let mut ti: TTTOOLINFOW = zeroed();
    ti.cbSize = size_of::<TTTOOLINFOW>() as u32;
    ti.uFlags = TTF_SUBCLASS;
    ti.hwnd = hwnd;
    ti.uId = i;
    ti.rect = rect;
    ti
}

unsafe fn create_tooltips(hwnd: HWND, hinst: HINSTANCE) {
    let tt = CreateWindowExW(
        WS_EX_TOPMOST,
        TOOLTIPS_CLASSW,
        null(),
        WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
        CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT,
        hwnd,
        null_mut(),
        hinst,
        null(),
    );
    if tt.is_null() {
        return;
    }
    SendMessageW(tt, TTM_SETMAXTIPWIDTH, 0, 360);
    for (i, r) in mode_rects(hwnd).iter().enumerate() {
        let mut ti = tool_info(hwnd, i, *r);
        // The tooltip keeps this pointer, so the text has to live forever.
        ti.lpszText = Box::leak(wide(MODES[i].tip).into_boxed_slice()).as_mut_ptr();
        SendMessageW(tt, TTM_ADDTOOLW, 0, &ti as *const _ as LPARAM);
    }
    S.with(|s| s.tooltip.set(tt));
}

fn update_tooltip_rects(hwnd: HWND) {
    let tt = S.with(|s| s.tooltip.get());
    if tt.is_null() {
        return;
    }
    for (i, r) in mode_rects(hwnd).iter().enumerate() {
        unsafe {
            let ti = tool_info(hwnd, i, *r);
            SendMessageW(tt, TTM_NEWTOOLRECTW, 0, &ti as *const _ as LPARAM);
        }
    }
}

fn show_popup(hwnd: HWND) {
    unsafe {
        place_popup(hwnd);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}

fn hide_popup(hwnd: HWND) {
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            ShowWindow(hwnd, SW_HIDE);
            S.with(|s| s.hidden_at.set(Some(Instant::now())));
        }
    }
}

fn track_bounds(hwnd: HWND) -> (i32, i32) {
    let k = scale(hwnd);
    let mut rc: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut rc) };
    (px(PAD, k), rc.right - px(PAD, k))
}

fn percent_from_x(hwnd: HWND, x: i32) -> i32 {
    let (l, r) = track_bounds(hwnd);
    let t = ((x - l) as f64 / (r - l).max(1) as f64).clamp(0.0, 1.0);
    let p = MIN as f64 + t * (MAX - MIN) as f64;
    ((p / 5.0).round() * 5.0) as i32
}

unsafe fn font(k: f64, pt: f64, weight: i32) -> HFONT {
    let h = -((pt * 96.0 / 72.0) * k).round() as i32;
    CreateFontW(h, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr())
}

unsafe fn text(dc: HDC, s: &str, mut rc: RECT, color: u32, flags: u32) {
    SetTextColor(dc, color);
    let w: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut rc, flags | DT_SINGLELINE | DT_NOPREFIX);
}

unsafe fn fill_round(dc: HDC, rc: RECT, radius: i32, color: u32) {
    let brush = CreateSolidBrush(color);
    let pen = CreatePen(PS_SOLID, 1, color);
    let ob = SelectObject(dc, brush);
    let op = SelectObject(dc, pen);
    RoundRect(dc, rc.left, rc.top, rc.right, rc.bottom, radius * 2, radius * 2);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    DeleteObject(brush);
    DeleteObject(pen);
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let (w, h) = (rc.right, rc.bottom);
    let dc = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(dc, bmp);

    let k = scale(hwnd);
    let p = S.with(|s| s.percent.get());
    let status = S.with(|s| s.status.borrow().clone());
    let on = p > MIN;

    let bg = CreateSolidBrush(BG);
    FillRect(dc, &rc, bg);
    DeleteObject(bg);
    SetBkMode(dc, TRANSPARENT as i32);

    let f_title = font(k, 10.5, 600);
    let f_sub = font(k, 9.0, 400);
    let f_big = font(k, 20.0, 600);
    let f_small = font(k, 8.0, 400);
    let pad = px(PAD, k);

    let old_font = SelectObject(dc, f_title);
    text(dc, "Volume boost", RECT { left: pad, top: px(16, k), right: w, bottom: px(36, k) }, TEXT, DT_LEFT);
    SelectObject(dc, f_sub);
    let mode = S.with(|s| s.mode.get());
    let name = MODES[mode].name;
    let sub = if on { format!("{name}, +{:.1} dB", gain_db(p)) } else if mode == 0 { "Off".to_string() } else { name.to_string() };
    text(dc, &sub, RECT { left: pad, top: px(38, k), right: w, bottom: px(56, k) }, MUTED, DT_LEFT);
    SelectObject(dc, f_big);
    text(dc, &format!("{p}%"), RECT { left: 0, top: px(14, k), right: w - pad, bottom: px(52, k) }, if on { ACCENT } else { TEXT }, DT_RIGHT);

    // Slider
    let (l, r) = track_bounds(hwnd);
    let ty = px(TRACK_Y, k);
    let th = px(6, k).max(2);
    let t = (p - MIN) as f64 / (MAX - MIN) as f64;
    let tx = l + ((r - l) as f64 * t).round() as i32;
    fill_round(dc, RECT { left: l, top: ty - th / 2, right: r, bottom: ty - th / 2 + th }, th / 2, TRACK);
    if on {
        fill_round(dc, RECT { left: l, top: ty - th / 2, right: tx, bottom: ty - th / 2 + th }, th / 2, ACCENT);
    }
    let kr = px(9, k);
    fill_round(dc, RECT { left: tx - kr, top: ty - kr, right: tx + kr, bottom: ty + kr }, kr, TEXT);

    SelectObject(dc, f_small);
    let ly = px(TRACK_Y + 14, k);
    let lb = px(TRACK_Y + 30, k);
    for v in [100, 200, 300, 400] {
        let x = l + ((r - l) as f64 * (v - MIN) as f64 / (MAX - MIN) as f64).round() as i32;
        let (left, right, flag) = match v {
            100 => (x, x + px(60, k), DT_LEFT),
            400 => (x - px(60, k), x, DT_RIGHT),
            _ => (x - px(30, k), x + px(30, k), DT_CENTER),
        };
        text(dc, &format!("{v}%"), RECT { left, top: ly, right, bottom: lb }, FAINT, flag);
    }
    // Mode buttons
    let hover = S.with(|s| s.hover.get());
    let hinst = GetModuleHandleW(null());
    let isz = px(MODE_ICON, k);
    for (i, rr) in mode_rects(hwnd).iter().enumerate() {
        let selected = i == mode;
        if selected {
            fill_round(dc, *rr, px(8, k), CHIP);
        } else if hover == i as i32 {
            fill_round(dc, *rr, px(8, k), CHIP_HOVER);
        }
        let id = if selected { 20 + i } else { 10 + i };
        let icon = LoadImageW(hinst, id as *const u16, IMAGE_ICON, isz, isz, LR_DEFAULTCOLOR) as HICON;
        if !icon.is_null() {
            let x = (rr.left + rr.right - isz) / 2;
            let y = (rr.top + rr.bottom - isz) / 2;
            DrawIconEx(dc, x, y, icon, isz, isz, 0, null_mut(), DI_NORMAL);
            DestroyIcon(icon);
        }
    }

    if !status.is_empty() {
        text(dc, &status, RECT { left: pad, top: h - px(22, k), right: w - pad, bottom: h - px(6, k) }, WARN, DT_LEFT | DT_END_ELLIPSIS);
    }

    SelectObject(dc, old_font);
    for f in [f_title, f_sub, f_big, f_small] {
        DeleteObject(f);
    }
    BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

// ---------------------------------------------------------------- wndproc

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match lp as u32 {
                WM_LBUTTONUP => {
                    // A click on the icon while the popup is open first hides it
                    // through deactivation; don't reopen it straight away.
                    let recent = S.with(|s| s.hidden_at.get()).map_or(false, |t| t.elapsed().as_millis() < 300);
                    if IsWindowVisible(hwnd) != 0 {
                        hide_popup(hwnd);
                    } else if !recent {
                        show_popup(hwnd);
                    }
                }
                WM_RBUTTONUP => {
                    hide_popup(hwnd);
                    show_menu(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_SHOW_POPUP => {
            show_popup(hwnd);
            0
        }
        WM_ACTIVATE => {
            if wp & 0xffff == 0 {
                hide_popup(hwnd);
            }
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN => {
            let x = (lp & 0xffff) as i16 as i32;
            let y = ((lp >> 16) & 0xffff) as i16 as i32;
            if let Some(i) = mode_at(hwnd, x, y) {
                set_mode(i);
                return 0;
            }
            if y > px(MODE_Y - 8, scale(hwnd)) {
                return 0;
            }
            S.with(|s| s.dragging.set(true));
            SetCapture(hwnd);
            set_percent(percent_from_x(hwnd, x), false);
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xffff) as i16 as i32;
            let y = ((lp >> 16) & 0xffff) as i16 as i32;
            if S.with(|s| s.dragging.get()) {
                set_percent(percent_from_x(hwnd, x), false);
            } else {
                let h = mode_at(hwnd, x, y).map_or(-1, |i| i as i32);
                if S.with(|s| s.hover.replace(h)) != h {
                    InvalidateRect(hwnd, null(), 0);
                }
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
            }
            0
        }
        WM_MOUSELEAVE_ => {
            if S.with(|s| s.hover.replace(-1)) != -1 {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            if S.with(|s| s.dragging.replace(false)) {
                ReleaseCapture();
                apply_now();
            }
            0
        }
        WM_CAPTURECHANGED => {
            S.with(|s| s.dragging.set(false));
            0
        }
        WM_MOUSEWHEEL => {
            let delta = hiword(wp) as i16 as i32;
            let p = S.with(|s| s.percent.get());
            let step = if delta > 0 { 10 } else { -10 };
            set_percent(((p + step) / 10) * 10, false);
            0
        }
        WM_KEYDOWN => {
            let p = S.with(|s| s.percent.get());
            match wp as u32 {
                0x25 | 0x28 => set_percent(p - 5, true), // left, down
                0x27 | 0x26 => set_percent(p + 5, true), // right, up
                0x24 => set_percent(MIN, true),          // home
                0x23 => set_percent(MAX, true),          // end
                0x1B => hide_popup(hwnd),                // esc
                k @ 0x31..=0x35 => set_mode((k - 0x31) as usize), // 1..5
                _ => {}
            }
            0
        }
        WM_TIMER if wp == TIMER_WRITE => {
            apply_now();
            0
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            update_tooltip_rects(hwnd);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_DESTROY => {
            remove_tray();
            PostQuitMessage(0);
            0
        }
        _ => {
            if msg != 0 && msg == S.with(|s| s.taskbar_created.get()) {
                // Explorer restarted: put the icon back.
                update_tray(true);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}

fn main() {
    unsafe {
        let class = wide(CLASS);
        // One copy only. A second launch just opens the first one's slider.
        CreateMutexW(null(), 0, wide("Local\\VolumeBoostSingleton").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let other = FindWindowW(class.as_ptr(), null());
            if !other.is_null() {
                PostMessageW(other, WM_SHOW_POPUP, 0, 0);
            }
            return;
        }

        let hinst = GetModuleHandleW(null());
        let sm = GetSystemMetrics(SM_CXSMICON);
        let load = |id: usize| LoadImageW(hinst, id as *const u16, IMAGE_ICON, sm, sm, LR_DEFAULTCOLOR) as HICON;
        let (icon_on, icon_off) = (load(1), load(2));
        let big = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE) as HICON;

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: big,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: icon_on,
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(),
            wide("Volume Boost").as_ptr(),
            WS_POPUP,
            0, 0, W, H,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }

        // Dark, rounded Windows 11 frame with a subtle border.
        let dark: i32 = 1;
        DwmSetWindowAttribute(hwnd, 20, &dark as *const i32 as *const c_void, 4);
        let round: i32 = 2;
        DwmSetWindowAttribute(hwnd, 33, &round as *const i32 as *const c_void, 4);
        let border: u32 = BORDER;
        DwmSetWindowAttribute(hwnd, 34, &border as *const u32 as *const c_void, 4);

        S.with(|s| {
            s.hwnd.set(hwnd);
            s.icon_on.set(icon_on);
            s.icon_off.set(icon_off);
            s.taskbar_created.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        });
        create_tooltips(hwnd, hinst);

        // First run: start with Windows by default.
        if reg_get_dword(HKEY_CURRENT_USER, REG_APP, "Percent").is_none() {
            set_startup(true);
            reg_set_dword(REG_APP, "Percent", MIN as u32);
        }
        let saved = reg_get_dword(HKEY_CURRENT_USER, REG_APP, "Percent").unwrap_or(MIN as u32) as i32;
        let mode = reg_get_dword(HKEY_CURRENT_USER, REG_APP, "Mode").unwrap_or(0) as usize;
        S.with(|s| {
            s.percent.set(saved.clamp(MIN, MAX));
            s.mode.set(mode.min(MODES.len() - 1));
        });
        update_tray(true);
        apply_now();

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_text() {
        assert_eq!(boost_text(100, 0), "# Volume Boost: off\r\n");
        let t = boost_text(200, 0);
        assert!(t.contains("VSTPlugin: Library boost_limiter.dll Gain 0.50172 Comp 0.00 Punch 0.00 Dir 0.00"), "{t}");
        assert!(boost_text(400, 0).contains("Gain 1.00000"));
        // A mode stays active at 100%: its EQ and compressor still apply.
        let g = boost_text(100, 1);
        assert!(g.contains("Filter: ON PK Fc 3500 Hz") && g.contains("Gain 0.00000 Comp 0.40 Punch 0.80 Dir 0.75"), "{g}");
    }
}
