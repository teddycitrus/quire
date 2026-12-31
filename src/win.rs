//! The window: message handling, frame pacing and the parts of the system that call back
//! into it.

use crate::app::*;
use crate::gfx::{self, Gfx};
use crate::keys::Combo;
use crate::shell;
use crate::store::*;
use crate::ui::Cursor;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

const WM_WAKE: u32 = WM_APP + 1;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static CLOCK: Cell<Option<Instant>> = const { Cell::new(None) };
    static CLICK: Cell<(u32, i32, i32, u32)> = const { Cell::new((0, 0, 0, 0)) };
    static SHOWN: Cell<Cursor> = const { Cell::new(Cursor::Arrow) };
    static HIGH: Cell<u16> = const { Cell::new(0) };
    static TINT: Cell<u32> = const { Cell::new(u32::MAX) };
}

/// Run `f` on the app, unless the app is already busy further up the stack.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn scale_of(h: HWND) -> f32 {
    unsafe { GetDpiForWindow(h).max(48) as f32 / 96.0 }
}

fn client(h: HWND) -> (u32, u32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut r);
    }
    ((r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32)
}

fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// Match the title bar to the page so the window reads as one surface.
fn tint_frame(h: HWND, a: &App) {
    let dim = |c: crate::geom::Color| crate::geom::rgb(0).mix(c, a.store.settings.look.brightness).colorref();
    let (page, text) = (dim(a.pal.page), dim(a.pal.muted));
    if TINT.replace(page) == page {
        return;
    }
    let dark = BOOL::from(a.pal.dark);
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), 4);
        let _ = DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, (&raw const page).cast(), 4);
        let _ = DwmSetWindowAttribute(h, DWMWA_TEXT_COLOR, (&raw const text).cast(), 4);
    }
}

fn draw(h: HWND, vsync: bool) {
    let now = Instant::now();
    let dt = CLOCK.replace(Some(now)).map_or(0.0, |t| (now - t).as_secs_f32());
    let ok = with(|a| {
        a.tick(dt);
        a.frame(dt);
        tint_frame(h, a);
        set_cursor(a.ui.cursor);
        !a.is_lost() && a.g.present(vsync)
    });
    if ok == Some(false) {
        rebuild(h);
    }
}

/// The driver was updated, crashed, or the laptop switched graphics cards.
fn rebuild(h: HWND) {
    if let Some(dw) = with(|a| a.g.dw.clone())
        && let Ok(g) = Gfx::new(Some(h), dw, client(h), scale_of(h))
    {
        with(|a| a.new_device(g));
    }
}

fn set_cursor(c: Cursor) {
    if SHOWN.replace(c) != c {
        unsafe { SetCursor(cursor(c)) };
    }
}

