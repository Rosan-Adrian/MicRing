// Monitors, each monitor's taskbar and, through UI Automation, where its clock / tray area starts.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromPoint,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetClassNameW, GetWindowRect};

use crate::util::{self, from_wide, wide};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn from_win(r: &RECT) -> Rect {
        Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        o.x < self.right() && self.x < o.right() && o.y < self.bottom() && self.y < o.bottom()
    }
    /// "x,y,w,h", as settings.ini keeps it.
    pub fn text(&self) -> String {
        format!("{},{},{},{}", self.x, self.y, self.w, self.h)
    }
    pub fn parse(text: &str) -> Option<Rect> {
        let p: Vec<i32> = text.split(',').filter_map(|v| v.trim().parse().ok()).collect();
        if p.len() == 4 { Some(Rect { x: p[0], y: p[1], w: p[2], h: p[3] }) } else { None }
    }
}

impl std::fmt::Display for Rect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{{X={},Y={},Width={},Height={}}}", self.x, self.y, self.w, self.h)
    }
}

#[derive(Clone, Debug)]
pub struct Screen {
    pub device: String,
    pub bounds: Rect,
    pub primary: bool,
}

pub fn all_screens() -> Vec<Screen> {
    unsafe extern "system" fn each(monitor: HMONITOR, _dc: HDC, _r: *mut RECT, data: LPARAM) -> i32 {
        let list = unsafe { &mut *(data as *mut Vec<Screen>) };
        if let Some(s) = screen_of(monitor) {
            list.push(s);
        }
        1
    }
    let mut list: Vec<Screen> = Vec::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), std::ptr::null(), Some(each), &mut list as *mut _ as LPARAM);
    }
    list
}

fn screen_of(monitor: HMONITOR) -> Option<Screen> {
    unsafe {
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, &mut info as *mut _ as *mut _) == 0 {
            return None;
        }
        Some(Screen {
            device: from_wide(&info.szDevice),
            bounds: Rect::from_win(&info.monitorInfo.rcMonitor),
            primary: info.monitorInfo.dwFlags & 1 != 0,
        })
    }
}

pub fn screen_from_point(x: i32, y: i32) -> Option<Screen> {
    unsafe { screen_of(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST)) }
}

pub fn rect_of(h: HWND) -> Rect {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(h, &mut r);
        Rect::from_win(&r)
    }
}

pub fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    unsafe {
        GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
    }
    from_wide(&buf)
}

pub fn all_taskbars() -> Vec<HWND> {
    let mut list = Vec::new();
    for cls in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let wcls = wide(cls);
        let mut h: HWND = null_mut();
        loop {
            h = unsafe { FindWindowExW(null_mut(), h, wcls.as_ptr(), std::ptr::null()) };
            if h.is_null() {
                break;
            }
            list.push(h);
        }
    }
    list
}

pub fn taskbar_on(monitor: &Rect) -> HWND {
    for h in all_taskbars() {
        let r = rect_of(h);
        if monitor.contains(r.x + r.w / 2, r.y + r.h / 2) {
            return h;
        }
    }
    null_mut()
}

pub fn is_main_taskbar(taskbar: HWND) -> bool {
    !taskbar.is_null() && class_of(taskbar) == "Shell_TrayWnd"
}

#[derive(Clone, Debug)]
pub struct TrayAnchor {
    pub taskbar: usize,
    pub left: i32,   // left edge of the tray area (on a second monitor that is the clock itself)
    pub clock: Rect, // the clock button, empty when not recognised
    pub source: &'static str,
}

/// When UI Automation finds nothing: Windows 11 puts the clock about 99 px (at 100 %) from the right
/// on a second monitor; on the main one the tray icons come first.
pub fn estimate(taskbar: HWND, bar: &Rect) -> TrayAnchor {
    let scale = bar.h.max(1) as f32 / 48.0;
    let from_right = if is_main_taskbar(taskbar) { 330.0 } else { 99.0 };
    TrayAnchor { taskbar: taskbar as usize, left: bar.right() - (from_right * scale).round() as i32, clock: Rect::default(), source: "estimate" }
}

// ---- UI Automation, through raw COM vtables (positions from UIAutomationClient.h) ----

type Raw = *mut core::ffi::c_void;
const UIA_AUTOMATION_ID: i32 = 30011; // UIA_AutomationIdPropertyId
const TREE_SCOPE_DESCENDANTS: i32 = 4;
const VT_BSTR: u16 = 8;
const CLSID_CUIAUTOMATION: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0xff48dba4_60ef_4201_aa87_54103eef594e);
const IID_IUIAUTOMATION: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x30cbe57d_d9d0_452a_ab13_7ac5ac4825ee);

#[repr(C)]
struct Variant {
    vt: u16,
    reserved: [u16; 3],
    value: *const u16,
    extra: usize,
}

/// Slot `index` of a COM object's vtable, as a function of type F.
unsafe fn slot<F: Copy>(object: Raw, index: usize) -> F {
    unsafe {
        let vtable = *(object as *const *const usize);
        std::mem::transmute_copy(&*vtable.add(index))
    }
}

/// A COM pointer that is released when dropped.
struct Com(Raw);

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release: unsafe extern "system" fn(Raw) -> u32 = slot(self.0, 2);
                release(self.0);
            }
        }
    }
}

