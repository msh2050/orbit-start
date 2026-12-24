//! Orbit Start - a lightweight, customizable Start menu for Windows 11.
#![windows_subsystem = "windows"]
#![allow(clippy::too_many_arguments)]

mod apps;
mod calc;
mod config;
mod gfx;
mod news;
mod sensors;
mod sysinfo;
mod taskbar;
mod text;
mod ui;
mod units;
mod wifi;
mod wins;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;
use std::time::Instant;

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use config::{Backdrop, Config, Layout, Position, Widget};
use gfx::{Color, Gfx};
use ui::{App, Cmd, Pending};

const WM_TOGGLE: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_APPS_READY: u32 = WM_APP + 3;
const WM_FILES_READY: u32 = WM_APP + 4;
const WM_ICON_READY: u32 = WM_APP + 5;
const WM_NEWS_READY: u32 = WM_APP + 6;
const WM_MOUSELEAVE: u32 = 0x02A3;
const CF_UNICODETEXT: u32 = 13;
const WM_CLICKAWAY: u32 = WM_APP + 7;
const WM_STATS: u32 = WM_APP + 8;
const WM_WIFI: u32 = WM_APP + 9;
const WM_LISTS_READY: u32 = WM_APP + 10;
/// Timer that redraws quickly while the Wi-Fi number blinks.
const BLINK_TIMER: usize = 4;
const CLASS: PCWSTR = w!("OrbitStartMenu");
const ISLAND_CLASS: PCWSTR = w!("OrbitStartIsland");
/// Island layout, in layout units: stats pill, gap, Wi-Fi pill, gap, folder pill.
const ISL_STATS_W: f32 = 452.0;
const ISL_WIFI_W: f32 = 70.0;
const ISL_GAP: f32 = 8.0;
const ISL_BTN: f32 = 40.0;
const ISL_FOLDERS: [(&str, &str); 3] = [("\u{E896}", "shell:Downloads"), ("\u{E8A5}", "shell:Personal"), ("\u{E8B7}", "shell:Profile")];
const ANIM_STEPS: u8 = 7;
/// Marks keystrokes we inject ourselves so the hook ignores them.
const MAGIC: usize = 0x4F52_4254;

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_ON: AtomicBool = AtomicBool::new(false);
static WIN_DOWN: AtomicBool = AtomicBool::new(false);
static WIN_OTHER: AtomicBool = AtomicBool::new(false);
static ESC_HELD: AtomicBool = AtomicBool::new(false);
static WIN_TIME: AtomicU32 = AtomicU32::new(0);
/// Redirect clicks on the taskbar Start button to this menu.
static START_ON: AtomicBool = AtomicBool::new(false);
static SWALLOW_UP: AtomicBool = AtomicBool::new(false);
/// Whether the menu is on screen, and where (physical pixels), for click-away.
static MENU_VISIBLE: AtomicBool = AtomicBool::new(false);
static MENU_RECT: [std::sync::atomic::AtomicI32; 4] = [
    std::sync::atomic::AtomicI32::new(0),
    std::sync::atomic::AtomicI32::new(0),
    std::sync::atomic::AtomicI32::new(0),
    std::sync::atomic::AtomicI32::new(0),
];
static MUTEX_HELD: AtomicBool = AtomicBool::new(false);
static NO_HOOKS: AtomicBool = AtomicBool::new(false);
/// Message id Windows uses to tell us about app windows opening and closing.
static SHELLHOOK: AtomicU32 = AtomicU32::new(0);
/// Message Explorer broadcasts when it (re)creates the taskbar.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Appends a line to %APPDATA%\\OrbitStart\\log.txt (kept small).
fn log(msg: &str) {
    use std::io::Write;
    let path = Config::dir().join("log.txt");
    let _ = std::fs::create_dir_all(Config::dir());
    if std::fs::metadata(&path).map(|m| m.len() > 64 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = sysinfo::local_time();
        let _ = writeln!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, msg
        );
    }
}
static TASKBAR_TX: Mutex<Option<Sender<()>>> = Mutex::new(None);
static KB_HOOK: AtomicIsize = AtomicIsize::new(0);
static MS_HOOK: AtomicIsize = AtomicIsize::new(0);

/// Thread id of `hook_thread`, 0 before it runs.
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);

/// Every key press and mouse move of the whole PC waits for the hooks, so they
/// get a thread that does nothing else: the menu's own thread can be held up by
/// a slow program start or a program that hangs.
fn hook_thread() {
    unsafe {
        HOOK_THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
        install_hooks();
        SetTimer(None, 0, 60_000, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // The minute timer, or a nudge after the PC woke up.
            if msg.message == WM_TIMER || msg.message == WM_APP {
                install_hooks();
            }
        }
        remove_hooks();
    }
}

fn tell_hook_thread(msg: u32) {
    let id = HOOK_THREAD.load(Ordering::Relaxed);
    if id != 0 {
        unsafe {
            let _ = PostThreadMessageW(id, msg, WPARAM(0), LPARAM(0));
        }
    }
}

/// (Re)registers the low-level keyboard and mouse hooks. Windows silently
/// drops a hook whose thread was too slow to answer, which would make the
/// Windows key stop opening the menu, so this runs again every minute and
/// after the PC wakes up.
unsafe fn install_hooks() {
    let hinst: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
    for (slot, id, proc_) in [
        (&KB_HOOK, WH_KEYBOARD_LL, kb_hook as unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT),
        (&MS_HOOK, WH_MOUSE_LL, mouse_hook as unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT),
    ] {
        // If this fails, the hook that is there stays.
        let Ok(new) = SetWindowsHookExW(id, Some(proc_), Some(hinst), 0) else { continue };
        let old = slot.swap(new.0 as isize, Ordering::Relaxed);
        if old != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(old as *mut _));
        }
    }
}

unsafe fn remove_hooks() {
    for slot in [&KB_HOOK, &MS_HOOK] {
        let old = slot.swap(0, Ordering::Relaxed);
        if old != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(old as *mut _));
        }
    }
}

/// Background thread that measures CPU, GPU, network, VRAM and temperatures
/// and posts the results to the window, so slow sources never freeze the UI.
fn stats_thread(rx: std::sync::mpsc::Receiver<()>) {
    use std::sync::mpsc::RecvTimeoutError;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut sampler = sysinfo::Sampler::new();
    loop {
        let want = sysinfo::WANT.load(Ordering::Relaxed);
        if want & sysinfo::WANT_ACTIVE == 0 {
            // Nothing on screen needs stats: sleep until woken.
            if rx.recv().is_err() {
                return;
            }
            continue;
        }
        let st = sampler.sample(
            want & sysinfo::WANT_GPU != 0,
            want & sysinfo::WANT_NET != 0,
            want & sysinfo::WANT_EXTRA != 0,
        );
        post_box(WM_STATS, st);
        match rx.recv_timeout(std::time::Duration::from_secs(1)) {
            Err(RecvTimeoutError::Disconnected) => return,
            _ => {}
        }
    }
}

/// Asks the taskbar thread to re-read button positions and re-apply the shape.
fn ping_taskbar() {
    if let Ok(tx) = TASKBAR_TX.lock() {
        if let Some(tx) = tx.as_ref() {
            let _ = tx.send(());
        }
    }
}

fn sync_taskbar_settings() {
    if let Some((style, start)) = with(|s| (s.app.cfg.taskbar_style, s.app.cfg.hook_start_button)) {
        taskbar::set_style(style);
        START_ON.store(start && !NO_HOOKS.load(Ordering::Relaxed), Ordering::Relaxed);
        ping_taskbar();
    }
}

struct Shell {
    gfx: Gfx,
    app: App,
    visible: bool,
    /// Debug: keep the menu open when it loses focus.
    pin: bool,
    /// A dialog or popup menu of ours is open; do not auto-hide.
    modal: bool,
    /// Physical pixels per layout unit.
    k: f32,
    last_hide: Instant,
    tracking: bool,
    /// The menu has been the active window since it was opened.
    was_active: bool,
    /// Seconds in a row that another window has been in front.
    away: u8,
    /// Remaining steps of the open animation.
    anim: u8,
    /// Small always-on-top window drawn in the taskbar's free space.
    island: Option<(HWND, Gfx)>,
    /// The island is showing and samples the system stats itself.
    island_live: bool,
}

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static HIGH_SURROGATE: Cell<u16> = const { Cell::new(0) };
}

