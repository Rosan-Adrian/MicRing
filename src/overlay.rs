// The small round window on the taskbar. Layered with per-pixel alpha, topmost, never activated,
// no taskbar button. Hides while something runs full screen on its monitor.

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, REG_SZ};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::art::{self, Look};
use crate::avatar;
use crate::gdip::{Bitmap, Canvas};
use crate::session::{Link, Session, Voice};
use crate::settings::{self, Settings};
use crate::secrets::Secrets;
use crate::setup;
use crate::taskbar::{self, Rect, Screen, TrayAnchor};
use crate::util::{self, t, wide};

pub const WM_APP_VOICE: u32 = WM_APP + 1;
pub const WM_APP_AVATAR: u32 = WM_APP + 2;
pub const WM_APP_ANCHOR: u32 = WM_APP + 3;
pub const WM_APP_SETUP: u32 = WM_APP + 4;

const TIMER_ZORDER: usize = 1;
const TIMER_ANCHOR: usize = 2;
const TIMER_RELAYOUT: usize = 3;
pub const TIMER_DEMO_CYCLE: usize = 10;
pub const TIMER_DEMO_WATCH: usize = 11;
pub const TIMER_DEMO_STOP: usize = 12;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "MicRing";

struct AvatarMsg {
    id: String,
    hash: String,
    disc: String,
    path: std::path::PathBuf,
}

struct AnchorMsg {
    taskbar: usize,
    found: Option<TrayAnchor>,
}

/// What the demo (--demo) needs from the window.
pub struct Demo {
    pub states: Vec<&'static str>,
    pub index: usize,
    pub lines: Vec<String>,
    pub last_hidden: bool,
}

pub struct App {
    pub hwnd: HWND,
    pub settings: Settings,
    pub session: Option<Session>,
    voice: Voice,
    pub forced: Option<Look>,
    avatar: Option<Bitmap>,
    avatar_version: u32,
    screen: Option<Screen>,
    taskbar: HWND,
    taskbar_rect: Rect,
    anchor: Option<TrayAnchor>,
    anchor_busy: bool,
    anchor_minute: i32,
    diameter: i32,
    placed: Rect,
    drawn_key: String,
    tip: HWND,
    tip_text: String,
    pub hidden: bool, // nothing is drawn until the first z-order check says the taskbar is visible
    menu_open: bool,
    mouse_down: bool,
    dragging: bool,
    down_cursor: POINT,
    down_pos: (i32, i32),
    reported: bool,
    pub demo: Option<Demo>,
    fg_hook: HWINEVENTHOOK,
}

static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the window's state, unless it is already in use further up the stack.
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut guard) => guard.as_mut().map(f),
        Err(_) => None,
    })
}

pub fn take_app() -> Option<App> {
    APP.with(|a| a.borrow_mut().take())
}

/// Creates the window. `session` is None for --demo.
pub fn create(settings: Settings, session_factory: Option<Box<dyn FnOnce(HWND) -> Session>>) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class = wide("MicRingOverlay");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
        let title = wide("MicRing");
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            -32000,
            -32000,
            1,
            1,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );

        let tip = create_tooltip(hwnd);
        let tb_msg_name = wide("TaskbarCreated");
        TASKBAR_CREATED.store(RegisterWindowMessageW(tb_msg_name.as_ptr()), std::sync::atomic::Ordering::Relaxed);
        let avatar = avatar::load_cached(&settings.last_user_id, &settings.last_avatar_hash, &settings.last_discriminator);
        let session = session_factory.map(|f| f(hwnd));
        let app = App {
            hwnd,
            settings,
            session,
            voice: Voice::default(),
            forced: None,
            avatar,
            avatar_version: 0,
            screen: None,
            taskbar: null_mut(),
            taskbar_rect: Rect::default(),
            anchor: None,
            anchor_busy: false,
            anchor_minute: -1,
            diameter: 0,
            placed: Rect::default(),
            drawn_key: String::new(),
            tip,
            tip_text: String::new(),
            hidden: true,
            menu_open: false,
            mouse_down: false,
            dragging: false,
            down_cursor: POINT { x: 0, y: 0 },
            down_pos: (0, 0),
            reported: false,
            demo: None,
            fg_hook: null_mut(),
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        hwnd
    }
}