fn ok(hr: i32, what: &str) -> Result<(), String> {
    if hr >= 0 { Ok(()) } else { Err(format!("{} failed (0x{:08X})", what, hr as u32)) }
}

unsafe fn bstr_text(object: Raw, index: usize) -> String {
    use windows_sys::Win32::Foundation::{SysFreeString, SysStringLen};
    unsafe {
        let get: unsafe extern "system" fn(Raw, *mut *mut u16) -> i32 = slot(object, index);
        let mut b: *mut u16 = null_mut();
        if get(object, &mut b) < 0 || b.is_null() {
            return String::new();
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(b, SysStringLen(b) as usize));
        SysFreeString(b);
        text
    }
}

/// Asks UI Automation for the tray buttons (AutomationId "SystemTrayIcon") on the right half of the taskbar.
/// Runs on a worker thread of its own (COM, multithreaded apartment).
pub fn find(taskbar: usize) -> Option<TrayAnchor> {
    use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};

    if taskbar == 0 {
        return None;
    }
    let bar = rect_of(taskbar as HWND);
    let middle = bar.x + bar.w / 2;
    unsafe {
        let init = CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32);
        let result = (|| -> Result<Option<TrayAnchor>, String> {
            let mut p: Raw = null_mut();
            ok(CoCreateInstance(&CLSID_CUIAUTOMATION, null_mut(), CLSCTX_INPROC_SERVER, &IID_IUIAUTOMATION, &mut p), "CoCreateInstance(CUIAutomation)")?;
            let uia = Com(p);

            let from_handle: unsafe extern "system" fn(Raw, HWND, *mut Raw) -> i32 = slot(uia.0, 6);
            let mut p: Raw = null_mut();
            ok(from_handle(uia.0, taskbar as HWND, &mut p), "ElementFromHandle")?;
            let root = Com(p);

            let id = wide("SystemTrayIcon");
            let text = windows_sys::Win32::Foundation::SysAllocString(id.as_ptr());
            let value = Variant { vt: VT_BSTR, reserved: [0; 3], value: text, extra: 0 };
            let create_condition: unsafe extern "system" fn(Raw, i32, Variant, *mut Raw) -> i32 = slot(uia.0, 23);
            let mut p: Raw = null_mut();
            let hr = create_condition(uia.0, UIA_AUTOMATION_ID, value, &mut p);
            windows_sys::Win32::Foundation::SysFreeString(text);
            ok(hr, "CreatePropertyCondition")?;
            let condition = Com(p);

            let find_all: unsafe extern "system" fn(Raw, i32, Raw, *mut Raw) -> i32 = slot(root.0, 6);
            let mut p: Raw = null_mut();
            ok(find_all(root.0, TREE_SCOPE_DESCENDANTS, condition.0, &mut p), "FindAll")?;
            let items = Com(p);
            if items.0.is_null() {
                return Ok(None);
            }
            let length: unsafe extern "system" fn(Raw, *mut i32) -> i32 = slot(items.0, 3);
            let get_element: unsafe extern "system" fn(Raw, i32, *mut Raw) -> i32 = slot(items.0, 4);
            let mut count = 0;
            ok(length(items.0, &mut count), "Length")?;

            let mut left = i32::MAX;
            let mut clock = Rect::default();
            let mut best = 0;
            for i in 0..count {
                let mut p: Raw = null_mut();
                if get_element(items.0, i, &mut p) < 0 || p.is_null() {
                    continue;
                }
                let item = Com(p);
                let bounds: unsafe extern "system" fn(Raw, *mut RECT) -> i32 = slot(item.0, 43);
                let mut b: RECT = std::mem::zeroed();
                if bounds(item.0, &mut b) < 0 {
                    continue;
                }
                let r = Rect::from_win(&b);
                if r.w < 1 || r.h < 1 || r.x < middle || !bar.intersects(&r) {
                    continue;
                }
                left = left.min(r.x);
                let name = bstr_text(item.0, 23); // CurrentName
                let class = bstr_text(item.0, 30); // CurrentClassName
                let score = clock_score(&name, &class);
                if score > best {
                    best = score;
                    clock = r;
                }
            }
            Ok(if left == i32::MAX { None } else { Some(TrayAnchor { taskbar, left, clock, source: "uia" }) })
        })();
        if init >= 0 {
            CoUninitialize();
        }
        match result {
            Ok(a) => a,
            Err(e) => {
                util::log(&format!("UI Automation could not read the taskbar: {}", e));
                None
            }
        }
    }
}

fn clock_score(name: &str, class: &str) -> i32 {
    let name: String = name.chars().filter(|&c| c != '\u{200e}' && c != '\u{200f}').collect();
    let now = util::local_now();
    let minutes = now.wHour as i32 * 60 + now.wMinute as i32;
    let mut score = 0;
    for m in [minutes, (minutes + 1439) % 1440] {
        let (h24, mm) = (m / 60, m % 60);
        let h12 = if h24 % 12 == 0 { 12 } else { h24 % 12 };
        if name.contains(&format!("{}:{:02}", h12, mm)) || name.contains(&format!("{}:{:02}", h24, mm)) {
            score = 4;
        }
    }
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("clock") || lower.starts_with("ceas") {
        score += 2;
    }
    if class.ends_with("OmniButtonLeft") {
        score += 1;
    }
    score
}