fn cursor(c: Cursor) -> Option<HCURSOR> {
    let id = match c {
        Cursor::Arrow => IDC_ARROW,
        Cursor::Hand => IDC_HAND,
        Cursor::Text => IDC_IBEAM,
        Cursor::Wait => IDC_APPSTARTING,
        Cursor::Resize => IDC_SIZEWE,
    };
    unsafe { LoadCursorW(None, id).ok() }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let point = || {
        let s = scale_of(h);
        ((l.0 as i16) as f32 / s, ((l.0 >> 16) as i16) as f32 / s)
    };
    let ev = |e: Ev| {
        with(|a| a.event(e));
    };
    unsafe {
        match m {
            WM_MOUSEMOVE => {
                let (x, y) = point();
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                ev(Ev::Move(x, y));
            }
            WM_MOUSELEAVE => ev(Ev::Leave),
            WM_LBUTTONDOWN => {
                let (px, py) = ((l.0 as i16) as i32, ((l.0 >> 16) as i16) as i32);
                let now = GetMessageTime() as u32;
                let (t, x, y, n) = CLICK.get();
                let near = (px - x).abs() <= GetSystemMetrics(SM_CXDOUBLECLK) && (py - y).abs() <= GetSystemMetrics(SM_CYDOUBLECLK);
                let n = if near && now.wrapping_sub(t) <= GetDoubleClickTime() { n % 3 + 1 } else { 1 };
                CLICK.set((now, px, py, n));
                SetCapture(h);
                let (x, y) = point();
                ev(Ev::Move(x, y));
                ev(Ev::Down { clicks: n, shift: key_down(VK_SHIFT) });
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let (x, y) = point();
                ev(Ev::Move(x, y));
                ev(Ev::Up);
            }
            WM_RBUTTONUP => {
                let (x, y) = point();
                ev(Ev::Move(x, y));
                ev(Ev::Context);
            }
            WM_XBUTTONUP => {
                // Side buttons go back and forward through pages.
                ev(Ev::Key(Combo { vk: if (w.0 >> 16) & 1 != 0 { 0x25 } else { 0x27 }, ctrl: false, shift: false, alt: (w.0 >> 16) & 1 != 0 }));
                return LRESULT(1);
            }
            WM_MOUSEWHEEL => {
                let mut lines = 3u32;
                let _ = SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&raw mut lines).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                let lines = if lines > 20 { 12.0 } else { lines as f32 };
                let d = ((w.0 >> 16) as i16) as f32 / 120.0;
                ev(Ev::Wheel { dy: d * lines * 36.0, dx: 0.0, ctrl: w.0 & 8 != 0 });
            }
            WM_MOUSEHWHEEL => {
                let d = ((w.0 >> 16) as i16) as f32 / 120.0;
                ev(Ev::Wheel { dy: 0.0, dx: d * 100.0, ctrl: false });
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let k = Combo { vk: w.0 as u16, ctrl: key_down(VK_CONTROL), shift: key_down(VK_SHIFT), alt: key_down(VK_MENU) };
                // Alt+F4 and the system menu belong to Windows.
                if k.alt && matches!(k.vk, 0x73 | 0x20 | 0x12) || k.vk == 0x79 {
                    return DefWindowProcW(h, m, w, l);
                }
                ev(Ev::Key(k));
            }
            WM_SYSCHAR => {}
            WM_CHAR => {
                let u = w.0 as u16;
                let c = match u {
                    0xD800..=0xDBFF => {
                        HIGH.set(u);
                        None
                    }
                    0xDC00..=0xDFFF => char::decode_utf16([HIGH.replace(0), u]).next().and_then(|c| c.ok()),
                    _ => char::from_u32(u as u32),
                };
                if let Some(c) = c {
                    ev(Ev::Char(c));
                }
            }
            WM_SETCURSOR if l.0 & 0xFFFF == HTCLIENT as isize => {
                SetCursor(cursor(SHOWN.get()));
                return LRESULT(1);
            }
            WM_SIZE => {
                if w.0 != SIZE_MINIMIZED as usize {
                    let (px, s) = (client(h), scale_of(h));
                    with(|a| a.resized(px, s));
                    draw(h, false);
                }
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_GETMINMAXINFO => {
                let s = scale_of(h);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (380.0 * s) as i32, y: (360.0 * s) as i32 };
            }
            WM_PAINT => {
                let _ = ValidateRect(Some(h), None);
                with(|a| a.dirty = true);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_WAKE => {
                with(|a| {
                    a.poll();
                });
            }
            WM_DROPFILES => {
                let d = HDROP(w.0 as *mut _);
                let n = DragQueryFileW(d, u32::MAX, None);
                let files: Vec<PathBuf> = (0..n)
                    .map(|i| {
                        let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1];
                        let k = DragQueryFileW(d, i, Some(&mut b)) as usize;
                        PathBuf::from(String::from_utf16_lossy(&b[..k]))
                    })
                    .collect();
                DragFinish(d);
                let _ = SetForegroundWindow(h);
                with(|a| a.drop_files(files));
            }
            WM_ACTIVATE => {
                if w.0 & 0xFFFF != 0 {
                    with(|a| a.sync_settings());
                } else {
                    with(|a| a.pace.pause());
                }
                return DefWindowProcW(h, m, w, l);
            }
            WM_SETTINGCHANGE => {
                let dark = shell::windows_dark();
                with(|a| {
                    a.windows_dark = dark;
                    a.auto_night();
                    a.dirty = true;
                });
            }
            WM_ENDSESSION | WM_CLOSE => {
                with(|a| {
                    if !a.full {
                        a.store.settings.window = placement(h);
                    }
                    a.settings_changed();
                    a.save_now();
                    a.speech.stop();
                });
                if m == WM_CLOSE {
                    let _ = DestroyWindow(h);
                }
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}

fn placement(h: HWND) -> Option<(i32, i32, i32, i32, bool)> {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(h, &mut p).ok()? };
    let r = p.rcNormalPosition;
    Some((r.left, r.top, r.right - r.left, r.bottom - r.top, p.showCmd == SW_SHOWMAXIMIZED.0 as u32))
}

thread_local!(static BEFORE: Cell<Option<(WINDOW_STYLE, WINDOWPLACEMENT)>> = const { Cell::new(None) });

fn full_screen(h: HWND, on: bool) {
    unsafe {
        if on {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut p);
            let st = WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32);
            BEFORE.set(Some((st, p)));
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
            SetWindowLongPtrW(h, GWL_STYLE, (st & !WS_OVERLAPPEDWINDOW).0 as isize);
            let r = mi.rcMonitor;
            let _ = SetWindowPos(h, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
        } else if let Some((st, p)) = BEFORE.take() {
            SetWindowLongPtrW(h, GWL_STYLE, st.0 as isize);
            let _ = SetWindowPlacement(h, &p);
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
        }
    }
}

