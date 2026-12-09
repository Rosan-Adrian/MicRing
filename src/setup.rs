// First-run window: the Client ID and Client Secret of the user's own Discord application.

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::settings::DEFAULT_REDIRECT;
use crate::util::{t, wide};

const PORTAL_URL: &str = "https://discord.com/developers/applications";
const ID_CLIENT: usize = 101;
const ID_SECRET: usize = 102;
const ID_NOTE: usize = 103;
const ID_ERROR: usize = 104;
const ID_PORTAL: usize = 105;
const ID_COPY: usize = 106;

pub struct Answer {
    pub client_id: String,
    pub secret: String,
}

struct Dialog {
    hwnd: HWND,
    client_box: HWND,
    secret_box: HWND,
    error: HWND,
    copy: HWND,
    has_secret: bool,
    old_client_id: String,
    fonts: Vec<HFONT>,
    done: bool,
    answer: Option<Answer>,
}

thread_local! {
    static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) };
}

fn with_dialog<R>(f: impl FnOnce(&mut Dialog) -> R) -> Option<R> {
    DIALOG.with(|d| match d.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

/// Shows the window and waits until it is closed. None = cancelled.
pub fn run(_owner: HWND, client_id: &str, has_secret: bool) -> Option<Answer> {
    let hwnd = create(client_id, has_secret, false)?;
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        let focus = with_dialog(|d| if client_id.is_empty() { d.client_box } else { d.secret_box }).unwrap_or(null_mut());
        SetFocus(focus);
        let mut msg: MSG = std::mem::zeroed();
        while !with_dialog(|d| d.done).unwrap_or(true) {
            let r = GetMessageW(&mut msg, null_mut(), 0, 0);
            if r == 0 {
                PostQuitMessage(msg.wParam as i32); // keep the quit for the main loop
                break;
            }
            if r < 0 {
                break;
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    let dialog = DIALOG.with(|d| d.borrow_mut().take())?;
    unsafe {
        if IsWindow(dialog.hwnd) != 0 {
            DestroyWindow(dialog.hwnd);
        }
        for f in &dialog.fonts {
            DeleteObject(*f);
        }
    }
    dialog.answer
}

/// The window as a PNG, for --render-test (shown off screen, never activated).
pub fn snapshot(path: &std::path::Path) -> bool {
    let Some(hwnd) = create("", false, true) else { return false };
    let ok = unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let screen = GetDC(null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        PrintWindow(hwnd, mem, PW_RENDERFULLCONTENT);
        SelectObject(mem, old);
        let mut gp: *mut windows_sys::Win32::Graphics::GdiPlus::GpBitmap = null_mut();
        windows_sys::Win32::Graphics::GdiPlus::GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut gp);
        let saved = crate::gdip::Bitmap(gp).save_png(path);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
        saved
    };
    if let Some(dialog) = DIALOG.with(|d| d.borrow_mut().take()) {
        unsafe {
            DestroyWindow(dialog.hwnd);
            for f in &dialog.fonts {
                DeleteObject(*f);
            }
        }
    }
    ok
}

fn create(client_id: &str, has_secret: bool, offscreen: bool) -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let icc = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_WIN95_CLASSES | ICC_LINK_CLASS };
        InitCommonControlsEx(&icc);
        let class = wide("MicRingSetup");
        let icon = LoadIconW(hinst, 1 as _);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dlgproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as usize as HBRUSH,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: icon,
        };
        RegisterClassExW(&wc);

        // Centre on the monitor under the mouse.
        let mut cursor = POINT { x: 0, y: 0 };
        GetCursorPos(&mut cursor);
        let mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);

        let title = wide(&format!("MicRing — {}", t("Discord app", "Aplicația Discord")));
        let style = WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
        let ex = WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT | if offscreen { WS_EX_TOOLWINDOW } else { WS_EX_APPWINDOW | WS_EX_TOPMOST };
        let hwnd = CreateWindowExW(ex, class.as_ptr(), title.as_ptr(), style, 0, 0, 100, 100, null_mut(), null_mut(), hinst, null());
        if hwnd.is_null() {
            return None;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let k = |v: i32| (v as f32 * dpi as f32 / 96.0).round() as i32;
        let mut r = RECT { left: 0, top: 0, right: k(480), bottom: k(392) };
        AdjustWindowRectExForDpi(&mut r, style, 0, ex, dpi);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let work = mi.rcWork;
        let (x, y) = if offscreen {
            (-32000, -32000)
        } else {
            (work.left + (work.right - work.left - w) / 2, work.top + (work.bottom - work.top - h) / 2)
        };
        SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);

        // Fonts: the system message font (Segoe UI 9 pt) and a bigger semibold one for the title.
        let mut ncm: NONCLIENTMETRICSW = std::mem::zeroed();
        ncm.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
        SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, ncm.cbSize, &mut ncm as *mut _ as *mut _, 0, dpi);
        let font = CreateFontIndirectW(&ncm.lfMessageFont);
        let mut big = ncm.lfMessageFont;
        big.lfHeight = (big.lfHeight as f32 * 1.22).round() as i32;
        big.lfWeight = 600;
        let title_font = CreateFontIndirectW(&big);

        let add = |class: &str, text: &str, style: u32, exs: u32, x: i32, y: i32, w: i32, h: i32, id: usize, f: HFONT| -> HWND {
            let c = wide(class);
            let tx = wide(text);
            let ctl = CreateWindowExW(exs, c.as_ptr(), tx.as_ptr(), WS_CHILD | WS_VISIBLE | style, k(x), k(y), k(w), k(h), hwnd, id as HMENU, hinst, null());
            SendMessageW(ctl, WM_SETFONT, f as WPARAM, 0);
            ctl
        };

        add("STATIC", t("Connect MicRing to Discord", "Leagă MicRing de Discord"), 0, 0, 16, 12, 448, 26, 0, title_font);
        let steps = t(
            "1. Open the Discord Developer Portal (link below) → New Application, any name (e.g. MicRing).\r\n2. OAuth2 → Redirects → Add Redirect: http://localhost → Save Changes.\r\n3. Copy the Client ID and the Client Secret (Reset Secret if it is hidden) into the boxes below.\r\n4. After you save, Discord asks you to authorize MicRing: click Authorize.",
            "1. Deschide Discord Developer Portal (linkul de mai jos) → New Application, orice nume (ex. MicRing).\r\n2. OAuth2 → Redirects → Add Redirect: http://localhost → Save Changes.\r\n3. Copiază Client ID și Client Secret (Reset Secret dacă e ascuns) în căsuțele de mai jos.\r\n4. După ce salvezi, Discord îți cere să autorizezi MicRing: apasă Authorize.",
        );
        add("STATIC", steps, 0, 0, 16, 42, 448, 112, 0, font);
        let link_portal = add("SysLink", "<a>discord.com/developers/applications</a>", WS_TABSTOP, 0, 16, 158, 270, 20, ID_PORTAL, font);
        if link_portal.is_null() {
            add("BUTTON", "discord.com/developers/applications", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, 16, 156, 270, 24, ID_PORTAL, font);
        }
        let copy_text = format!("<a>{}</a>", t("copy http://localhost", "copiază http://localhost"));
        let mut copy = add("SysLink", &copy_text, WS_TABSTOP, 0, 300, 158, 164, 20, ID_COPY, font);
        if copy.is_null() {
            copy = add("BUTTON", t("copy http://localhost", "copiază http://localhost"), WS_TABSTOP | BS_PUSHBUTTON as u32, 0, 300, 156, 164, 24, ID_COPY, font);
        }

        add("STATIC", "Client ID", 0, 0, 16, 192, 448, 18, 0, font);
        let client_box = add("EDIT", client_id, WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, 16, 212, 448, 24, ID_CLIENT, font);
        let secret_label = format!(
            "Client Secret{}",
            if has_secret { t("  (saved; leave empty to keep it)", "  (salvat; lasă gol ca să-l păstrezi)") } else { "" }
        );
        add("STATIC", &secret_label, 0, 0, 16, 246, 448, 18, 0, font);
        let secret_box = add("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32 | ES_PASSWORD as u32, WS_EX_CLIENTEDGE, 16, 266, 448, 24, ID_SECRET, font);
        add(
            "STATIC",
            t("The secret and the tokens are stored encrypted (Windows DPAPI) in %APPDATA%\\MicRing, readable only by your Windows account.",
                "Secretul și token-urile se păstrează criptate (Windows DPAPI) în %APPDATA%\\MicRing, doar pentru contul tău de Windows."),
            0, 0, 16, 298, 448, 34, ID_NOTE, font,
        );
        let error = add("STATIC", "", 0, 0, 16, 334, 260, 44, ID_ERROR, font);
        add("BUTTON", t("Save", "Salvează"), WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 0, 284, 348, 88, 28, IDOK as usize, font);
        add("BUTTON", t("Cancel", "Anulează"), WS_TABSTOP | BS_PUSHBUTTON as u32, 0, 376, 348, 88, 28, IDCANCEL as usize, font);

        DIALOG.with(|d| {
            *d.borrow_mut() = Some(Dialog {
                hwnd,
                client_box,
                secret_box,
                error,
                copy,
                has_secret,
                old_client_id: client_id.to_string(),
                fonts: vec![font, title_font],
                done: false,
                answer: None,
            })
        });
        Some(hwnd)
    }
}