/// Lays out, starts the timers, the foreground hook and the Discord session.
pub fn start(hwnd: HWND) {
    with_app(|app| {
        app.layout_ring();
        app.keep_on_top();
        app.refresh_anchor();
        unsafe {
            SetTimer(hwnd, TIMER_ZORDER, 250, None);
            SetTimer(hwnd, TIMER_ANCHOR, 10_000, None);
            app.fg_hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        }
        if let Some(s) = app.session.as_mut() {
            app.voice = s.snapshot();
            s.start();
        }
        app.update_tip();
    });
}

pub fn shutdown() {
    if let Some(mut app) = take_app() {
        unsafe {
            if !app.fg_hook.is_null() {
                UnhookWinEvent(app.fg_hook);
            }
        }
        if let Some(mut s) = app.session.take() {
            s.stop();
        }
    }
}

unsafe extern "system" fn on_foreground(_h: HWINEVENTHOOK, _e: u32, _w: HWND, _o: i32, _c: i32, _t: u32, _time: u32) {
    with_app(|app| app.keep_on_top());
}

fn create_tooltip(owner: HWND) -> HWND {
    unsafe {
        let icc = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_WIN95_CLASSES };
        InitCommonControlsEx(&icc);
        let cls = wide("tooltips_class32");
        let tip = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        let mut text = wide("MicRing");
        let mut ti: TTTOOLINFOW = std::mem::zeroed();
        ti.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
        ti.hwnd = owner;
        ti.uId = owner as usize;
        ti.lpszText = text.as_mut_ptr();
        SendMessageW(tip, TTM_ADDTOOLW, 0, &ti as *const _ as LPARAM);
        SendMessageW(tip, TTM_SETDELAYTIME, TTDT_INITIAL as usize, 300);
        SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, 480);
        tip
    }
}

/// The look for a Discord state.
pub fn look_for(v: &Voice) -> Look {
    Look {
        offline: v.link != Link::Ready,
        warning: matches!(v.link, Link::NeedsSetup | Link::NeedsAuthorize | Link::WaitingForAuthorize | Link::Error),
        in_voice: v.in_voice,
        muted: v.muted(),
        deafened: v.deafened(),
        speaking: v.speaking && !v.muted(),
    }
}

fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 }
}

impl App {
    pub fn set_avatar(&mut self, picture: Option<Bitmap>) {
        self.avatar = picture;
        self.avatar_version += 1;
        self.redraw();
    }

    pub fn set_forced(&mut self, look: Look) {
        self.forced = Some(look);
        self.redraw();
        self.update_tip();
    }

    fn describe_state(&self) -> String {
        if let Some(f) = &self.forced {
            return format!("MicRing (test) — {}", f);
        }
        let v = &self.voice;
        if v.link != Link::Ready {
            let m = if v.message.is_empty() { t("Not connected to Discord", "Neconectat la Discord").to_string() } else { v.message.clone() };
            return format!("MicRing — {}", m);
        }
        let mut text: String;
        if !v.in_voice {
            text = t("not in a voice channel", "nu ești într-un canal de voce").to_string();
            if v.deafened() {
                text += t(" · deafened", " · deafen pornit");
            } else if v.muted() {
                text += t(" · muted", " · pe mute");
            }
        } else if v.deafened() {
            text = t("DEAFENED (you hear nothing, nobody hears you)", "DEAFEN (nu auzi și nu te aude nimeni)").to_string();
        } else if v.muted() {
            text = t("MUTED (nobody hears you)", "PE MUTE (nu te aude nimeni)").to_string();
            if v.server_mute || v.suppress {
                text += t(" — by the server", " — de la server");
            }
        } else if v.speaking {
            text = t("speaking", "vorbești").to_string();
        } else {
            text = t("microphone on", "microfon pornit").to_string();
        }
        format!("Discord: {}", text)
    }