fn menu(h: HWND, items: Vec<(u32, String)>) -> u32 {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        for (id, s) in items {
            let _ = if s.is_empty() { AppendMenuW(m, MF_SEPARATOR, 0, None) } else { AppendMenuW(m, MF_STRING, id as usize, &HSTRING::from(s)) };
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, h, None);
        let _ = DestroyMenu(m);
        r.0 as u32
    }
}

/// Requests that block or re-enter the window run here, with the app not borrowed.
fn run_later(h: HWND) {
    while let Some(l) = with(|a| if a.later.is_empty() { None } else { Some(a.later.remove(0)) }).flatten() {
        match l {
            Later::OpenDialog => {
                let f = shell::open_dialog(h);
                if !f.is_empty() {
                    with(|a| a.drop_files(f));
                }
            }
            Later::Url(u) => shell::browse(&u),
            Later::Copy(s) => {
                shell::set_clipboard(h, &s);
            }
            Later::Paste => {
                if let Some(s) = shell::clipboard(h) {
                    with(|a| a.paste(s));
                }
            }
            Later::FullScreen(on) => full_screen(h, on),
            Later::Title(t) => unsafe {
                let _ = SetWindowTextW(h, &HSTRING::from(t));
            },
            Later::Menu(items) => {
                let r = menu(h, items);
                with(|a| a.menu(r));
            }
            Later::Integrate(true) => {
                let r = shell::integrate();
                with(|a| {
                    a.integrated = r.is_ok();
                    match r {
                        Ok(()) => a.toast("Quire is in your Start menu"),
                        Err(e) => a.toast(format!("Could not install: {e}")),
                    }
                });
            }
            Later::Integrate(false) => {
                shell::separate();
                with(|a| a.toast("Removed from Windows"));
            }
            Later::DefaultApps => shell::browse("ms-settings:defaultapps?registeredAppUser=Quire"),
        }
    }
}

/// Moves a COM value to the UI thread. Only used for objects that are created on a helper
/// thread and never touched there again.
struct Moved<T>(T);
unsafe impl<T> Send for Moved<T> {}

/// Milliseconds since the process was created, written to the file named by QUIRE_TRACE.
fn trace(what: &str) {
    let Some(f) = std::env::var_os("QUIRE_TRACE") else { return };
    use std::io::Write;
    use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut t = [FILETIME::default(); 4];
    let now = unsafe {
        let [a, b, c, d] = &mut t;
        let _ = GetProcessTimes(GetCurrentProcess(), a, b, c, d);
        GetSystemTimePreciseAsFileTime()
    };
    let n = |t: &FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
        let _ = writeln!(f, "{:7.1} ms  {what}", (n(&now) - n(&t[0])) as f64 / 1e4);
    }
}