/// Runs `f` on the UI state. Returns None if the state is busy (re-entrant
/// window message) or not created yet.
fn with<R>(f: impl FnOnce(&mut Shell) -> R) -> Option<R> {
    SHELL.with(|s| s.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

fn main_hwnd() -> HWND {
    HWND(MAIN_HWND.load(Ordering::Relaxed) as *mut _)
}

fn invalidate() {
    unsafe {
        let _ = InvalidateRect(Some(main_hwnd()), None, false);
    }
}

// ------------------------------------------------------------ Windows key

unsafe extern "system" fn kb_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && HOOK_ON.load(Ordering::Relaxed) {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo != MAGIC {
            let is_win = k.vkCode == VK_LWIN.0 as u32 || k.vkCode == VK_RWIN.0 as u32;
            let msg = wp.0 as u32;
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                // Ctrl+Esc is the other keyboard way into the Windows Start menu.
                // (Ctrl+Shift+Esc is Task Manager and is left alone.)
                if k.vkCode == VK_ESCAPE.0 as u32
                    && GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
                    && GetAsyncKeyState(VK_SHIFT.0 as i32) >= 0
                    && GetAsyncKeyState(VK_MENU.0 as i32) >= 0
                {
                    // Holding the keys down repeats them; toggle only once.
                    if !ESC_HELD.swap(true, Ordering::Relaxed) {
                        let _ = PostMessageW(Some(main_hwnd()), WM_TOGGLE, WPARAM(0), LPARAM(0));
                    }
                    return LRESULT(1);
                }
                if is_win {
                    // A fresh press (not auto-repeat) starts a new "lone Win key" candidate.
                    let stale = k.time.wrapping_sub(WIN_TIME.load(Ordering::Relaxed)) > 1100;
                    if !WIN_DOWN.swap(true, Ordering::Relaxed) || stale {
                        WIN_OTHER.store(false, Ordering::Relaxed);
                    }
                    WIN_TIME.store(k.time, Ordering::Relaxed);
                } else if WIN_DOWN.load(Ordering::Relaxed) {
                    WIN_OTHER.store(true, Ordering::Relaxed);
                }
            } else if k.vkCode == VK_ESCAPE.0 as u32 {
                ESC_HELD.store(false, Ordering::Relaxed);
            } else if is_win && WIN_DOWN.swap(false, Ordering::Relaxed) && !WIN_OTHER.load(Ordering::Relaxed) {
                // Win was tapped on its own. Swallow the release and replay it
                // behind a no-op key so Windows does not open its own Start menu.
                let key = |vk: u16, up: bool| INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(vk),
                            wScan: 0,
                            dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                            time: 0,
                            dwExtraInfo: MAGIC,
                        },
                    },
                };
                let seq = [key(0xE8, false), key(0xE8, true), key(k.vkCode as u16, true)];
                // Without the replay Windows would think the key is still down.
                if SendInput(&seq, std::mem::size_of::<INPUT>() as i32) == seq.len() as u32 {
                    let _ = PostMessageW(Some(main_hwnd()), WM_TOGGLE, WPARAM(0), LPARAM(0));
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let msg = wp.0 as u32;
        if (msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN) && MENU_VISIBLE.load(Ordering::Relaxed) {
            // A click anywhere outside the open menu closes it, even if the
            // menu never managed to become the active window.
            let m = &*(lp.0 as *const MSLLHOOKSTRUCT);
            let r = |i: usize| MENU_RECT[i].load(Ordering::Relaxed);
            let inside = m.pt.x >= r(0) && m.pt.x < r(2) && m.pt.y >= r(1) && m.pt.y < r(3);
            if !inside && !(msg == WM_LBUTTONDOWN && START_ON.load(Ordering::Relaxed) && taskbar::point_on_start(m.pt)) {
                let _ = PostMessageW(Some(main_hwnd()), WM_CLICKAWAY, WPARAM(0), LPARAM(0));
            }
        }
        if msg == WM_LBUTTONDOWN {
            SWALLOW_UP.store(false, Ordering::Relaxed);
            if START_ON.load(Ordering::Relaxed) {
                let m = &*(lp.0 as *const MSLLHOOKSTRUCT);
                if taskbar::point_on_start(m.pt) {
                    // Take the click away from the Windows Start button.
                    SWALLOW_UP.store(true, Ordering::Relaxed);
                    let _ = PostMessageW(Some(main_hwnd()), WM_TOGGLE, WPARAM(0), LPARAM(0));
                    return LRESULT(1);
                }
            }
        } else if msg == WM_LBUTTONUP && SWALLOW_UP.swap(false, Ordering::Relaxed) {
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

// --------------------------------------------------------------- backdrop

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    gradient: u32,
    animation: u32,
}

#[repr(C)]
struct CompositionAttr {
    attr: u32,
    data: *mut core::ffi::c_void,
    size: usize,
}

unsafe fn set_accent(hwnd: HWND, state: u32, gradient: u32) {
    type Func = unsafe extern "system" fn(HWND, *mut CompositionAttr) -> BOOL;
    let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else { return };
    let Some(f) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else { return };
    let f: Func = std::mem::transmute(f);
    let mut policy = AccentPolicy { state, flags: 0, gradient, animation: 0 };
    let mut data = CompositionAttr {
        attr: 19,
        data: &mut policy as *mut _ as *mut _,
        size: std::mem::size_of::<AccentPolicy>(),
    };
    let _ = f(hwnd, &mut data);
}

unsafe fn dwm_attr(hwnd: HWND, attr: i32, value: i32) {
    let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), &value as *const _ as *const _, 4);
}

unsafe fn apply_backdrop(hwnd: HWND, backdrop: Backdrop, bg: Color, light: bool) {
    dwm_attr(hwnd, 20, !light as i32); // immersive dark mode
    dwm_attr(hwnd, 33, 2); // rounded corners
    let (margin, system, accent, gradient) = match backdrop {
        Backdrop::Acrylic => (0, 1, 4, 0x0100_0000 | bg.to_bgr()),
        Backdrop::Blur => (0, 1, 3, 0),
        Backdrop::Mica => (-1, 2, 0, 0),
        Backdrop::Solid => (0, 1, 0, 0),
    };
    let m = MARGINS { cxLeftWidth: margin, cxRightWidth: margin, cyTopHeight: margin, cyBottomHeight: margin };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
    dwm_attr(hwnd, 38, system);
    set_accent(hwnd, accent, gradient);
}

// ------------------------------------------------------------ show / hide

/// Sizes the menu for the monitor under the cursor and returns its window
/// rectangle in physical pixels.
unsafe fn place(s: &mut Shell) -> (i32, i32, i32, i32) {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut mi);
    let (mut dx, mut dy) = (96u32, 96u32);
    let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let wa = mi.rcWork;
    let (aw, ah) = ((wa.right - wa.left) as f32, (wa.bottom - wa.top) as f32);
    let dpi = dx as f32 / 96.0;
    let margin = 12.0 * dpi;
    let k = (dpi * s.app.cfg.scale)
        .min((ah - 2.0 * margin) / s.app.h)
        .min((aw - 2.0 * margin) / s.app.w)
        .max(0.3);
    let (w, h) = ((s.app.w * k).round(), (s.app.h * k).round());
    let cx = wa.left as f32 + (aw - w) / 2.0;
    let bottom = wa.bottom as f32 - h - margin;
    let (x, y) = match s.app.cfg.position {
        Position::BottomCenter => (cx, bottom),
        Position::BottomLeft => (wa.left as f32 + margin, bottom),
        Position::BottomRight => (wa.right as f32 - w - margin, bottom),
        Position::Center => (cx, wa.top as f32 + (ah - h) / 2.0),
    };
    s.k = k;
    s.gfx.resize(w as u32, h as u32);
    s.gfx.set_scale(k);
    s.app.set_icon_px(((48.0 * k).round() as i32).clamp(32, 128));
    (x.round() as i32, y.round() as i32, w as i32, h as i32)
}

