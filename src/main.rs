// MicRing: your Discord voice circle next to the taskbar clock.
#![windows_subsystem = "windows"]

mod art;
mod avatar;
mod gdip;
mod http;
mod ipc;
mod json;
mod oauth;
mod overlay;
mod secrets;
mod session;
mod settings;
mod setup;
mod taskbar;
mod tests;
mod util;

use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use secrets::Secrets;
use session::Session;
use settings::Settings;
use util::{t, wide};

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).filter(|v| !v.starts_with("--")).map(|v| v.as_str())
}

fn main() {
    std::panic::set_hook(Box::new(|info| util::log(&format!("Fatal: {}", info))));
    let args: Vec<String> = std::env::args().collect();
    unsafe {
        // The manifest says so too; this covers a build without it.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let data = arg(&args, "--data");
    if let Some(d) = data {
        util::use_folder(&PathBuf::from(d));
    }

    if has(&args, "--render-test") {
        let folder = PathBuf::from(arg(&args, "--render-test").unwrap_or("render-test"));
        if data.is_none() {
            util::use_folder(&folder.join("data"));
        }
        gdip::startup();
        std::process::exit(tests::render_sheet(&folder, arg(&args, "--avatar")));
    }
    if has(&args, "--ipc-test") {
        std::process::exit(tests::ipc_probe(arg(&args, "--ipc-test").unwrap_or("ipc-test.txt")));
    }
    if has(&args, "--session-test") {
        std::process::exit(tests::session_test(
            arg(&args, "--session-test").unwrap_or("session-test.txt"),
            arg(&args, "--seconds"),
            arg(&args, "--pipe-prefix"),
            arg(&args, "--token-url"),
            data.is_some(),
            has(&args, "--wrong-secret"),
        ));
    }

    gdip::startup();
    let settings = Settings::load();
    util::init_lang(&settings.language);

    if let Some(state) = arg(&args, "--demo") {
        std::process::exit(tests::run_demo(
            settings,
            state,
            arg(&args, "--monitor"),
            arg(&args, "--exit-after"),
            arg(&args, "--report"),
            arg(&args, "--avatar"),
        ));
    }

    let mutex_name = wide(r"Local\MicRing.SingleInstance");
    let _mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        overlay::message_box(null_mut(), t("MicRing is already running: look for the circle next to the clock.",
            "MicRing rulează deja: caută cercul de lângă ceas."));
        std::process::exit(1);
    }
    util::log(&format!("MicRing {} started from {}", env!("CARGO_PKG_VERSION"), overlay::exe_path()));
    let needs_setup = settings.client_id.is_empty() || Secrets::load().client_secret.is_empty();

    let hwnd = overlay::create(
        settings,
        Some(Box::new(|hwnd: HWND| {
            let target = hwnd as usize;
            Session::new(
                Box::new(move |_| unsafe {
                    PostMessageW(target as HWND, overlay::WM_APP_VOICE, 0, 0);
                }),
                Box::new(move |id: &str, hash: &str, disc: &str| {
                    let (id, hash, disc) = (id.to_string(), hash.to_string(), disc.to_string());
                    let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
                        if let Some(path) = avatar::fetch(&id, &hash, &disc) {
                            overlay::post_avatar(target, &id, &hash, &disc, path);
                        }
                    });
                }),
            )
        })),
    );
    overlay::start(hwnd);
    if needs_setup {
        unsafe {
            PostMessageW(hwnd, overlay::WM_APP_SETUP, 0, 0);
        }
    }
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    overlay::shutdown();
    util::log("MicRing closed");
}