fn text_of(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h);
        let mut buf = vec![0u16; n as usize + 1];
        GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        let text = String::from_utf16_lossy(&buf[..n as usize]).trim().to_string();
        buf.iter_mut().for_each(|c| *c = 0);
        text
    }
}

fn set_text(h: HWND, text: &str) {
    let w = wide(text);
    unsafe {
        SetWindowTextW(h, w.as_ptr());
    }
}

fn on_ok(d: &mut Dialog) {
    let client_id = text_of(d.client_box);
    let digits = client_id.len() >= 15 && client_id.len() <= 22 && client_id.bytes().all(|b| b.is_ascii_digit());
    if !digits {
        set_text(d.error, t("The Client ID is a long number (General Information → Application ID).",
            "Client ID e un număr lung (General Information → Application ID)."));
        unsafe {
            SetFocus(d.client_box);
        }
        return;
    }
    let secret = text_of(d.secret_box);
    let keeps_old = d.has_secret && client_id == d.old_client_id;
    if secret.is_empty() && !keeps_old {
        set_text(d.error, t("Paste the Client Secret (OAuth2 → Client Secret).", "Lipește Client Secret (OAuth2 → Client Secret)."));
        unsafe {
            SetFocus(d.secret_box);
        }
        return;
    }
    if !secret.is_empty() && secret.len() < 16 {
        set_text(d.error, t("That does not look like a Client Secret.", "Nu pare un Client Secret."));
        unsafe {
            SetFocus(d.secret_box);
        }
        return;
    }
    d.answer = Some(Answer { client_id, secret });
    d.done = true;
    unsafe {
        ShowWindow(d.hwnd, SW_HIDE);
    }
}