unsafe fn force_foreground(hwnd: HWND) {
    let _ = SetForegroundWindow(hwnd);
    let fg = GetForegroundWindow();
    if fg != hwnd && !fg.is_invalid() {
        let other = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        // Joining the input of a program that hangs would hang us as well.
        if other != 0 && other != me && !IsHungAppWindow(fg).as_bool() {
            let _ = AttachThreadInput(me, other, true);
            let _ = SetForegroundWindow(hwnd);
            let _ = BringWindowToTop(hwnd);
            let _ = AttachThreadInput(me, other, false);
        }
    }
    if GetForegroundWindow() != hwnd {
        // Last resort: a synthetic Alt tap lifts Windows' foreground lock.
        let key = |up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MENU,
                    wScan: 0,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                    time: 0,
                    dwExtraInfo: MAGIC,
                },
            },
        };
        SendInput(&[key(false), key(true)], std::mem::size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(hwnd);
    }
    let _ = SetFocus(Some(hwnd));
}

/// Recomputes size, position and backdrop, then repaints.
unsafe fn relayout(show: bool) {
    let hwnd = main_hwnd();
    let Some((rect, backdrop, bg, light)) = with(|s| {
        let rect = place(s);
        if show {
            s.app.on_show();
            s.visible = true;
        }
        s.app.draw(&mut s.gfx);
        (rect, s.app.cfg.backdrop, s.app.theme.bg, s.app.theme.light)
    }) else {
        return;
    };
    apply_backdrop(hwnd, backdrop, bg, light);
    for (i, v) in [rect.0, rect.1, rect.0 + rect.2, rect.1 + rect.3].into_iter().enumerate() {
        MENU_RECT[i].store(v, Ordering::Relaxed);
    }
    let flags = if show { SWP_SHOWWINDOW } else { SWP_NOACTIVATE };
    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), rect.0, rect.1, rect.2, rect.3, flags);
}

unsafe fn show_menu() {
    // Start slightly low and slide up into place.
    with(|s| {
        s.was_active = false;
        s.away = 0;
        s.anim = ANIM_STEPS;
        s.gfx.set_offset(18.0);
    });
    relayout(true);
    let hwnd = main_hwnd();
    MENU_VISIBLE.store(true, Ordering::Relaxed);
    force_foreground(hwnd);
    SetTimer(Some(hwnd), 1, 1000, None);
    SetTimer(Some(hwnd), 2, 12, None);
    ping_taskbar();
    run_pending();
}

unsafe fn hide_menu() {
    let was_visible = with(|s| {
        if !s.visible {
            return false;
        }
        s.visible = false;
        s.last_hide = Instant::now();
        s.app.on_hide();
        // Drop the full-size drawing buffers; they are recreated on the next open.
        s.gfx.resize(1, 1);
        s.gfx.trim();
        true
    });
    if was_visible != Some(true) {
        return;
    }
    let hwnd = main_hwnd();
    MENU_VISIBLE.store(false, Ordering::Relaxed);
    let _ = ShowWindow(hwnd, SW_HIDE);
    let _ = KillTimer(Some(hwnd), 1);
    let _ = KillTimer(Some(hwnd), 2);
    // Hand idle memory back to the system while the menu is closed.
    let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
}

unsafe fn toggle() {
    match with(|s| s.visible) {
        Some(true) => hide_menu(),
        Some(false) => show_menu(),
        None => {}
    }
}

// ---------------------------------------------------------------- actions

unsafe fn popup(items: &[(usize, &str)]) -> usize {
    let hwnd = main_hwnd();
    let Ok(menu) = CreatePopupMenu() else { return 0 };
    for (id, label) in items {
        if *id == 0 {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        } else {
            let _ = AppendMenuW(menu, MF_STRING, *id, &HSTRING::from(*label));
        }
    }
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    with(|s| s.modal = true);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, hwnd, None);
    with(|s| s.modal = false);
    let _ = DestroyMenu(menu);
    cmd.0 as usize
}

unsafe fn power(cmd: Cmd) {
    use std::os::windows::process::CommandExt;
    let shutdown = |arg: &str| {
        let _ = std::process::Command::new("shutdown.exe").args([arg, "/t", "0"]).creation_flags(0x0800_0000).spawn();
    };
    match cmd {
        Cmd::Lock => {
            let _ = LockWorkStation();
        }
        Cmd::Sleep => {
            SetSuspendState(false, false, false);
        }
        Cmd::SignOut => {
            let _ = ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0));
        }
        Cmd::Restart => shutdown("/r"),
        Cmd::Shutdown => shutdown("/s"),
        Cmd::Quit => {
            let _ = DestroyWindow(main_hwnd());
        }
        Cmd::Customize => {}
    }
}

unsafe fn clipboard_text(hwnd: HWND) -> Option<String> {
    OpenClipboard(Some(hwnd)).ok()?;
    let mut out = None;
    if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
        let hg = HGLOBAL(h.0);
        let p = GlobalLock(hg) as *const u16;
        if !p.is_null() {
            let max = (GlobalSize(hg) / 2).min(100_000);
            let mut len = 0;
            while len < max && *p.add(len) != 0 {
                len += 1;
            }
            out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)));
            let _ = GlobalUnlock(hg);
        }
    }
    let _ = CloseClipboard();
    out
}

unsafe fn set_clipboard_text(hwnd: HWND, s: &str) {
    let wide: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else { return };
    let p = GlobalLock(hg) as *mut u16;
    if p.is_null() {
        let _ = GlobalFree(Some(hg));
        return;
    }
    std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
    let _ = GlobalUnlock(hg);
    // Once it is on the clipboard the memory belongs to Windows.
    let mut given = false;
    if OpenClipboard(Some(hwnd)).is_ok() {
        let _ = EmptyClipboard();
        given = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hg.0))).is_ok();
        let _ = CloseClipboard();
    }
    if !given {
        let _ = GlobalFree(Some(hg));
    }
}

/// File dialogs make the chosen folder the current one. Programs started from
/// here inherit it, and Windows looks for programs in it, so step out again.
fn leave_folder() {
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let _ = std::env::set_current_dir(home);
    }
}

/// Runs shell work on a thread of its own and posts the result to the window.
fn in_background<T: 'static>(msg: u32, work: impl FnOnce() -> T + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        post_box(msg, work());
        if com {
            CoUninitialize();
        }
    });
}

/// Shows an open or save dialog for layout files and returns the chosen path.
unsafe fn layout_dialog(save: bool) -> Option<String> {
    let hwnd = main_hwnd();
    let filter: Vec<u16> = "Orbit Start layout (*.json)\0*.json\0\0".encode_utf16().collect();
    let mut file = [0u16; 520];
    if save {
        for (i, c) in "orbit-layout.json".encode_utf16().enumerate() {
            file[i] = c;
        }
    }
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrDefExt: w!("json"),
        Flags: if save { OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST } else { OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST },
        ..Default::default()
    };
    with(|s| s.modal = true);
    let ok = if save { GetSaveFileNameW(&mut ofn) } else { GetOpenFileNameW(&mut ofn) };
    with(|s| s.modal = false);
    leave_folder();
    force_foreground(hwnd);
    if !ok.as_bool() {
        return None;
    }
    let len = file.iter().position(|&c| c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&file[..len]))
}

fn post_box<T>(msg: u32, value: T) {
    let ptr = Box::into_raw(Box::new(value));
    unsafe {
        if PostMessageW(Some(main_hwnd()), msg, WPARAM(0), LPARAM(ptr as isize)).is_err() {
            drop(Box::from_raw(ptr));
        }
    }
}

