//! Everything that touches the rest of Windows: dialogs, clipboard, registry, shortcuts.

use crate::formats::EXTENSIONS;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Whether Windows is set to dark mode for apps.
pub fn windows_dark() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n)) };
    r.is_ok() && v == 0
}

/// A time of day the way this PC writes it, such as "9:30 PM" or "21:30".
pub fn clock(h: f32) -> String {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
    let m = (h * 60.0).round() as u16;
    let t = SYSTEMTIME { wYear: 2026, wMonth: 1, wDay: 1, wHour: m / 60 % 24, wMinute: m % 60, ..Default::default() };
    let mut b = [0u16; 32];
    let n = unsafe { GetTimeFormatEx(None, TIME_NOSECONDS, Some(&t), None, Some(&mut b)) };
    if n > 1 { String::from_utf16_lossy(&b[..n as usize - 1]) } else { format!("{:02}:{:02}", m / 60, m % 60) }
}

/// Local time in hours, such as 21.5.
pub fn hour() -> f32 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    t.wHour as f32 + t.wMinute as f32 / 60.0 + t.wSecond as f32 / 3600.0
}

/// Call at the start of every thread that uses Windows PDF, imaging, speech or sound.
///
/// COM stays on for the life of the process. If it were left to each thread, Windows would
/// unload those libraries when the last one ends, while the bindings still hold pointers
/// into them.
pub fn com() {
    static ON: std::sync::Once = std::sync::Once::new();
    ON.call_once(|| {
        let _ = windows::core::init_mta();
    });
}

pub fn font_families() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(dw) = crate::gfx::dwrite() else { return out };
        let mut c: Option<IDWriteFontCollection> = None;
        let _ = dw.cast::<IDWriteFactory>().and_then(|d| d.GetSystemFontCollection(&mut c, false));
        let Some(c) = c else { return out };
        for i in 0..c.GetFontFamilyCount() {
            let Ok(f) = c.GetFontFamily(i) else { continue };
            // Symbol fonts cannot show text.
            if f.GetFont(0).is_ok_and(|f| f.IsSymbolFont().as_bool()) {
                continue;
            }
            let Ok(names) = f.GetFamilyNames() else { continue };
            let (mut k, mut ok) = (0, BOOL(0));
            let _ = names.FindLocaleName(w!("en-us"), &mut k, &mut ok);
            let k = if ok.as_bool() { k } else { 0 };
            let Ok(n) = names.GetStringLength(k) else { continue };
            let mut b = vec![0u16; n as usize + 1];
            if names.GetString(k, &mut b).is_ok() {
                out.push(String::from_utf16_lossy(&b[..n as usize]));
            }
        }
    }
    out.retain(|n| !n.contains("MDL2") && !n.contains("Fluent Icons") && !n.starts_with('@'));
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup();
    out
}

pub fn open_dialog(owner: HWND) -> Vec<PathBuf> {
    let run = || -> Result<Vec<PathBuf>> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let books = HSTRING::from(EXTENSIONS.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";"));
            let types = [COMDLG_FILTERSPEC { pszName: w!("Books and documents"), pszSpec: PCWSTR(books.as_ptr()) }, COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") }];
            d.SetFileTypes(&types)?;
            d.SetOptions(d.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
            d.Show(Some(owner))?;
            let items = d.GetResults()?;
            let mut out = Vec::new();
            for i in 0..items.GetCount()? {
                let p = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                out.push(PathBuf::from(p.to_string().unwrap_or_default()));
                CoTaskMemFree(Some(p.0.cast()));
            }
            Ok(out)
        }
    };
    run().unwrap_or_default()
}

pub fn set_clipboard(owner: HWND, s: &str) {
    let mut w: Vec<u16> = s.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().collect();
    w.push(0);
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(m);
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p.cast(), w.len());
                let _ = GlobalUnlock(m);
                // The clipboard owns the memory from here on.
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(m.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

pub fn clipboard(owner: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let out = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let m = HGLOBAL(h.0);
            let p = GlobalLock(m).cast::<u16>();
            if p.is_null() {
                return None;
            }
            let max = GlobalSize(m) / 2;
            let n = (0..max).position(|i| *p.add(i) == 0).unwrap_or(max);
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(m);
            Some(s)
        });
        let _ = CloseClipboard();
        out
    }
}