    fn update_tip(&mut self) {
        let text = self.describe_state();
        if text != self.tip_text {
            self.tip_text = text;
            unsafe {
                let mut w = wide(&self.tip_text);
                let mut ti: TTTOOLINFOW = std::mem::zeroed();
                ti.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
                ti.hwnd = self.hwnd;
                ti.uId = self.hwnd as usize;
                ti.lpszText = w.as_mut_ptr();
                SendMessageW(self.tip, TTM_UPDATETIPTEXTW, 0, &ti as *const _ as LPARAM);
            }
        }
    }

    // ---- Position ----

    fn pick_screen(&self) -> Screen {
        let all = taskbar::all_screens();
        if !self.settings.monitor.is_empty() {
            if let Some(s) = all.iter().find(|s| s.device == self.settings.monitor) {
                return s.clone();
            }
            if let Some(saved) = Rect::parse(&self.settings.monitor_bounds) {
                if let Some(s) = all.iter().find(|s| s.bounds == saved) {
                    return s.clone();
                }
            }
        }
        if let Some(s) = all.iter().find(|s| !s.primary) {
            return s.clone();
        }
        all.iter().find(|s| s.primary).cloned().or_else(|| all.first().cloned()).unwrap_or(Screen {
            device: String::new(),
            bounds: Rect { x: 0, y: 0, w: 1920, h: 1080 },
            primary: true,
        })
    }

    pub fn layout_ring(&mut self) {
        let screen = self.pick_screen();
        self.taskbar = taskbar::taskbar_on(&screen.bounds);
        self.taskbar_rect = if self.taskbar.is_null() { Rect::default() } else { taskbar::rect_of(self.taskbar) };
        let tr = self.taskbar_rect;
        let horizontal = tr.w >= tr.h;
        let scale = dpi_scale(self.hwnd);
        let thickness = if tr.is_empty() { (48.0 * scale).round() as i32 } else if horizontal { tr.h } else { tr.w };
        let mut d = ((thickness as f64 * 0.667 * self.settings.size_percent as f64 / 100.0).round() as i32).max(16);
        d = d.min(((thickness as f64 * 0.8) as i32).max(16));
        self.diameter = d;
        let sd = art::side(d);

        let b = screen.bounds;
        let (mut x, mut y);
        if self.settings.custom_position {
            x = b.x + self.settings.offset_x;
            y = b.y + self.settings.offset_y;
        } else if tr.is_empty() {
            x = b.right() - sd - (110.0 * scale).round() as i32;
            y = b.bottom() - sd - (4.0 * scale).round() as i32;
        } else {
            let a = match &self.anchor {
                Some(a) if a.taskbar == self.taskbar as usize => a.clone(),
                _ => taskbar::estimate(self.taskbar, &tr),
            };
            let gap = ((thickness as f64 / 24.0).round() as i32).max(2);
            if horizontal {
                x = a.left - gap - sd;
                y = tr.y + (tr.h - sd) / 2;
            } else {
                x = tr.x + (tr.w - sd) / 2;
                y = tr.bottom() - sd - (110.0 * scale).round() as i32;
            }
        }
        x = x.min(b.right() - sd).max(b.x);
        y = y.min(b.bottom() - sd).max(b.y);
        self.placed = Rect { x, y, w: sd, h: sd };
        self.screen = Some(screen);
        self.drawn_key.clear();
        self.redraw();
    }