/// Runs the work the UI queued up. Never called while the UI state is borrowed.
unsafe fn run_pending() {
    loop {
        let Some(list) = with(|s| std::mem::take(&mut s.app.pending)) else { return };
        if list.is_empty() {
            return;
        }
        for p in list {
            match p {
                Pending::Hide => hide_menu(),
                Pending::Launch { target, admin } => apps::shell_open(&target, if admin { "runas" } else { "open" }),
                Pending::ContextApp(id) => {
                    let pinned = with(|s| s.app.is_pinned(&id)).unwrap_or(false);
                    let pin_label = if pinned { "Unpin from Start" } else { "Pin to Start" };
                    let names = with(|s| s.app.workspace_names()).unwrap_or_default();
                    let labels: Vec<String> = names.iter().map(|n| format!("Add to {n}")).collect();
                    let current = with(|s| s.app.current_custom_group(&id)).flatten();
                    let remove_label = current.as_ref().map(|c| format!("Remove from {}", c.1));
                    let mut items: Vec<(usize, &str)> =
                        vec![(1, "Open"), (2, "Run as administrator"), (0, ""), (3, pin_label), (0, "")];
                    for (i, l) in labels.iter().enumerate() {
                        items.push((10 + i, l.as_str()));
                    }
                    if names.len() < 8 {
                        items.push((9, "Add to new group"));
                    }
                    let publisher = with(|s| s.app.publisher_of(&id)).flatten();
                    let auto_label = publisher.as_ref().and_then(|p| {
                        let exists = with(|s| s.app.has_publisher_group(p)).unwrap_or(true);
                        (!exists && names.len() < 8).then(|| format!("New group: all apps by {p}"))
                    });
                    if let Some(l) = &auto_label {
                        items.push((7, l.as_str()));
                    }
                    if let Some(l) = &remove_label {
                        items.push((0, ""));
                        items.push((8, l.as_str()));
                    }
                    match popup(&items) {
                        7 => {
                            if let Some(p) = &publisher {
                                with(|s| s.app.add_publisher_group(p));
                            }
                        }
                        8 => {
                            if let Some((ws, _)) = &current {
                                with(|s| s.app.remove_from_workspace(*ws, &id));
                            }
                        }
                        9 => {
                            with(|s| s.app.add_to_workspace(None, &id));
                        }
                        n if n >= 10 => {
                            with(|s| s.app.add_to_workspace(Some(n - 10), &id));
                        }
                        1 => {
                            apps::shell_open(&id, "open");
                            hide_menu();
                        }
                        2 => {
                            apps::shell_open(&id, "runas");
                            hide_menu();
                        }
                        3 => {
                            with(|s| s.app.toggle_pin(&id));
                        }
                        _ => {}
                    }
                }
                Pending::PowerMenu => {
                    let pick = popup(&[(1, "Lock"), (2, "Sleep"), (3, "Sign out"), (0, ""), (4, "Restart"), (5, "Shut down")]);
                    let cmd = match pick {
                        1 => Some(Cmd::Lock),
                        2 => Some(Cmd::Sleep),
                        3 => Some(Cmd::SignOut),
                        4 => Some(Cmd::Restart),
                        5 => Some(Cmd::Shutdown),
                        _ => None,
                    };
                    if let Some(cmd) = cmd {
                        hide_menu();
                        power(cmd);
                    }
                }
                Pending::Power(cmd) => power(cmd),
                Pending::ContextWorkspace(i) => match popup(&[
                    (1, "Open all"),
                    (3, "Choose apps"),
                    (4, "Rename"),
                    (0, ""),
                    (2, "Delete group"),
                ]) {
                    1 => {
                        with(|s| s.app.launch_workspace(i));
                    }
                    3 => {
                        with(|s| s.app.edit_group(i, false));
                    }
                    4 => {
                        with(|s| s.app.edit_group(i, true));
                    }
                    2 => {
                        with(|s| s.app.delete_workspace(i));
                    }
                    _ => {}
                },
                Pending::Activate(h) => wins::activate(h),
                Pending::Run { file, params } => apps::shell_run(&file, &params),
                Pending::TaskbarChanged => sync_taskbar_settings(),
                Pending::AddWidget(page) => {
                    let items: Vec<(usize, &str)> =
                        Widget::ALL.iter().enumerate().map(|(i, w)| (i + 1, w.label())).collect();
                    let pick = popup(&items);
                    if pick >= 1 && pick <= Widget::ALL.len() {
                        with(|s| s.app.add_widget(page, Widget::ALL[pick - 1]));
                    }
                }
                Pending::Copy(text) => set_clipboard_text(main_hwnd(), &text),
                Pending::Export => {
                    if let Some(path) = layout_dialog(true) {
                        if let Some(layout) = with(|s| s.app.cfg.layout()) {
                            if let Ok(json) = serde_json::to_string_pretty(&layout) {
                                let _ = std::fs::write(path, json);
                            }
                        }
                    }
                }
                Pending::Import => {
                    if let Some(path) = layout_dialog(false) {
                        let layout = std::fs::read_to_string(path)
                            .ok()
                            .filter(|s| s.contains("\"orbit_layout\""))
                            .and_then(|s| serde_json::from_str::<Layout>(&s).ok());
                        if let Some(layout) = layout {
                            with(|s| {
                                s.app.replace_layout(layout);
                            });
                        }
                    }
                }
                Pending::Relayout => relayout(false),
                Pending::HookChanged => {
                    if let Some(on) = with(|s| s.app.cfg.hook_win_key) {
                        HOOK_ON.store(on, Ordering::Relaxed);
                    }
                }
                Pending::FetchNews => {
                    if let Some(url) = with(|s| s.app.cfg.news_url.clone()) {
                        in_background(WM_NEWS_READY, move || (news::fetch(&url), url));
                    }
                }
                Pending::RefreshApps => {
                    in_background(WM_APPS_READY, apps::index_apps);
                }
                Pending::RefreshFiles => {
                    in_background(WM_FILES_READY, apps::index_files);
                }
                Pending::LaunchAll(ids) => {
                    // A publisher's group can hold dozens of programs.
                    if ids.len() > 8 {
                        with(|s| s.modal = true);
                        let text = HSTRING::from(format!("Open all {} apps in this group?", ids.len()));
                        let answer = MessageBoxW(Some(main_hwnd()), &text, w!("Orbit Start"), MB_OKCANCEL | MB_ICONQUESTION);
                        with(|s| s.modal = false);
                        if answer != IDOK {
                            continue;
                        }
                    }
                    with(|s| {
                        s.app.pending.extend(ids.into_iter().map(|target| Pending::Launch { target, admin: false }));
                        s.app.pending.push(Pending::Hide);
                    });
                }
                Pending::GatherLists(wanted) => in_background(WM_LISTS_READY, move || wanted.gather()),
            }
        }
        invalidate();
    }
}

// ------------------------------------------------------------------- demo

/// Settings for a `--demo` run: a built-in layout plus optional overrides.
/// Nothing is read from or written to the user's settings file.
fn demo_config(value: &dyn Fn(&str) -> Option<String>) -> Config {
    config::DEMO.store(true, Ordering::Relaxed);
    let mut cfg = Config::default();
    if let Some(i) = value("--preset").and_then(|v| v.parse::<usize>().ok()) {
        if let Some((_, l)) = config::presets().into_iter().nth(i) {
            cfg.apply_layout(l);
        }
    }
    let parse = |k: &str| value(k).map(|v| format!("\"{v}\""));
    if let Some(s) = parse("--style").and_then(|v| serde_json::from_str(&v).ok()) {
        cfg.style = s;
    }
    if let Some(b) = parse("--backdrop").and_then(|v| serde_json::from_str(&v).ok()) {
        cfg.backdrop = b;
    }
    if let Some(t) = value("--theme") {
        cfg.theme = t;
    }
    if let Some(a) = value("--accent") {
        cfg.accent = a;
    }
    cfg.position = Position::Center;
    cfg.hook_win_key = false;
    cfg.hook_start_button = false;
    cfg.taskbar_info = false;
    cfg.pinned_initialized = false;
    cfg.sanitize();
    cfg
}

unsafe extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

thread_local! {
    static WALLPAPER: RefCell<Option<Gfx>> = const { RefCell::new(None) };
}

