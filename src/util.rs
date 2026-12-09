// Small helpers used everywhere: UTF-16 strings, the data folder, the log, time and the two languages.

use std::ffi::OsString;
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::Globalization::{GetUserDefaultLocaleName, GetUserDefaultUILanguage, GetUserGeoID};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Time::FileTimeToSystemTime;
use windows_sys::Win32::UI::Shell::{FOLDERID_RoamingAppData, SHGetKnownFolderPath};
use windows_sys::Win32::System::Com::CoTaskMemFree;

/// NUL-terminated UTF-16 for Win32 calls.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

/// Text from a UTF-16 buffer, up to the first NUL.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

// ---- Data folder: %APPDATA%\MicRing, or the --data folder ----

static FOLDER: OnceLock<PathBuf> = OnceLock::new();

pub fn use_folder(folder: &Path) {
    let full = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let _ = FOLDER.set(full);
}

pub fn roaming_appdata() -> PathBuf {
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_RoamingAppData, 0, std::ptr::null_mut(), &mut p);
        let path = if hr >= 0 && !p.is_null() {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, n)))
        } else {
            PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        };
        if !p.is_null() {
            CoTaskMemFree(p as _);
        }
        path
    }
}

pub fn folder() -> PathBuf {
    FOLDER.get_or_init(|| roaming_appdata().join("MicRing")).clone()
}

// ---- Log: a small text file in the data folder. Secrets, tokens and codes never go in here. ----

static LOG_GATE: Mutex<()> = Mutex::new(());
const LOG_MAX: u64 = 256 * 1024;

pub fn log(message: &str) {
    let _guard = LOG_GATE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = folder();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("micring.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > LOG_MAX {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let mut cut = text.len() / 2;
                while !text.is_char_boundary(cut) {
                    cut += 1;
                }
                let _ = std::fs::write(&path, &text[cut..]);
            }
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = write!(f, "{}  {}\r\n", local_stamp(), message);
    }
}

pub fn local_now() -> SYSTEMTIME {
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        st
    }
}

/// "2026-12-09 11:22:30.201", local time, like the C# version's log.
pub fn local_stamp() -> String {
    let t = local_now();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

// ---- Time as .NET ticks (100 ns since 0001-01-01 UTC), the format secrets.dat has always used ----

const TICKS_AT_UNIX_EPOCH: i64 = 621_355_968_000_000_000;
const TICKS_AT_FILETIME_EPOCH: i64 = 504_911_232_000_000_000; // 1601-01-01

pub fn now_ticks() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    TICKS_AT_UNIX_EPOCH + (since.as_nanos() / 100) as i64
}

pub const TICKS_PER_SECOND: i64 = 10_000_000;

/// "2026-12-16 09:31:09Z" for the log.
pub fn ticks_utc_text(ticks: i64) -> String {
    if ticks <= TICKS_AT_FILETIME_EPOCH {
        return "0001-01-01 00:00:00Z".to_string();
    }
    let ft = (ticks - TICKS_AT_FILETIME_EPOCH) as u64;
    unsafe {
        let file = windows_sys::Win32::Foundation::FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let mut st: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&file, &mut st) == 0 {
            return "?".to_string();
        }
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}Z", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond)
    }
}

// ---- Language: Romanian when Windows is Romanian or home is Romania, else English ----

static ROMANIAN: AtomicBool = AtomicBool::new(false);

pub fn init_lang(setting: &str) {
    let ro = match setting {
        "ro" => true,
        "en" => false,
        _ => windows_is_romanian(),
    };
    ROMANIAN.store(ro, Ordering::Relaxed);
}

pub fn romanian() -> bool {
    ROMANIAN.load(Ordering::Relaxed)
}

pub fn set_romanian(on: bool) {
    ROMANIAN.store(on, Ordering::Relaxed);
}

/// English or Romanian text, by the current language.
pub fn t(english: &'static str, romanian_text: &'static str) -> &'static str {
    if romanian() { romanian_text } else { english }
}

fn windows_is_romanian() -> bool {
    const LANG_ROMANIAN: u16 = 0x18;
    const GEO_ROMANIA: i32 = 200;
    const GEOCLASS_NATION: u32 = 16;
    unsafe {
        if GetUserDefaultUILanguage() & 0x3ff == LANG_ROMANIAN {
            return true;
        }
        let mut buf = [0u16; 85];
        if GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) > 0 && from_wide(&buf).to_ascii_lowercase().starts_with("ro") {
            return true;
        }
        GetUserGeoID(GEOCLASS_NATION as _) == GEO_ROMANIA
    }
}