    /// Asks UI Automation where the clock is, on a short-lived thread.
    pub fn refresh_anchor(&mut self) {
        if self.anchor_busy || self.taskbar.is_null() {
            return;
        }
        self.anchor_busy = true;
        let now = util::local_now();
        self.anchor_minute = now.wHour as i32 * 60 + now.wMinute as i32;
        let bar = self.taskbar as usize;
        let hwnd = self.hwnd as usize;
        let spawned = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
            let found = taskbar::find(bar);
            let msg = Box::into_raw(Box::new(AnchorMsg { taskbar: bar, found }));
            unsafe {
                if PostMessageW(hwnd as HWND, WM_APP_ANCHOR, 0, msg as LPARAM) == 0 {
                    drop(Box::from_raw(msg));
                }
            }
        });
        if spawned.is_err() {
            self.anchor_busy = false;
        }
    }

    /// The clock's width changes at most when the minute changes (9:59 → 10:00), so look again only then.
    fn anchor_tick(&mut self) {
        let now = util::local_now();
        let minute = now.wHour as i32 * 60 + now.wMinute as i32;
        let lost = !self.taskbar.is_null() && !matches!(&self.anchor, Some(a) if a.taskbar == self.taskbar as usize);
        if minute != self.anchor_minute || lost {
            self.refresh_anchor();
        }
    }

    fn apply_anchor(&mut self, msg: AnchorMsg) {
        self.anchor_busy = false;
        if msg.taskbar != self.taskbar as usize {
            return;
        }
        if msg.found.is_none() && !self.reported {
            util::log("Clock not found through UI Automation; using an estimate");
        }
        let left_of = |a: &Option<TrayAnchor>| match a {
            Some(a) if a.taskbar == msg.taskbar => a.left,
            _ => i32::MIN,
        };
        let old_left = left_of(&self.anchor);
        if msg.found.is_some() {
            self.anchor = msg.found; // if UI Automation fails once, keep the last good answer
        }
        if left_of(&self.anchor) != old_left && !self.settings.custom_position {
            self.layout_ring();
        }
        if !self.reported {
            self.reported = true;
            let text = self.describe();
            util::log(&text);
            if let Some(d) = self.demo.as_mut() {
                d.lines.push(text);
            }
        }
    }

    pub fn describe(&self) -> String {
        let a = match &self.anchor {
            Some(a) if a.taskbar == self.taskbar as usize => Some(a.clone()),
            _ if !self.taskbar.is_null() => Some(taskbar::estimate(self.taskbar, &self.taskbar_rect)),
            _ => None,
        };
        let screen = self.screen.clone().unwrap_or(Screen { device: String::new(), bounds: Rect::default(), primary: false });
        format!(
            "Layout: monitor {} {} primary={}; taskbar {} {}; anchor {} left={} clock={}; ring diameter {}, window {} (actual {}); custom={}; dpi={}",
            screen.device,
            screen.bounds,
            if screen.primary { "True" } else { "False" },
            if self.taskbar.is_null() { "none".to_string() } else { taskbar::class_of(self.taskbar) },
            self.taskbar_rect,
            a.as_ref().map(|a| a.source).unwrap_or("none"),
            a.as_ref().map(|a| a.left).unwrap_or(0),
            a.as_ref().map(|a| a.clock).unwrap_or_default(),
            self.diameter,
            self.placed,
            taskbar::rect_of(self.hwnd),
            if self.settings.custom_position { "True" } else { "False" },
            unsafe { GetDpiForWindow(self.hwnd) }
        )
    }

    // ---- Drawing and z-order ----

    pub fn redraw(&mut self) {
        if self.placed.is_empty() || self.hidden {
            return;
        }
        let look = self.forced.unwrap_or_else(|| look_for(&self.voice));
        let key = format!("{}|{}|{}|{}", look, self.diameter, self.placed, self.avatar_version);
        if key == self.drawn_key {
            return;
        }
        self.drawn_key = key;
        let picture = art::render(look, self.diameter, self.avatar.as_ref());
        push_layered(self.hwnd, &picture, self.placed.x, self.placed.y);
    }

    pub fn keep_on_top(&mut self) {
        if self.dragging || self.menu_open || self.screen.is_none() {
            return;
        }
        if !self.taskbar.is_null() && unsafe { IsWindow(self.taskbar) } == 0 {
            self.layout_ring();
            self.refresh_anchor();
        }
        let (covered, mut raise) = self.scan_z_order();
        if covered {
            if !self.hidden {
                self.hidden = true;
                unsafe {
                    ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            return;
        }
        if self.hidden {
            self.hidden = false;
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.drawn_key.clear();
            self.redraw();
            raise = true;
        }
        if raise {
            unsafe {
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }
    }

    /// Walks the windows from the top. Anything full screen above this monitor's taskbar means the taskbar
    /// is covered (so we hide); the taskbar being above us means it was clicked (so we come back on top).
    fn scan_z_order(&self) -> (bool, bool) {
        let monitor = self.screen.as_ref().map(|s| s.bounds).unwrap_or_default();
        if self.taskbar.is_null() {
            return (covers_monitor(unsafe { GetForegroundWindow() }, &monitor, self.hwnd), true);
        }
        struct Scan {
            me: HWND,
            bar: HWND,
            monitor: Rect,
            seen_me: bool,
            cover: bool,
            bar_above: bool,
        }
        unsafe extern "system" fn each(h: HWND, data: LPARAM) -> windows_sys::core::BOOL {
            let s = unsafe { &mut *(data as *mut Scan) };
            if h == s.me {
                s.seen_me = true;
                return 1;
            }
            if h == s.bar {
                s.bar_above = !s.seen_me;
                return 0;
            }
            if covers_monitor(h, &s.monitor, s.me) {
                s.cover = true;
                return 0;
            }
            1
        }
        let mut scan = Scan { me: self.hwnd, bar: self.taskbar, monitor, seen_me: false, cover: false, bar_above: false };
        unsafe {
            EnumWindows(Some(each), &mut scan as *mut Scan as LPARAM);
        }
        (scan.cover, scan.bar_above)
    }

    // ---- Mouse ----

    fn mouse_left_down(&mut self) {
        self.mouse_down = true;
        self.dragging = false;
        unsafe {
            GetCursorPos(&mut self.down_cursor);
            SetCapture(self.hwnd);
        }
        self.down_pos = (self.placed.x, self.placed.y);
    }

    fn mouse_move(&mut self) {
        if !self.mouse_down {
            return;
        }
        let mut now = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut now);
        }
        let (dx, dy) = (now.x - self.down_cursor.x, now.y - self.down_cursor.y);
        if !self.dragging && dx.abs() + dy.abs() < 4 {
            return;
        }
        self.dragging = true;
        self.placed.x = self.down_pos.0 + dx;
        self.placed.y = self.down_pos.1 + dy;
        unsafe {
            SetWindowPos(self.hwnd, null_mut(), self.placed.x, self.placed.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn mouse_left_up(&mut self) {
        if !self.mouse_down {
            return;
        }
        self.mouse_down = false;
        unsafe {
            ReleaseCapture();
        }
        if self.dragging {
            self.dragging = false;
            self.finish_drag();
        }
    }

    fn finish_drag(&mut self) {
        let (cx, cy) = (self.placed.x + self.placed.w / 2, self.placed.y + self.placed.h / 2);
        if let Some(target) = taskbar::screen_from_point(cx, cy) {
            self.settings.monitor = target.device.clone();
            self.settings.monitor_bounds = target.bounds.text();
            self.settings.custom_position = true;
            self.settings.offset_x = self.placed.x - target.bounds.x;
            self.settings.offset_y = self.placed.y - target.bounds.y;
            self.settings.save();
        }
        self.layout_ring();
        self.refresh_anchor();
    }
}

fn covers_monitor(h: HWND, monitor: &Rect, me: HWND) -> bool {
    unsafe {
        if h.is_null() || h == me || IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
            return false;
        }
        let r = taskbar::rect_of(h);
        if r.x > monitor.x || r.y > monitor.y || r.right() < monitor.right() || r.bottom() < monitor.bottom() {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TRANSPARENT != 0 {
            return false; // click-through overlays (GPU overlays, Game Bar widgets)
        }
        let cls = taskbar::class_of(h);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false;
        }
        let mut cloaked: u32 = 0;
        const DWMWA_CLOAKED: u32 = 14;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED as _, &mut cloaked as *mut u32 as *mut _, 4);
        cloaked == 0
    }
}

/// Puts premultiplied pixels on the layered window at (x, y).
fn push_layered(hwnd: HWND, picture: &Canvas, x: i32, y: i32) {
    unsafe {
        let screen = GetDC(null_mut());
        let mem = CreateCompatibleDC(screen);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = picture.w;
        bi.bmiHeader.biHeight = -picture.h; // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut core::ffi::c_void = null_mut();
        let dib = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !dib.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(picture.px.as_ptr(), bits as *mut u8, picture.px.len());
            let old = SelectObject(mem, dib);
            let dst = POINT { x, y };
            let size = SIZE { cx: picture.w, cy: picture.h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(hwnd, screen, &dst, &size, mem, &src, 0, &blend, ULW_ALPHA);
            SelectObject(mem, old);
            DeleteObject(dib);
        }
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
    }
}

// ---- Autostart (HKCU\...\Run) ----

pub fn exe_path() -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn is_autostart() -> bool {
    let key = wide(RUN_KEY);
    let value = wide(RUN_VALUE);
    let mut size = 0u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), &mut size) == 0 }
}