/// Covers the screen with a neutral gradient so screenshots show nothing of
/// the real desktop (the menu's translucent backdrop blurs what is behind it).
unsafe fn demo_wallpaper(gfx: &Gfx, hinst: HINSTANCE) {
    let wc = WNDCLASSW {
        lpfnWndProc: Some(plain_proc),
        hInstance: hinst,
        lpszClassName: w!("OrbitStartDemoWallpaper"),
        ..Default::default()
    };
    RegisterClassW(&wc);
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut mi);
    let r = mi.rcMonitor;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let Ok(hwnd) = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE,
        w!("OrbitStartDemoWallpaper"),
        w!("Orbit Start demo"),
        WS_POPUP,
        r.left,
        r.top,
        w,
        h,
        None,
        None,
        Some(hinst),
        None,
    ) else {
        return;
    };
    let Ok(mut g) = gfx.sibling(hwnd, w as u32, h as u32) else { return };
    // Four-corner gradient: deep blue, violet, rose, amber.
    let corners = [Color::rgb(0x1e2a6e), Color::rgb(0x6b3fa8), Color::rgb(0xc4527c), Color::rgb(0xf0a057)];
    let mix = |a: Color, b: Color, t: f32| Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    };
    g.begin();
    let cell = 16.0;
    let (fw, fh) = (w as f32, h as f32);
    let mut y = 0.0;
    while y < fh {
        let v = y / fh;
        let mut x = 0.0;
        while x < fw {
            let u = x / fw;
            let top = mix(corners[0], corners[1], u);
            let bottom = mix(corners[2], corners[3], u);
            g.fill_rect(gfx::Rect::new(x, y, cell + 1.0, cell + 1.0), mix(top, bottom, v));
            x += cell;
        }
        y += cell;
    }
    // A few soft glows.
    for (cx, cy, rad, c) in [
        (0.25, 0.35, 0.30, Color::rgb(0x8fb3ff)),
        (0.78, 0.25, 0.25, Color::rgb(0xff9ad5)),
        (0.60, 0.85, 0.35, Color::rgb(0xffd08a)),
    ] {
        for k in 0..12 {
            let f = 1.0 - k as f32 / 12.0;
            g.fill_circle(fw * cx, fh * cy, fw * rad * f, c.a(0.035));
        }
    }
    g.end();
    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), r.left, r.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    WALLPAPER.with(|s| *s.borrow_mut() = Some(g));
}

// ----------------------------------------------------------------- island

/// Small vector icons for the island, drawn in a 16 x 16 box.
fn island_icon(g: &mut Gfx, kind: &str, x: f32, y: f32, c: Color) {
    use gfx::Rect;
    match kind {
        // Processor: a chip with pins on every side.
        "cpu" => {
            g.stroke_rr(Rect::new(x + 3.0, y + 3.0, 10.0, 10.0), 2.0, c, 1.4);
            g.fill_rr(Rect::new(x + 6.0, y + 6.0, 4.0, 4.0), 1.0, c);
            for k in [6.0, 10.0] {
                g.line(x + k, y + 0.5, x + k, y + 2.5, c, 1.2);
                g.line(x + k, y + 13.5, x + k, y + 15.5, c, 1.2);
                g.line(x + 0.5, y + k, x + 2.5, y + k, c, 1.2);
                g.line(x + 13.5, y + k, x + 15.5, y + k, c, 1.2);
            }
        }
        // Graphics card: a board with a fan.
        "gpu" => {
            g.stroke_rr(Rect::new(x + 0.5, y + 3.5, 15.0, 9.0), 2.0, c, 1.4);
            g.stroke_circle(x + 6.0, y + 8.0, 2.6, c, 1.3);
            g.line(x + 10.5, y + 6.5, x + 13.0, y + 6.5, c, 1.2);
            g.line(x + 10.5, y + 9.5, x + 13.0, y + 9.5, c, 1.2);
            g.line(x + 2.5, y + 12.5, x + 2.5, y + 15.0, c, 1.2);
        }
        // Memory: a module with chips and contact teeth.
        "mem" => {
            g.stroke_rr(Rect::new(x + 0.5, y + 4.0, 15.0, 7.5), 1.5, c, 1.4);
            for k in 0..3 {
                g.fill_rr(Rect::new(x + 2.6 + k as f32 * 3.9, y + 6.2, 2.6, 3.2), 0.6, c);
            }
            for k in 0..4 {
                let lx = x + 2.5 + k as f32 * 3.6;
                g.line(lx, y + 12.0, lx, y + 14.5, c, 1.1);
            }
        }
        _ => {}
    }
}

/// Arrow pointing down (`down`) or up, 10 units tall.
fn island_arrow(g: &mut Gfx, x: f32, y: f32, down: bool, c: Color) {
    let (top, bottom) = (y, y + 10.0);
    g.line(x + 4.0, top, x + 4.0, bottom, c, 1.6);
    if down {
        g.polyline(&[(x + 0.5, bottom - 3.5), (x + 4.0, bottom), (x + 7.5, bottom - 3.5)], c, 1.6);
    } else {
        g.polyline(&[(x + 0.5, top + 3.5), (x + 4.0, top), (x + 7.5, top + 3.5)], c, 1.6);
    }
}

/// Mini area graph of the last minute.
fn island_spark(g: &mut Gfx, data: &[f32], r: gfx::Rect, c: Color) {
    g.line(r.x, r.bottom(), r.right(), r.bottom(), c.a(0.25), 1.0);
    if data.len() < 2 {
        return;
    }
    let step = r.w / 59.0;
    let x0 = r.right() - (data.len() - 1) as f32 * step;
    let pts: Vec<(f32, f32)> =
        data.iter().enumerate().map(|(k, v)| (x0 + k as f32 * step, r.bottom() - v.clamp(0.0, 1.0) * r.h)).collect();
    let mut area = pts.clone();
    area.push((r.right(), r.bottom()));
    area.push((x0, r.bottom()));
    g.fill_poly(&area, c.a(0.25));
    g.polyline(&pts, c, 1.3);
}

fn temp_color(t: f32, normal: Color) -> Color {
    if t >= 85.0 {
        Color::rgb(0xff6b5b)
    } else if t >= 70.0 {
        Color::rgb(0xf2c14e)
    } else {
        normal
    }
}

/// Left edge of the folder pill; the Wi-Fi pill before it is optional.
fn island_folders_x(wifi: bool) -> f32 {
    ISL_STATS_W + ISL_GAP + if wifi { ISL_WIFI_W + ISL_GAP } else { 0.0 }
}

fn island_width(wifi: bool) -> f32 {
    island_folders_x(wifi) + ISL_BTN * ISL_FOLDERS.len() as f32 + 12.0
}

