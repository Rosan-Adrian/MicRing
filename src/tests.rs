// Self-checks that run without Discord credentials:
//   --render-test <folder> [--avatar <png>]   every state as PNG, on dark and light taskbars, 100 % and 150 %
//   --demo <state|cycle> [--monitor main|second] [--exit-after <s>] [--report <file>]   the real window with a fixed state
//   --ipc-test <file>   opens Discord's pipe and sends a handshake with an invalid client id (expects close 4000)
//   --session-test <file> --pipe-prefix <p> --token-url <url> --data <folder> [--seconds <s>] [--wrong-secret]
//       the whole Discord session against tools\FakeDiscord, never against Discord itself

use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::{CreateEventW};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::art::{self, Look};
use crate::avatar;
use crate::gdip::{Bitmap, Canvas, rgb};
use crate::ipc::{self, Ipc};
use crate::json::{Json, obj, s};
use crate::oauth;
use crate::overlay::{self, Demo, with_app};
use crate::secrets::Secrets;
use crate::session::{Session, Voice};
use crate::settings::Settings;
use crate::setup;
use crate::taskbar;
use crate::util;

pub const STATES: [&str; 8] = ["offline", "setup", "away", "away-muted", "idle", "speaking", "muted", "deafened"];

pub fn look(name: &str) -> Look {
    let mut l = Look::default();
    match name {
        "offline" => l.offline = true,
        "setup" => {
            l.offline = true;
            l.warning = true;
        }
        "away" => {}
        "away-muted" => l.muted = true,
        "idle" => l.in_voice = true,
        "speaking" => {
            l.in_voice = true;
            l.speaking = true;
        }
        "muted" => {
            l.in_voice = true;
            l.muted = true;
        }
        "deafened" => {
            l.in_voice = true;
            l.muted = true;
            l.deafened = true;
        }
        _ => {}
    }
    l
}

fn caption(name: &str) -> &'static str {
    match name {
        "offline" => "Discord închis",
        "setup" => "de configurat",
        "away" => "nu e în voce",
        "away-muted" => "nu e în voce+mute",
        "idle" => "liniștit",
        "speaking" => "vorbește",
        "muted" => "mute",
        "deafened" => "deafen",
        _ => "?",
    }
}

fn test_avatar(path: Option<&str>) -> Option<Bitmap> {
    if let Some(p) = path {
        return Bitmap::load(Path::new(p));
    }
    // Discord's own default avatar, through the same CDN code the app uses.
    avatar::fetch("0", "", "0").and_then(|p| Bitmap::load(&p))
}

pub fn render_sheet(folder: &Path, avatar_path: Option<&str>) -> i32 {
    let _ = std::fs::create_dir_all(folder);
    let avatar = test_avatar(avatar_path);
    let mut report = format!(
        "avatar: {}\r\n",
        avatar.as_ref().map(|a| format!("{}x{}", a.width(), a.height())).unwrap_or_else(|| "none (placeholder)".into())
    );

    let bars = [48, 72];
    let backgrounds = [(32u8, 32u8, 32u8), (243u8, 243u8, 243u8)];
    let cell = 128;
    let label = 20;
    let height: i32 = bars.iter().map(|b| (b + label) * backgrounds.len() as i32).sum();
    let mut sheet = Canvas::new(cell * STATES.len() as i32, height);
    let mut y = 0;
    for bar in bars {
        let d = (bar as f64 * 0.667).round() as i32;
        for bg in backgrounds {
            let dark = (bg.0 as u32 + bg.1 as u32 + bg.2 as u32) / 3 < 128;
            let ink = if dark { rgb(220, 220, 220) } else { rgb(40, 40, 40) };
            let rings: Vec<Canvas> = STATES.iter().map(|st| art::render(look(st), d, avatar.as_ref())).collect();
            for (i, ring) in rings.iter().enumerate() {
                if dark {
                    ring.save_png(&folder.join(format!("{}_{}.png", STATES[i], bar)));
                }
            }
            let w = sheet.w;
            sheet.draw(|g| {
                g.fill_rect(rgb(bg.0, bg.1, bg.2), 0.0, y as f32, w as f32, (bar + label) as f32);
                for (i, ring) in rings.iter().enumerate() {
                    let x = i as i32 * cell + (cell - ring.w) / 2;
                    g.draw_canvas(ring, x, y + (bar - ring.h) / 2, ring.w, ring.h);
                    g.text(&format!("{} {}%", caption(STATES[i]), bar * 100 / 48), (i as i32 * cell) as f32, (y + bar) as f32, cell as f32, label as f32, 8.5, ink);
                }
            });
            y += bar + label;
        }
    }
    sheet.save_png(&folder.join("states.png"));

    // The 100 % dark row, four times bigger, to look at the pixels.
    let row = bars[0] + label;
    for (half, name) in [(0, "zoom_100_dark_a.png"), (1, "zoom_100_dark_b.png")] {
        let mut part = Canvas::new(sheet.w / 2, row);
        for yy in 0..row as usize {
            let src = yy * sheet.w as usize * 4 + half * (sheet.w as usize / 2) * 4;
            let dst = yy * part.w as usize * 4;
            let n = part.w as usize * 4;
            part.px[dst..dst + n].copy_from_slice(&sheet.px[src..src + n]);
        }
        let mut zoom = Canvas::new(part.w * 4, row * 4);
        let (zw, zh) = (zoom.w, zoom.h);
        zoom.draw(|g| {
            g.nearest();
            g.draw_canvas(&part, 0, 0, zw, zh);
        });
        zoom.save_png(&folder.join(name));
    }

    art::icon(64).save_png(&folder.join("icon_64.png"));

    util::set_romanian(true);
    if !setup::snapshot(&folder.join("setup_form.png")) {
        report.push_str("setup form: could not capture\r\n");
    }
    let _ = std::fs::write(folder.join("render-test.txt"), report);
    0
}