pub fn run(files: Vec<PathBuf>) -> Result<()> {
    trace("main");
    unsafe {
        // The graphics driver takes longer than everything else together, so it starts
        // first and the rest happens meanwhile.
        let dev = std::thread::spawn(|| -> Result<Moved<_>> { Ok(Moved((gfx::device()?, gfx::dwrite()?))) });
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let store = Store::load(Dirs::standard());
        trace("settings loaded");
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(hinst), PCWSTR(1 as _)).unwrap_or_default(),
            lpszClassName: w!("Quire"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let place = store.settings.window.filter(|w| {
            // Ignore a position on a monitor that is no longer there.
            let r = RECT { left: w.0 + 40, top: w.1 + 10, right: w.0 + w.2 - 40, bottom: w.1 + 60 };
            !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid()
        });
        let h = CreateWindowExW(WS_EX_ACCEPTFILES, w!("Quire"), w!("Quire"), WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, 1160, 820, None, None, Some(hinst), None)?;
        let mut max = false;
        match place {
            Some((x, y, w, hh, m)) => {
                let _ = SetWindowPos(h, None, x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
                max = m;
            }
            None => {
                let s = scale_of(h);
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY), &mut mi);
                let a = mi.rcWork;
                let (w, hh) = (((1160.0 * s) as i32).min(a.right - a.left - 40), ((840.0 * s) as i32).min(a.bottom - a.top - 40));
                let _ = SetWindowPos(h, None, (a.left + a.right - w) / 2, (a.top + a.bottom - hh) / 2, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }

        trace("window created");
        let raw = h.0 as isize;
        shell::com();
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = PostMessageW(Some(HWND(raw as _)), WM_WAKE, WPARAM(0), LPARAM(0));
        });
        let early = files.first().filter(|_| files.len() == 1).cloned();
        let covers = store.dirs.cache.join("covers");
        let as_text = early.as_ref().is_some_and(|p| store.books.iter().any(|b| b.as_text && b.path == p.to_string_lossy()));
        let book = early.map(|p| (p.clone(), std::thread::spawn(move || std::panic::catch_unwind(|| load(&p, &covers, as_text)))));
        let (d3d, dw) = dev.join().map_err(|_| Error::from(E_FAIL))??.0;
        trace("driver ready");
        let g = Gfx::with_device(d3d, Some(h), dw, client(h), scale_of(h))?;
        trace("graphics ready");
        let mut app = App::new(g, store, wake)?;
        app.windows_dark = shell::windows_dark();
        app.auto_night();
        trace("app ready");
        if let Some((p, t)) = book {
            match t.join() {
                Ok(Ok(r)) => app.loaded(r),
                _ => app.open(p),
            }
        } else if !files.is_empty() {
            app.drop_files(files);
        }
        APP.set(Some(app));
        trace("book ready");
        run_later(h);
        // Draw before showing so the window never flashes white.
        draw(h, false);
        trace("first frame");
        // Automated tests keep the window behind whatever the user is doing.
        let quiet = std::env::var_os("QUIRE_BACKGROUND").is_some();
        if quiet {
            let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        let _ = ShowWindow(
            h,
            if quiet {
                SW_SHOWNOACTIVATE
            } else if max {
                SW_SHOWMAXIMIZED
            } else {
                SW_SHOW
            },
        );
        let _ = UpdateWindow(h);

        trace("shown");
        let mut msg = MSG::default();
        let mut idle = false;
        'run: loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            run_later(h);
            let (moving, wait, ready) = with(|a| (a.moving(), a.sleep_ms(), a.g.waitable)).unwrap_or((false, 50, HANDLE::default()));
            if moving && !IsIconic(h).as_bool() {
                if idle {
                    // Do not count the time spent asleep as animation time.
                    let now = Instant::now();
                    let slept = CLOCK.replace(Some(now)).map_or(0.0, |t| (now - t).as_secs_f64());
                    with(|a| a.pace.clock += slept);
                    idle = false;
                }
                if !ready.is_invalid() {
                    WaitForSingleObject(ready, 100);
                }
                draw(h, true);
                continue;
            }
            if wait == u32::MAX {
                idle = true;
            }
            MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            if wait != u32::MAX {
                let now = Instant::now();
                let dt = CLOCK.replace(Some(now)).map_or(0.0, |t| (now - t).as_secs_f32());
                with(|a| {
                    a.pace.clock += (dt - 5.0).max(0.0) as f64;
                    a.tick(dt.min(5.0));
                });
            }
        }
        shell::quit()
    }
}