fn draw_island(g: &mut Gfx, app: &App, h: f32) {
    use gfx::{ts, Rect};
    let t = app.theme;
    let st = app.stats();
    g.begin();
    let pill = |g: &mut Gfx, r: Rect| {
        g.fill_rr(r, 12.0, t.bg.a(0.93));
        g.stroke_rr(r, 12.0, t.card.a(0.12), 1.0);
    };
    pill(g, Rect::new(0.0, 0.0, ISL_STATS_W, h));
    let row1 = Rect::new(0.0, h / 2.0 - 15.0, 0.0, 15.0);
    let row2 = Rect::new(0.0, h / 2.0 + 1.0, 0.0, 14.0);
    let divider = |g: &mut Gfx, x: f32| g.fill_rect(Rect::new(x, h * 0.24, 1.0, h * 0.52), t.card.a(0.14));
    let spark_r = |x: f32| Rect::new(x, h / 2.0 - 9.0, 40.0, 18.0);

    // Network: arrows, both speeds, and a graph of downloads.
    let (down_c, up_c) = (Color::rgb(0xa78bfa), Color::rgb(0x4fd1c5));
    let rate = |v: Option<f32>| v.map(|v| format!("{}/s", sysinfo::fmt_rate(v))).unwrap_or_else(|| "–".into());
    let mut x = 12.0;
    island_arrow(g, x, row1.y + 2.5, true, down_c);
    island_arrow(g, x, row2.y + 2.0, false, up_c);
    g.text(&rate(st.net_down), Rect::new(x + 12.0, row1.y, 56.0, row1.h), ts(12.0).semi(), t.fg);
    g.text(&rate(st.net_up), Rect::new(x + 12.0, row2.y, 56.0, row2.h), ts(11.5), t.dim);
    island_spark(g, &app.history("net"), spark_r(x + 70.0), down_c);
    x += 118.0;
    divider(g, x);
    x += 10.0;

    // CPU, GPU, memory: icon, graph, value, and temperature (or size) below it.
    let gb = |v: f32| if v >= 10.0 { format!("{v:.0} GB") } else { format!("{v:.1} GB") };
    let items: [(&str, Option<f32>, Option<String>, Color, Color); 3] = [
        (
            "cpu",
            Some(st.cpu),
            st.cpu_temp.map(|c| format!("{c:.0}°")),
            Color::rgb(0x4ea8ff),
            st.cpu_temp.map(|c| temp_color(c, t.dim)).unwrap_or(t.dim),
        ),
        (
            "gpu",
            st.gpu,
            st.gpu_temp.map(|c| format!("{c:.0}°")),
            Color::rgb(0x34c38f),
            st.gpu_temp.map(|c| temp_color(c, t.dim)).unwrap_or(t.dim),
        ),
        ("mem", Some(st.mem), Some(gb(st.mem_used_gb)), Color::rgb(0xff7eb6), t.dim),
    ];
    for (i, (key, val, sub, col, sub_col)) in items.into_iter().enumerate() {
        island_icon(g, key, x, h / 2.0 - 8.0, col);
        island_spark(g, &app.history(key), spark_r(x + 22.0), col);
        let tx = x + 68.0;
        let v = val.map(|v| format!("{:.0}%", v * 100.0)).unwrap_or_else(|| "–".into());
        match sub {
            Some(sub) => {
                g.text(&v, Rect::new(tx, row1.y, 42.0, row1.h), ts(12.0).semi(), t.fg);
                g.text(&sub, Rect::new(tx, row2.y, 46.0, row2.h), ts(11.0), sub_col);
            }
            None => g.text(&v, Rect::new(tx, 0.0, 42.0, h), ts(12.0).semi(), t.fg),
        }
        x += 106.0;
        if i < 2 {
            divider(g, x - 8.0);
        }
    }

    // Devices on the Wi-Fi; the whole pill blinks when the number changes.
    if app.island_wifi {
        let r = Rect::new(ISL_STATS_W + ISL_GAP, 0.0, ISL_WIFI_W, h);
        pill(g, r);
        let (icon_c, text_c) = match app.wifi_lit() {
            Some(c) => {
                g.fill_rr(r, 12.0, c);
                (Color::rgb(0xffffff), Color::rgb(0xffffff))
            }
            None => (t.accent, t.fg),
        };
        g.text("\u{E701}", Rect::new(r.x + 10.0, 0.0, 24.0, h), ts(17.0).icon().center(), icon_c);
        let n = match app.wifi.status {
            wifi::Status::Count(n) => n.to_string(),
            _ => "…".into(),
        };
        g.text(&n, Rect::new(r.x + 36.0, 0.0, 28.0, h), ts(16.0).semi().center(), text_c);
    }

    let fx = island_folders_x(app.island_wifi);
    pill(g, Rect::new(fx, 0.0, ISL_BTN * ISL_FOLDERS.len() as f32 + 12.0, h));
    for (i, (glyph, _)) in ISL_FOLDERS.iter().enumerate() {
        g.text(glyph, Rect::new(fx + 6.0 + i as f32 * ISL_BTN, 0.0, ISL_BTN, h), ts(16.0).icon().center(), t.fg);
    }
    g.end();
}

/// Once a second: place the island in the taskbar's free space, refresh the
/// numbers, or hide it when it does not fit or something is full screen.
unsafe fn island_tick() {
    let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) else {
        // Explorer is restarting: there is no taskbar to sit on.
        let island = with(|s| {
            s.island_live = false;
            s.app.island_on = false;
            s.app.tick();
            s.island.as_ref().map(|i| i.0)
        });
        if let Some(ih) = island.flatten() {
            let _ = ShowWindow(ih, SW_HIDE);
        }
        return;
    };
    let mut tb = RECT::default();
    let _ = GetWindowRect(tray, &mut tb);
    let k = GetDpiForWindow(tray).max(96) as f32 / 96.0;
    let full = fullscreen_app(tray);
    let busy = full.is_some();
    let place = with(|s| {
        let on = s.app.cfg.taskbar_info;
        let Some((ih, ig)) = s.island.as_mut() else { return None };
        let m = (4.0 * k) as i32;
        let h = tb.bottom - tb.top - 2 * m;
        let x = tb.left + m + (6.0 * k) as i32;
        let width = |wifi: bool| (island_width(wifi) * k).round() as i32;
        // Unknown button positions count as no room.
        let room = |w: i32| taskbar::leftmost().is_some_and(|left| x + w + ((16.0 * k) as i32) < left);
        // The Wi-Fi pill goes first when space is short.
        let wifi = s.app.cfg.taskbar_wifi && s.app.wifi.status != wifi::Status::Off && room(width(true));
        s.app.island_wifi = wifi;
        let w = width(wifi);
        let fits = room(w) && h > 10 && IsWindowVisible(tray).as_bool();
        let live = on && fits && !busy;
        if live != s.island_live {
            log(&format!(
                "island {} (enabled={on} fits={fits} fullscreen={})",
                if live { "shown" } else { "hidden" },
                full.as_deref().unwrap_or("no")
            ));
        }
        s.island_live = live;
        s.app.island_on = s.island_live;
        // Also when hidden, so that nothing is measured during a game.
        s.app.tick();
        if !s.island_live {
            return Some((*ih, None));
        }
        ig.resize(w as u32, h as u32);
        ig.set_scale(k);
        draw_island(ig, &s.app, h as f32 / k);
        // A demo island sits above the taskbar, clear of the real one.
        let y = if s.app.demo { tb.top - h - m } else { tb.top + m };
        Some((*ih, Some((x, y, w, h))))
    });
    match place.flatten() {
        Some((ih, Some((x, y, w, h)))) => {
            let _ = SetWindowPos(ih, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        Some((ih, None)) => {
            let _ = ShowWindow(ih, SW_HIDE);
        }
        None => {}
    }
}

/// Shows the current Wi-Fi number wherever it is on screen.
unsafe fn redraw_wifi() {
    let (menu, island) = with(|s| (s.visible, s.island_live)).unwrap_or_default();
    if island {
        island_tick();
    }
    if menu {
        invalidate();
    }
}

/// Made-up numbers for a demo run: a device joins or leaves every 12 seconds.
fn demo_wifi() {
    let gateway = Some(std::net::Ipv4Addr::new(192, 0, 2, 1));
    let mut before = None;
    let names = ["Alex-Phone", "Living-room-TV", "Tablet", "Printer", "Sam-Phone"];
    for n in [4u32, 5, 6, 5].into_iter().cycle() {
        let change = before.map(|b| (b, n));
        let who = before.map(|b: u32| names[b.max(n) as usize - 2].to_string());
        let names = names[..n as usize - 1].iter().map(|s| s.to_string()).collect();
        post_box(WM_WIFI, wifi::Update { status: wifi::Status::Count(n), gateway, change, who, names });
        before = Some(n);
        std::thread::sleep(std::time::Duration::from_secs(12));
    }
}

/// Programs whose screen-covering windows are overlays (taskbar previews,
/// flyouts, the touch keyboard, the screen snip), not full-screen content.
const SHELL_OVERLAYS: [&str; 9] = [
    "explorer.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "textinputhost.exe",
    "screenclippinghost.exe",
    "snippingtool.exe",
    "lockapp.exe",
    "orbit-start.exe",
];

/// When the window in front really covers the whole taskbar monitor (a game,
/// a video, a slideshow), returns a short description of it for the log.
/// Windows' own "busy" state is not used: it also reports ordinary windows.
unsafe fn fullscreen_app(tray: HWND) -> Option<String> {
    let fg = GetForegroundWindow();
    if fg.is_invalid() || fg == tray {
        return None;
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(fg, &mut cls);
    let class = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
    if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
        || class.starts_with("OrbitStart")
    {
        return None;
    }
    // Tool windows and windows that never take focus are overlays.
    let ex = GetWindowLongW(fg, GWL_EXSTYLE) as u32;
    if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
        return None;
    }
    let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONULL);
    if mon.is_invalid() || mon != MonitorFromWindow(tray, MONITOR_DEFAULTTONEAREST) {
        return None;
    }
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mut r = RECT::default();
    if !GetMonitorInfoW(mon, &mut mi).as_bool() || GetWindowRect(fg, &mut r).is_err() {
        return None;
    }
    let m = mi.rcMonitor;
    if !(r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom) {
        return None;
    }
    let exe = wins::exe_of(fg.0 as isize).unwrap_or_default();
    let file = wins::file_name(&exe).to_ascii_lowercase();
    if SHELL_OVERLAYS.contains(&file.as_str()) {
        return None;
    }
    Some(format!("{file} {class}"))
}