fn set_autostart(on: bool) -> Result<(), String> {
    let key = wide(RUN_KEY);
    let value = wide(RUN_VALUE);
    let r = unsafe {
        if on {
            let data = wide(&format!("\"{}\"", exe_path()));
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_SZ, data.as_ptr() as *const _, (data.len() * 2) as u32)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr())
        }
    };
    if r == 0 || (!on && r == ERROR_FILE_NOT_FOUND) { Ok(()) } else { Err(format!("Registry error {}", r)) }
}

// ---- Menu ----

const CMD_MONITOR: usize = 100;
const CMD_NEXT_TO_CLOCK: usize = 200;
const CMD_SIZE_SMALL: usize = 301;
const CMD_SIZE_NORMAL: usize = 302;
const CMD_SIZE_LARGE: usize = 303;
const CMD_AUTOSTART: usize = 400;
const CMD_REAUTHORIZE: usize = 500;
const CMD_SETUP: usize = 501;
const CMD_LANGUAGE: usize = 502;
const CMD_EXIT: usize = 900;

fn append(menu: HMENU, flags: u32, id: usize, text: &str) {
    let w = wide(text);
    unsafe {
        AppendMenuW(menu, flags, id, w.as_ptr());
    }
}

fn check(on: bool) -> u32 {
    if on { MF_CHECKED } else { MF_UNCHECKED }
}