fn copy_redirect(d: &mut Dialog) {
    unsafe {
        if OpenClipboard(d.hwnd) == 0 {
            return; // clipboard busy; not important
        }
        EmptyClipboard();
        let w = wide(DEFAULT_REDIRECT);
        let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u16;
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            GlobalUnlock(h);
            SetClipboardData(13 /* CF_UNICODETEXT */, h as HANDLE);
        }
        CloseClipboard();
    }
    let done = t("copied", "copiat");
    let text = if taskbar_class_is_link(d.copy) { format!("<a>{}</a>", done) } else { done.to_string() };
    set_text(d.copy, &text);
}

fn taskbar_class_is_link(h: HWND) -> bool {
    crate::taskbar::class_of(h).eq_ignore_ascii_case("SysLink")
}

fn open_portal() {
    let verb = wide("open");
    let url = wide(PORTAL_URL);
    unsafe {
        ShellExecuteW(null_mut(), verb.as_ptr(), url.as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

unsafe extern "system" fn dlgproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wp & 0xffff) as usize;
            match id {
                x if x == IDOK as usize => {
                    with_dialog(on_ok);
                    return 0;
                }
                x if x == IDCANCEL as usize => {
                    with_dialog(|d| {
                        d.done = true;
                        unsafe {
                            ShowWindow(d.hwnd, SW_HIDE);
                        }
                    });
                    return 0;
                }
                ID_PORTAL => {
                    open_portal();
                    return 0;
                }
                ID_COPY => {
                    with_dialog(copy_redirect);
                    return 0;
                }
                _ => {}
            }
        }
        WM_NOTIFY => {
            let hdr = unsafe { &*(lp as *const NMHDR) };
            if hdr.code == NM_CLICK || hdr.code == NM_RETURN {
                match hdr.idFrom {
                    ID_PORTAL => open_portal(),
                    ID_COPY => {
                        with_dialog(copy_redirect);
                    }
                    _ => {}
                }
                return 0;
            }
        }
        WM_CTLCOLORSTATIC => {
            let id = unsafe { GetDlgCtrlID(lp as HWND) } as usize;
            let dc = wp as HDC;
            unsafe {
                SetBkMode(dc, TRANSPARENT as i32);
                match id {
                    ID_NOTE => {
                        SetTextColor(dc, 0x006E6359); // RGB(89, 99, 110)
                    }
                    ID_ERROR => {
                        SetTextColor(dc, 0x002E22CF); // RGB(207, 34, 46)
                    }
                    _ => {
                        SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                    }
                }
                return GetSysColorBrush(COLOR_BTNFACE) as LRESULT;
            }
        }
        WM_CLOSE => {
            with_dialog(|d| {
                d.done = true;
                unsafe {
                    ShowWindow(d.hwnd, SW_HIDE);
                }
            });
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