pub fn browse(url: &str) {
    if crate::doc::is_external(url) || url.starts_with("ms-settings:") {
        unsafe {
            ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL);
        }
    }
}

// ---- integration ----

const CLASS: &str = r"Software\Classes\Quire.Book";
const CAPS: &str = r"Software\Quire\Capabilities";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Quire";

fn put(key: &str, name: &str, v: &str) {
    unsafe {
        let mut k = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut k, None).is_ok() {
            let w: Vec<u8> = v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let _ = RegSetValueExW(k, &HSTRING::from(name), None, REG_SZ, Some(&w));
            let _ = RegCloseKey(k);
        }
    }
}

fn get(key: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut n)).ok().ok()?;
    }
    Some(String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}

fn drop_key(key: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
    }
}

fn drop_value(key: &str, name: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name));
    }
}

fn install_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Programs\Quire\quire.exe"))
}

fn shortcut_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Start Menu\Programs\Quire.lnk"))
}

pub fn integrated() -> bool {
    get(&format!(r"{CLASS}\shell\open\command"), "").and_then(|c| c.split('"').nth(1).map(|p| Path::new(p).exists())).unwrap_or(false)
}

fn shortcut(exe: &Path, at: &Path) -> Result<()> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(exe))?;
        l.SetIconLocation(&HSTRING::from(exe), 0)?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
    }
}

/// Install for the current user. The program copies itself somewhere permanent first, so
/// deleting the download later does not break anything.
pub fn integrate() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let home = install_path().ok_or(std::io::ErrorKind::NotFound)?;
    if exe != home {
        std::fs::create_dir_all(home.parent().unwrap())?;
        std::fs::copy(&exe, &home)?;
    }
    let quoted = format!("\"{}\"", home.display());
    put(CLASS, "", "Book");
    put(&format!(r"{CLASS}\DefaultIcon"), "", &format!("{quoted},0"));
    put(&format!(r"{CLASS}\shell\open\command"), "", &format!("{quoted} \"%1\""));
    put(CAPS, "ApplicationName", "Quire");
    put(CAPS, "ApplicationDescription", "Reads books, comics and documents");
    for e in EXTENSIONS {
        put(&format!(r"Software\Classes\.{e}\OpenWithProgids"), "Quire.Book", "");
        put(&format!(r"{CAPS}\FileAssociations"), &format!(".{e}"), "Quire.Book");
    }
    put(r"Software\RegisteredApplications", "Quire", CAPS);
    put(UNINSTALL, "DisplayName", "Quire");
    put(UNINSTALL, "DisplayIcon", &quoted);
    put(UNINSTALL, "DisplayVersion", env!("CARGO_PKG_VERSION"));
    put(UNINSTALL, "Publisher", "teddycitrus");
    put(UNINSTALL, "UninstallString", &format!("{quoted} --uninstall"));
    if let Some(l) = shortcut_path() {
        let _ = shortcut(&home, &l);
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

/// Undo `integrate`. Books, positions and settings are left alone.
pub fn separate() {
    drop_key(CLASS);
    drop_key(r"Software\Quire");
    drop_key(UNINSTALL);
    drop_value(r"Software\RegisteredApplications", "Quire");
    for e in EXTENSIONS {
        drop_value(&format!(r"Software\Classes\.{e}\OpenWithProgids"), "Quire.Book");
    }
    if let Some(l) = shortcut_path() {
        let _ = std::fs::remove_file(l);
    }
    if let Some(h) = install_path() {
        // A running program cannot delete itself, but it can be renamed away.
        if std::fs::remove_file(&h).is_err() {
            let old = std::env::temp_dir().join(format!("quire-{}.old", std::process::id()));
            if std::fs::rename(&h, &old).is_ok() {
                unsafe {
                    let _ = MoveFileExDelete(&old);
                }
            }
        }
        let _ = std::fs::remove_dir(h.parent().unwrap());
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

#[allow(non_snake_case)]
unsafe fn MoveFileExDelete(p: &Path) -> Result<()> {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
    unsafe { MoveFileExW(&HSTRING::from(p), None, MOVEFILE_DELAY_UNTIL_REBOOT) }
}

pub fn fatal(s: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(s), w!("Quire"), MB_OK | MB_ICONERROR);
    }
}

/// End the process at once. Everything is saved by the time this is called, and an
/// orderly exit would unload the speech runtime while it may still be computing.
pub fn quit() -> ! {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}