/// Builds and shows the right-click menu, then does what was picked.
fn show_menu(hwnd: HWND) {
    let built = with_app(|app| {
        app.menu_open = true;
        let screens = taskbar::all_screens();
        unsafe {
            let menu = CreatePopupMenu();
            append(menu, MF_STRING | MF_GRAYED, 1, &app.describe_state());
            append(menu, MF_SEPARATOR, 0, "");
            let monitors = CreatePopupMenu();
            for (i, s) in screens.iter().enumerate() {
                let label = format!(
                    "{} {}: {}×{}{}",
                    t("Monitor", "Monitorul"),
                    i + 1,
                    s.bounds.w,
                    s.bounds.h,
                    if s.primary { t(" (main)", " (principal)") } else { "" }
                );
                let current = app.screen.as_ref().map(|c| c.device == s.device).unwrap_or(false);
                append(monitors, MF_STRING | check(current), CMD_MONITOR + i, &label);
            }
            append(menu, MF_POPUP, monitors as usize, t("Monitor", "Monitor"));
            append(menu, MF_STRING | check(!app.settings.custom_position), CMD_NEXT_TO_CLOCK, t("Next to the clock", "Lângă ceas"));
            let sizes = CreatePopupMenu();
            append(sizes, MF_STRING | check(app.settings.size_percent == settings::SIZE_SMALL), CMD_SIZE_SMALL, t("Small", "Mică"));
            append(sizes, MF_STRING | check(app.settings.size_percent == settings::SIZE_NORMAL), CMD_SIZE_NORMAL, t("Normal", "Normală"));
            append(sizes, MF_STRING | check(app.settings.size_percent == settings::SIZE_LARGE), CMD_SIZE_LARGE, t("Large", "Mare"));
            append(menu, MF_POPUP, sizes as usize, t("Size", "Mărime"));
            append(menu, MF_STRING | check(is_autostart()), CMD_AUTOSTART, t("Start with Windows", "Pornește cu Windows"));
            append(menu, MF_SEPARATOR, 0, "");
            let has_session = app.session.is_some();
            let enabled = if has_session { MF_ENABLED } else { MF_GRAYED };
            append(menu, MF_STRING | enabled, CMD_REAUTHORIZE, t("Authorize again in Discord", "Reautorizează în Discord"));
            append(menu, MF_STRING | enabled, CMD_SETUP, t("Discord app (Client ID / Secret)…", "Aplicația Discord (Client ID / Secret)…"));
            append(menu, MF_STRING, CMD_LANGUAGE, if util::romanian() { "Language: English" } else { "Limba: română" });
            append(menu, MF_SEPARATOR, 0, "");
            append(menu, MF_STRING, CMD_EXIT, t("Exit", "Ieșire"));
            (menu, screens)
        }
    });
    let Some((menu, screens)) = built else { return };
    let cmd = unsafe {
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, hwnd, null()) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd
    };
    with_app(|app| app.menu_open = false);
    run_command(hwnd, cmd, &screens);
}