pub fn run_demo(mut settings: Settings, state: &str, monitor: Option<&str>, exit_after: Option<&str>, report: Option<&str>, avatar_path: Option<&str>) -> i32 {
    if let Some(m) = monitor {
        let want_main = m == "main" || m == "primary";
        if let Some(s) = taskbar::all_screens().into_iter().find(|s| s.primary == want_main) {
            settings.monitor = s.device;
            settings.custom_position = false;
        }
    }
    let avatar = test_avatar(avatar_path);
    let hwnd = overlay::create(settings, None);
    with_app(|app| {
        app.demo = Some(Demo { states: STATES.to_vec(), index: 0, lines: Vec::new(), last_hidden: false });
        if avatar.is_some() {
            app.set_avatar(avatar);
        }
        app.forced = Some(look(if state == "cycle" { STATES[0] } else { state }));
    });
    overlay::start(hwnd);
    unsafe {
        if state == "cycle" {
            SetTimer(hwnd, overlay::TIMER_DEMO_CYCLE, 1500, None);
        }
        SetTimer(hwnd, overlay::TIMER_DEMO_WATCH, 1000, None);
        if let Some(sec) = exit_after.and_then(|e| e.parse::<f64>().ok()) {
            SetTimer(hwnd, overlay::TIMER_DEMO_STOP, ((sec * 1000.0) as u32).max(500), None);
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let lines = overlay::take_app().and_then(|a| a.demo).map(|d| d.lines).unwrap_or_default();
    if let Some(r) = report {
        let _ = std::fs::write(r, lines.join("\r\n") + "\r\n");
    }
    0
}

/// Timers of --demo: change state, watch for full screen, stop.
pub fn demo_timer(hwnd: HWND, id: usize) {
    let stop = with_app(|app| {
        let hidden = app.hidden;
        match id {
            overlay::TIMER_DEMO_CYCLE => {
                let next = app.demo.as_mut().map(|d| {
                    d.index = (d.index + 1) % d.states.len();
                    d.lines.push(format!("{} state {}", clock(), d.states[d.index]));
                    d.states[d.index]
                });
                if let Some(st) = next {
                    app.set_forced(look(st));
                }
                false
            }
            overlay::TIMER_DEMO_WATCH => {
                if let Some(d) = app.demo.as_mut() {
                    if d.last_hidden != hidden {
                        d.last_hidden = hidden;
                        d.lines.push(format!("{}{}", clock(), if hidden { " hidden: full screen on this monitor" } else { " shown again" }));
                    }
                }
                false
            }
            _ => {
                let text = format!("final: {} hidden={}", app.describe(), if hidden { "True" } else { "False" });
                if let Some(d) = app.demo.as_mut() {
                    d.lines.push(text);
                }
                true
            }
        }
    })
    .unwrap_or(false);
    if stop {
        unsafe {
            KillTimer(hwnd, overlay::TIMER_DEMO_STOP);
            DestroyWindow(hwnd);
        }
    }
}

fn clock() -> String {
    let t = util::local_now();
    format!("{:02}:{:02}:{:02}.{:03}", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
}

pub fn session_test(report: &str, seconds: Option<&str>, prefix: Option<&str>, token_url: Option<&str>, has_data: bool, wrong_secret: bool) -> i32 {
    let (Some(prefix), Some(token_url)) = (prefix, token_url) else {
        let _ = std::fs::write(report, "--session-test needs --pipe-prefix and --token-url of tools\\FakeDiscord");
        return 2;
    };
    if prefix.to_ascii_lowercase().starts_with("discord") || !has_data {
        let _ = std::fs::write(report, "--session-test never talks to Discord itself, and needs its own --data folder");
        return 2;
    }
    ipc::set_pipe_prefix(prefix);
    oauth::set_token_url(token_url);
    let mut settings = Settings::load();
    util::init_lang(&settings.language);
    settings.client_id = "111111111111111111".into();
    settings.save();
    let mut secrets = Secrets::load();
    if wrong_secret {
        // FakeDiscord answers the token exchange with invalid_client, as Discord does for a wrong secret.
        secrets.client_secret = "X".repeat(32);
        let _ = secrets.save();
    } else if secrets.client_secret.is_empty() {
        secrets.client_secret = "S".repeat(32);
        let _ = secrets.save();
    }

    let lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let start = unsafe { GetTickCount64() };
    let l1 = lines.clone();
    let l2 = lines.clone();
    let b = |v: bool| if v { "1" } else { "0" };
    let mut session = Session::new(
        Box::new(move |v: &Voice| {
            let ms = unsafe { GetTickCount64() } - start;
            let rest = format!(
                "{:<19} voice={} selfMute={} selfDeaf={} srvMute={} speak={}  ring: {}  {}",
                format!("{:?}", v.link),
                b(v.in_voice),
                b(v.self_mute),
                b(v.self_deaf),
                b(v.server_mute),
                b(v.speaking),
                overlay::look_for(v),
                v.message
            );
            let mut list = l1.lock().unwrap();
            if list.last().map(|last: &String| last.get(11..) != Some(rest.as_str())).unwrap_or(true) {
                list.push(format!("{:>6} ms  {}", ms, rest));
            }
        }),
        Box::new(move |id: &str, hash: &str, disc: &str| {
            l2.lock().unwrap().push(format!("user {}, avatar {}", id, avatar::url(id, hash, disc)));
        }),
    );
    session.start();
    let wait = seconds.and_then(|s| s.parse::<f64>().ok()).unwrap_or(20.0);
    std::thread::sleep(std::time::Duration::from_millis((wait * 1000.0) as u64));
    session.stop();
    drop(session);
    let after = Secrets::load();
    let mut list = lines.lock().unwrap();
    list.push(format!(
        "secrets.dat after: access={} refresh={} expires={}",
        after.access_token,
        after.refresh_token,
        util::ticks_utc_text(after.expires_ticks)
    ));
    let _ = std::fs::write(report, list.join("\r\n") + "\r\n");
    0
}

pub fn ipc_probe(out: &str) -> i32 {
    let mut text = String::new();
    match Ipc::open() {
        None => text.push_str("No discord-ipc pipe (Discord closed?)\r\n"),
        Some(mut c) => {
            text.push_str(&format!("Connected to {}\r\n", c.name));
            let wake = unsafe { CreateEventW(null(), 0, 0, null()) };
            let _ = c.send(ipc::OP_HANDSHAKE, &obj(vec![("v", Json::Num(1.0)), ("client_id", s("0"))]));
            match c.take(5000, wake) {
                Ok(Some(f)) => {
                    text.push_str(&format!("op={} data={}\r\n", f.op, f.data.write()));
                    let then = match c.take(2000, wake) {
                        Ok(Some(g)) => format!("op={}", g.op),
                        Ok(None) => "nothing".into(),
                        Err(_) => "pipe closed".into(),
                    };
                    text.push_str(&format!("then: {}\r\n", then));
                }
                Ok(None) => text.push_str("No answer in 5 s\r\n"),
                Err(_) => text.push_str("Pipe closed without an answer\r\n"),
            }
        }
    }
    let _ = std::fs::write(out, text);
    0
}