unsafe extern "system" fn island_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => island_tick(),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONUP => {
            let k = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            let x = mouse_pos(lp).0 / k;
            if x < ISL_STATS_W {
                let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
                apps::shell_open(&format!("{root}\\System32\\taskmgr.exe"), "open");
            } else {
                let (wifi, page) = with(|s| (s.app.island_wifi, s.app.router_page())).unwrap_or_default();
                if wifi && x < island_folders_x(true) - ISL_GAP {
                    if let Some(page) = page {
                        apps::shell_open(&page, "open");
                    }
                    return LRESULT(0);
                }
                let i = ((x - island_folders_x(wifi) - 6.0) / ISL_BTN).floor();
                if i >= 0.0 && (i as usize) < ISL_FOLDERS.len() {
                    apps::shell_open(ISL_FOLDERS[i as usize].1, "open");
                }
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

// ------------------------------------------------------------------- tray

unsafe fn make_icon() -> HICON {
    const N: usize = 32;
    let mut px = vec![0u8; N * N * 4];
    for (ty, tx) in [(3usize, 3usize), (3, 17), (17, 3), (17, 17)] {
        for y in 0..12 {
            for x in 0..12 {
                let corner = (x == 0 || x == 11) && (y == 0 || y == 11);
                if !corner {
                    let i = ((ty + y) * N + tx + x) * 4;
                    px[i..i + 4].copy_from_slice(&[0xff, 0x9c, 0x3b, 0xff]);
                }
            }
        }
    }
    let mask = vec![0u8; N * N / 8];
    CreateIcon(None, N as i32, N as i32, 1, 32, mask.as_ptr(), px.as_ptr()).unwrap_or_default()
}

unsafe fn tray(hwnd: HWND, add: bool) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        ..Default::default()
    };
    if add {
        nid.hIcon = make_icon();
        for (i, c) in "Orbit Start".encode_utf16().enumerate() {
            nid.szTip[i] = c;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        // The notification area keeps its own copy.
        let _ = DestroyIcon(nid.hIcon);
    } else {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

// ----------------------------------------------------------------- window

fn mouse_pos(lp: LPARAM) -> (f32, f32) {
    ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) {
        // Explorer restarted: put the tray icon back and re-read the taskbar.
        tray(hwnd, true);
        ping_taskbar();
        return LRESULT(0);
    }
    if msg != 0 && msg == SHELLHOOK.load(Ordering::Relaxed) {
        match wp.0 & 0x7fff {
            // Taskbar buttons come and go with windows, which moves Start.
            1 => {
                with(|s| s.app.win_created(lp.0));
                ping_taskbar();
            }
            2 => {
                with(|s| s.app.win_destroyed(lp.0));
                ping_taskbar();
            }
            _ => {}
        }
        return LRESULT(0);
    }
    match msg {
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => ping_taskbar(),
        WM_STATS => {
            let st = Box::from_raw(lp.0 as *mut sysinfo::Stats);
            with(|s| s.app.set_stats(*st));
        }
        WM_WIFI => {
            let u = Box::from_raw(lp.0 as *mut wifi::Update);
            if let Some((a, b)) = u.change {
                log(&format!("wi-fi devices {a} -> {b}"));
            }
            if with(|s| s.app.set_wifi(*u)) == Some(true) {
                SetTimer(Some(hwnd), BLINK_TIMER, 250, None);
            }
            redraw_wifi();
        }
        WM_TIMER if wp.0 == BLINK_TIMER => {
            if with(|s| s.app.wifi_blinking()) == Some(false) {
                let _ = KillTimer(Some(hwnd), BLINK_TIMER);
            }
            redraw_wifi();
        }
        WM_POWERBROADCAST => {
            // Back from sleep: hooks and taskbar positions may be stale.
            if wp.0 as u32 == PBT_APMRESUMEAUTOMATIC || wp.0 as u32 == PBT_APMRESUMESUSPEND {
                tell_hook_thread(WM_APP);
                ping_taskbar();
            }
            return LRESULT(1);
        }
        // Signing out or shutting down: the menu may never get to close.
        WM_QUERYENDSESSION => {
            with(|s| s.app.save_if_dirty());
            return LRESULT(1);
        }
        WM_ENDSESSION => {
            with(|s| s.app.save_if_dirty());
        }
        WM_TOGGLE => toggle(),
        WM_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => {
                // Clicking the tray icon first deactivates (and hides) the menu;
                // do not immediately reopen it.
                let just_hidden = with(|s| !s.visible && s.last_hide.elapsed().as_millis() < 350).unwrap_or(false);
                if !just_hidden {
                    toggle();
                }
            }
            WM_RBUTTONUP => match popup(&[(1, "Open"), (2, "Customize"), (0, ""), (3, "Quit Orbit Start")]) {
                1 => show_menu(),
                2 => {
                    show_menu();
                    with(|s| s.app.view = ui::View::Settings);
                    invalidate();
                }
                3 => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            },
            _ => {}
        },
        WM_APPS_READY => {
            let v = Box::from_raw(lp.0 as *mut Vec<apps::AppEntry>);
            with(|s| s.app.set_apps(*v));
            invalidate();
        }
        WM_FILES_READY => {
            let v = Box::from_raw(lp.0 as *mut Vec<apps::FileEntry>);
            with(|s| s.app.files = *v);
        }
        WM_LISTS_READY => {
            let v = Box::from_raw(lp.0 as *mut ui::Lists);
            with(|s| s.app.set_lists(*v));
            invalidate();
        }
        WM_ICON_READY => {
            let d = Box::from_raw(lp.0 as *mut apps::IconData);
            with(|s| s.app.set_icon(&mut s.gfx, *d));
            invalidate();
        }
        WM_NEWS_READY => {
            let (items, url) = *Box::from_raw(lp.0 as *mut (Vec<news::NewsItem>, String));
            with(|s| s.app.set_news(&url, items));
            invalidate();
        }
        WM_TIMER if wp.0 == 2 => {
            // Open animation: ease the content up to its resting position.
            let done = with(|s| {
                s.anim = s.anim.saturating_sub(1);
                let f = s.anim as f32 / ANIM_STEPS as f32;
                s.gfx.set_offset(18.0 * f * f);
                s.anim == 0
            });
            if done != Some(false) {
                let _ = KillTimer(Some(hwnd), 2);
            }
        }
        WM_TIMER => {
            let fg = GetForegroundWindow();
            let close = with(|s| {
                if !s.visible {
                    return false;
                }
                if !s.island_live {
                    s.app.tick();
                }
                // Safety net for a missed "lost focus" notification.
                if fg == hwnd {
                    s.was_active = true;
                    s.away = 0;
                } else if s.was_active && !s.pin && !s.modal {
                    s.away += 1;
                }
                s.away >= 2
            });
            if close == Some(true) {
                hide_menu();
            } else {
                invalidate();
            }
        }
        WM_CLICKAWAY => {
            if with(|s| s.visible && !s.pin && !s.modal).unwrap_or(false) {
                hide_menu();
            }
        }
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            let again = with(|s| {
                if s.visible {
                    s.app.draw(&mut s.gfx)
                }
                std::mem::take(&mut s.app.redraw)
            });
            if again == Some(true) {
                invalidate();
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lp);
            let redraw = with(|s| {
                if !s.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    s.tracking = TrackMouseEvent(&mut tme).is_ok();
                }
                s.app.mouse_move(x / s.k, y / s.k)
            });
            if redraw == Some(true) {
                invalidate();
            }
        }
        WM_MOUSELEAVE => {
            let redraw = with(|s| {
                s.tracking = false;
                s.app.mouse_leave()
            });
            if redraw == Some(true) {
                invalidate();
            }
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lp);
            SetCapture(hwnd);
            with(|s| s.app.mouse_down(x / s.k, y / s.k));
            invalidate();
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lp);
            let _ = ReleaseCapture();
            with(|s| s.app.mouse_up(x / s.k, y / s.k));
            run_pending();
            invalidate();
        }
        WM_RBUTTONUP => {
            let (x, y) = mouse_pos(lp);
            with(|s| s.app.right_click(x / s.k, y / s.k));
            run_pending();
            invalidate();
        }
        WM_MOUSEWHEEL => {
            let notches = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
            if with(|s| s.app.wheel(notches)) == Some(true) {
                invalidate();
            }
        }
        WM_CHAR => {
            let unit = wp.0 as u16;
            let ch = if (0xD800..0xDC00).contains(&unit) {
                HIGH_SURROGATE.with(|h| h.set(unit));
                None
            } else if (0xDC00..0xE000).contains(&unit) {
                let hi = HIGH_SURROGATE.with(|h| h.replace(0));
                char::decode_utf16([hi, unit]).next().and_then(|r| r.ok())
            } else {
                char::from_u32(unit as u32)
            };
            if let Some(ch) = ch {
                if with(|s| s.app.on_char(ch)) == Some(true) {
                    invalidate();
                }
            }
        }
        WM_KEYDOWN => {
            let vk = wp.0 as u32;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if ctrl && vk == 0x56 {
                if let Some(text) = clipboard_text(hwnd) {
                    with(|s| s.app.paste(&text));
                }
            } else {
                with(|s| s.app.on_key(vk, ctrl));
            }
            run_pending();
            invalidate();
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) as u32 != WA_INACTIVE {
                with(|s| s.was_active = true);
            }
            if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                let auto_hide = with(|s| s.visible && !s.pin && !s.modal).unwrap_or(false);
                if auto_hide {
                    hide_menu();
                }
            }
        }
        WM_CLOSE => hide_menu(),
        WM_DESTROY => {
            with(|s| s.app.on_hide());
            // Give the taskbar its normal shape back before leaving.
            taskbar::restore();
            tray(hwnd, false);
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

fn main() {
    // The release build aborts on a panic with no message; record where it happened.
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current().name().unwrap_or("worker").to_string();
        log(&format!("panic on {thread} thread: {info}"));
    }));
    log(&format!("starting {}", std::env::args().skip(1).collect::<Vec<_>>().join(" ")));
    // Early in sign-in the graphics or shell may not be ready yet; try again.
    for attempt in 1..=10 {
        match real_main() {
            Ok(()) => {
                log("exit");
                return;
            }
            Err(e) => {
                log(&format!("start attempt {attempt} failed: {e}"));
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }
}

fn real_main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        leave_folder();

        // Keep the sign-in registration in place. This runs before the
        // single-instance check on purpose: launching the program by hand
        // repairs the registration even while another copy is running.
        if !flag("--pin") && !flag("--demo") && Config::load().autostart && !sysinfo::autostart_ok() {
            sysinfo::set_autostart(true);
            log("registered to start at sign-in");
        }

        // Single instance: a second launch just opens the running menu.
        // A demo runs next to the user's own copy.
        let demo = flag("--demo");
        // A name of its own, so that starting the real menu never finds the demo.
        let class = if demo { w!("OrbitStartMenu.Demo") } else { CLASS };
        let mut already = false;
        let name = if demo { w!("OrbitStartMenu.Demo") } else { w!("OrbitStartMenu.SingleInstance") };
        // Held until the process ends, also across start attempts: a second
        // attempt must not mistake the first one for another copy.
        if !MUTEX_HELD.load(Ordering::Relaxed) {
            let _mutex = CreateMutexW(None, true, name)?;
            already = GetLastError() == ERROR_ALREADY_EXISTS;
            MUTEX_HELD.store(!already, Ordering::Relaxed);
        }
        if already {
            if let Ok(existing) = FindWindowW(class, PCWSTR::null()) {
                let _ = PostMessageW(Some(existing), WM_TOGGLE, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }

        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
            class,
            w!("Orbit Start"),
            WS_POPUP,
            0,
            0,
            400,
            400,
            None,
            None,
            Some(hinst),
            None,
        )?;
        MAIN_HWND.store(hwnd.0 as isize, Ordering::Relaxed);

        let mut cfg = if demo { demo_config(&value) } else { Config::load() };
        if demo && flag("--island") {
            cfg.taskbar_info = true;
        }
        let software = cfg.renderer != "gpu";
        // Early in sign-in the graphics system may not be ready yet.
        let mut attempt = 0;
        let mut gfx = loop {
            match Gfx::new(hwnd, 400, 400, software).or_else(|_| Gfx::new(hwnd, 400, 400, true)) {
                Ok(g) => break g,
                Err(e) if attempt < 20 => {
                    attempt += 1;
                    log(&format!("graphics not ready (attempt {attempt}): {e}"));
                    std::thread::sleep(std::time::Duration::from_secs(3));
                }
                Err(e) => return Err(e),
            }
        };

        let (icon_tx, icon_rx) = std::sync::mpsc::channel();
        let raw = hwnd.0 as isize;
        std::thread::spawn(move || apps::icon_worker(icon_rx, raw, WM_ICON_READY));
        in_background(WM_APPS_READY, apps::index_apps);

        if demo {
            demo_wallpaper(&gfx, hinst);
        }
        let mut app = App::new(cfg, icon_tx);
        if demo {
            app.enable_demo();
        } else {
            app.avatar = sysinfo::avatar_path().and_then(|p| gfx.load_image(&p));
        }
        if let Some(p) = value("--page").and_then(|p| p.parse::<usize>().ok()) {
            app.page = p;
        }
        HOOK_ON.store(app.cfg.hook_win_key && !flag("--no-hook"), Ordering::Relaxed);

        SHELL.with(|s| {
            *s.borrow_mut() = Some(Shell {
                gfx,
                app,
                visible: false,
                pin: flag("--pin"),
                modal: false,
                k: 1.0,
                last_hide: Instant::now(),
                tracking: false,
                was_active: false,
                away: 0,
                anim: 0,
                island: None,
                island_live: false,
            })
        });

        // Island window in the taskbar's free space (shares the menu's graphics device).
        let iwc = WNDCLASSW {
            lpfnWndProc: Some(island_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_HAND)?,
            lpszClassName: ISLAND_CLASS,
            ..Default::default()
        };
        RegisterClassW(&iwc);
        if let Ok(ih) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE,
            ISLAND_CLASS,
            w!("Orbit Start island"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(hinst),
            None,
        ) {
            with(|s| {
                if let Ok(ig) = s.gfx.sibling(ih, 10, 10) {
                    s.island = Some((ih, ig));
                }
            });
            if !flag("--no-island") {
                SetTimer(Some(ih), 1, 1000, None);
            }
        }

        tray(hwnd, true);
        std::thread::spawn(hook_thread);

        let (stats_tx, stats_rx) = std::sync::mpsc::channel();
        with(|s| s.app.stats_wake = Some(stats_tx));
        std::thread::spawn(move || stats_thread(stats_rx));
        with(|s| s.app.watch_wifi());
        if demo {
            std::thread::spawn(demo_wifi);
        } else {
            std::thread::spawn(|| wifi::worker(|u| post_box(WM_WIFI, u)));
        }

        // Window open/close notifications (for "recently closed").
        SHELLHOOK.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        log("ready");
        let _ = RegisterShellHookWindow(hwnd);

        // Taskbar thread: Start button position and taskbar shape.
        NO_HOOKS.store(flag("--no-hook"), Ordering::Relaxed);
        let (tb_tx, tb_rx) = std::sync::mpsc::channel();
        if let Ok(mut slot) = TASKBAR_TX.lock() {
            *slot = Some(tb_tx);
        }
        sync_taskbar_settings();
        if demo {
            taskbar::look_only();
        }
        std::thread::spawn(move || taskbar::worker(tb_rx));

        if flag("--show") {
            show_menu();
            match value("--view").as_deref() {
                Some("apps") => {
                    with(|s| s.app.view = ui::View::AllApps);
                }
                Some("settings") => {
                    with(|s| s.app.view = ui::View::Settings);
                }
                Some("clocks") => {
                    with(|s| s.app.view = ui::View::Clocks);
                }
                _ => {}
            }
            if let Some(q) = value("--query") {
                with(|s| s.app.paste(&q));
            }
            invalidate();
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        tell_hook_thread(WM_QUIT);
        // Release the graphics objects here; left to the end of the process,
        // that happens too late and crashes while closing.
        drop(WALLPAPER.with(|w| w.borrow_mut().take()));
        drop(SHELL.with(|s| s.borrow_mut().take()));
    }
    Ok(())
}