fn run_command(hwnd: HWND, cmd: usize, screens: &[Screen]) {
    match cmd {
        0 | 1 => {}
        c if (CMD_MONITOR..CMD_MONITOR + screens.len()).contains(&c) => {
            let s = screens[c - CMD_MONITOR].clone();
            with_app(|app| {
                app.settings.monitor = s.device.clone();
                app.settings.monitor_bounds = s.bounds.text();
                app.settings.custom_position = false;
                app.settings.save();
                app.anchor = None;
                app.layout_ring();
                app.refresh_anchor();
            });
        }
        CMD_NEXT_TO_CLOCK => {
            with_app(|app| {
                app.settings.custom_position = false;
                app.settings.save();
                app.layout_ring();
                app.refresh_anchor();
            });
        }
        CMD_SIZE_SMALL | CMD_SIZE_NORMAL | CMD_SIZE_LARGE => {
            let percent = match cmd {
                CMD_SIZE_SMALL => settings::SIZE_SMALL,
                CMD_SIZE_LARGE => settings::SIZE_LARGE,
                _ => settings::SIZE_NORMAL,
            };
            with_app(|app| {
                app.settings.size_percent = percent;
                app.settings.save();
                app.layout_ring();
            });
        }
        CMD_AUTOSTART => {
            if let Err(e) = set_autostart(!is_autostart()) {
                message_box(hwnd, &e);
            }
        }
        CMD_REAUTHORIZE => {
            with_app(|app| {
                if let Some(s) = &app.session {
                    s.reauthorize();
                }
            });
        }
        CMD_SETUP => open_setup(hwnd),
        CMD_LANGUAGE => {
            with_app(|app| {
                util::set_romanian(!util::romanian());
                app.settings.language = if util::romanian() { "ro".into() } else { "en".into() };
                app.settings.save();
                app.update_tip();
            });
        }
        CMD_EXIT => unsafe {
            DestroyWindow(hwnd);
        },
        _ => {}
    }
}

pub fn message_box(hwnd: HWND, text: &str) {
    let w = wide(text);
    let title = wide("MicRing");
    unsafe {
        MessageBoxW(hwnd, w.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION | MB_TOPMOST);
    }
}

/// The Client ID / Client Secret window; saves what was typed and reconnects.
pub fn open_setup(hwnd: HWND) {
    let Some(client_id) = with_app(|app| app.settings.client_id.clone()) else { return };
    let mut secrets = Secrets::load();
    let Some(answer) = setup::run(hwnd, &client_id, !secrets.client_secret.is_empty()) else { return };
    let changed = answer.client_id != client_id || !answer.secret.is_empty();
    with_app(|app| {
        app.settings.client_id = answer.client_id.clone();
        app.settings.save();
    });
    if !answer.secret.is_empty() {
        secrets.client_secret = answer.secret;
    }
    if changed {
        secrets.forget_tokens();
    }
    if let Err(e) = secrets.save() {
        message_box(hwnd, &e);
        return;
    }
    with_app(|app| {
        if let Some(s) = &app.session {
            if changed { s.reauthorize() } else { s.restart() }
        }
    });
}

// ---- Window procedure ----

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_DPICHANGED => {
            unsafe {
                SetTimer(hwnd, TIMER_RELAYOUT, 1200, None);
            }
            return 0;
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => unsafe {
            SetTimer(hwnd, TIMER_RELAYOUT, 1200, None);
        },
        WM_TIMER => {
            match wp {
                TIMER_ZORDER => {
                    with_app(|app| app.keep_on_top());
                }
                TIMER_ANCHOR => {
                    with_app(|app| app.anchor_tick());
                }
                TIMER_RELAYOUT => {
                    unsafe {
                        KillTimer(hwnd, TIMER_RELAYOUT);
                    }
                    with_app(|app| {
                        app.layout_ring();
                        app.refresh_anchor();
                    });
                }
                TIMER_DEMO_CYCLE | TIMER_DEMO_WATCH | TIMER_DEMO_STOP => crate::tests::demo_timer(hwnd, wp),
                _ => {}
            }
            return 0;
        }
        WM_LBUTTONDOWN => {
            with_app(|app| app.mouse_left_down());
            return 0;
        }
        WM_MOUSEMOVE => {
            with_app(|app| app.mouse_move());
        }
        WM_LBUTTONUP => {
            with_app(|app| app.mouse_left_up());
            return 0;
        }
        WM_RBUTTONUP => {
            show_menu(hwnd);
            return 0;
        }
        WM_APP_VOICE => {
            with_app(|app| {
                if let Some(s) = &app.session {
                    app.voice = s.snapshot();
                }
                app.redraw();
                app.update_tip();
            });
            return 0;
        }
        WM_APP_AVATAR => {
            let done = with_app(|app| {
                let msg = unsafe { Box::from_raw(lp as *mut AvatarMsg) };
                if let Some(picture) = Bitmap::load(&msg.path) {
                    app.settings.last_user_id = msg.id;
                    app.settings.last_avatar_hash = msg.hash;
                    app.settings.last_discriminator = msg.disc;
                    app.settings.save();
                    app.set_avatar(Some(picture));
                }
            });
            if done.is_none() {
                unsafe {
                    PostMessageW(hwnd, msg, wp, lp); // busy: try again in a moment
                }
            }
            return 0;
        }
        WM_APP_ANCHOR => {
            let done = with_app(|app| {
                let msg = unsafe { Box::from_raw(lp as *mut AnchorMsg) };
                app.apply_anchor(*msg);
            });
            if done.is_none() {
                unsafe {
                    PostMessageW(hwnd, msg, wp, lp);
                }
            }
            return 0;
        }
        WM_APP_SETUP => {
            open_setup(hwnd);
            return 0;
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {
            let taskbar_created = TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed);
            if taskbar_created != 0 && msg == taskbar_created {
                unsafe {
                    SetTimer(hwnd, TIMER_RELAYOUT, 1200, None);
                }
            }
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Sends the avatar to the window once it is on disk (called from a worker thread).
pub fn post_avatar(hwnd: usize, id: &str, hash: &str, disc: &str, path: std::path::PathBuf) {
    let msg = Box::into_raw(Box::new(AvatarMsg { id: id.to_string(), hash: hash.to_string(), disc: disc.to_string(), path }));
    unsafe {
        if PostMessageW(hwnd as HWND, WM_APP_AVATAR, 0, msg as LPARAM) == 0 {
            drop(Box::from_raw(msg));
        }
    }
}
