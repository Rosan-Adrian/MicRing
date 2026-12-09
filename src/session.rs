// Talks to the Discord client over local RPC on its own thread: handshake, AUTHORIZE / token / AUTHENTICATE,
// then voice settings, the selected channel and speaking events.

use std::collections::VecDeque;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

use crate::ipc::{self, Frame, Ipc, TakeError};
use crate::json::{self, Json, obj, s};
use crate::oauth;
use crate::secrets::Secrets;
use crate::settings::Settings;
use crate::util::{self, t};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    NeedsSetup,          // no Client ID / Client Secret yet
    Offline,             // Discord closed, or no pipe
    Connecting,
    WaitingForAuthorize, // Discord shows its Authorize window
    NeedsAuthorize,      // refused or failed; the user has to ask again from the menu
    Error,
    Ready,
}

#[derive(Clone, Debug)]
pub struct Voice {
    pub link: Link,
    pub message: String,
    pub user_id: String,
    pub username: String,
    pub avatar_hash: String,
    pub discriminator: String,
    pub in_voice: bool,
    pub self_mute: bool,
    pub self_deaf: bool,
    pub server_mute: bool,
    pub server_deaf: bool,
    pub suppress: bool,
    pub speaking: bool,
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            link: Link::Offline,
            message: String::new(),
            user_id: String::new(),
            username: String::new(),
            avatar_hash: String::new(),
            discriminator: String::new(),
            in_voice: false,
            self_mute: false,
            self_deaf: false,
            server_mute: false,
            server_deaf: false,
            suppress: false,
            speaking: false,
        }
    }
}

impl Voice {
    pub fn deafened(&self) -> bool {
        self.self_deaf || self.server_deaf
    }

    /// Deafened always means muted too, as in Discord.
    pub fn muted(&self) -> bool {
        self.self_mute || self.server_mute || self.suppress || self.deafened()
    }
}

const REQUEST_TIMEOUT: u32 = 10_000;
const AUTHORIZE_TIMEOUT: u32 = 5 * 60 * 1000;
const CLOSE_INVALID_CLIENT_ID: i64 = 4000;
const CLOSE_TOKEN_REVOKED: i64 = 4003;
const CHANNEL_EVENTS: [&str; 4] = ["SPEAKING_START", "SPEAKING_STOP", "VOICE_STATE_CREATE", "VOICE_STATE_UPDATE"];

enum Fail {
    Closed(i64, String), // Discord sent a CLOSE frame
    Lost(String),        // the pipe is gone
    Cancelled,           // reconnect or exit asked for
    Timeout(String),
    Rpc(i64, String),    // Discord answered with an ERROR event
    Other(String),
}

type OnChange = Box<dyn Fn(&Voice) + Send + Sync>;
type OnUser = Box<dyn Fn(&str, &str, &str) + Send + Sync>; // user id, avatar hash, discriminator

/// The handle the UI keeps: snapshot, reconnect, authorize again, stop.
pub struct Session {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct Shared {
    state: Mutex<Voice>,
    wake: usize, // HANDLE of an auto-reset event
    stopping: AtomicBool,
    kicked: AtomicBool,
    authorize_requested: AtomicBool,
    on_change: OnChange,
    on_user: OnUser,
}

impl Shared {
    fn wake(&self) -> HANDLE {
        self.wake as HANDLE
    }
}

impl Session {
    pub fn new(on_change: OnChange, on_user: OnUser) -> Session {
        let wake = unsafe { CreateEventW(null(), 0, 0, null()) } as usize;
        Session {
            shared: Arc::new(Shared {
                state: Mutex::new(Voice::default()),
                wake,
                stopping: AtomicBool::new(false),
                kicked: AtomicBool::new(false),
                authorize_requested: AtomicBool::new(false),
                on_change,
                on_user,
            }),
            thread: None,
        }
    }

    pub fn start(&mut self) {
        let shared = self.shared.clone();
        self.thread = Some(
            std::thread::Builder::new()
                .name("MicRing Discord".into())
                .stack_size(256 * 1024)
                .spawn(move || Worker::new(shared).run())
                .expect("session thread"),
        );
    }

    pub fn snapshot(&self) -> Voice {
        self.shared.state.lock().unwrap().clone()
    }

    /// Asks Discord for a fresh authorization (shows Discord's Authorize window).
    pub fn reauthorize(&self) {
        self.shared.authorize_requested.store(true, Ordering::SeqCst);
        self.kick();
    }

    /// Reconnects, for example after the Client ID or secret changed.
    pub fn restart(&self) {
        self.kick();
    }

    fn kick(&self) {
        self.shared.kicked.store(true, Ordering::SeqCst);
        unsafe {
            SetEvent(self.shared.wake());
        }
    }

    pub fn stop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.kick();
        if let Some(th) = self.thread.take() {
            // Give it a moment; a blocking HTTPS call may hold it up, and the process ends anyway.
            let end = unsafe { GetTickCount64() } + 1500;
            while !th.is_finished() && unsafe { GetTickCount64() } < end {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if th.is_finished() {
                let _ = th.join();
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        unsafe {
            CloseHandle(self.shared.wake());
        }
    }
}

struct Worker {
    shared: Arc<Shared>,
    conn: Option<Ipc>,
    deferred: VecDeque<Frame>,
    secrets: Secrets,
    redirect_uri: String,
    channel_id: Option<String>,
    auto_authorize_used: bool,
}

static NONCE: AtomicU64 = AtomicU64::new(1);

impl Worker {
    fn new(shared: Arc<Shared>) -> Worker {
        Worker {
            shared,
            conn: None,
            deferred: VecDeque::new(),
            secrets: Secrets::default(),
            redirect_uri: String::new(),
            channel_id: None,
            auto_authorize_used: false,
        }
    }

    fn stopping(&self) -> bool {
        self.shared.stopping.load(Ordering::SeqCst)
    }

    fn kicked(&self) -> bool {
        self.shared.kicked.load(Ordering::SeqCst)
    }

    fn run(mut self) {
        while !self.stopping() {
            let wait_ms = match self.run_once() {
                Ok(ms) => ms,
                Err(Fail::Closed(code, message)) => {
                    util::log(&format!("Discord closed the RPC connection ({}: {})", code, message));
                    if code == CLOSE_INVALID_CLIENT_ID {
                        self.reset(Link::Error, t("Discord does not know this Client ID. Right-click → Discord app.",
                            "Discord nu recunoaște Client ID-ul. Clic dreapta → Aplicația Discord."));
                        INFINITE
                    } else {
                        if code == CLOSE_TOKEN_REVOKED {
                            self.secrets.forget_tokens();
                            self.save_secrets();
                        }
                        self.reset(Link::Offline, t("Discord closed the connection", "Discord a închis conexiunea"));
                        3000
                    }
                }
                Err(_) if self.kicked() || self.stopping() => 0,
                Err(Fail::Lost(message)) => {
                    util::log(&format!("Lost Discord: {}", message));
                    self.reset(Link::Offline, t("Discord is not running", "Discord nu rulează"));
                    3000
                }
                Err(Fail::Cancelled) => 0,
                Err(Fail::Timeout(message)) | Err(Fail::Other(message)) => {
                    util::log(&format!("Session error: {}", message));
                    self.reset_text(Link::Error, message);
                    10000
                }
                Err(Fail::Rpc(code, message)) => {
                    util::log(&format!("Session error: {} {}", code, message));
                    self.reset_text(Link::Error, message);
                    10000
                }
            };
            self.conn = None;
            if self.stopping() {
                break;
            }
            unsafe {
                WaitForSingleObject(self.shared.wake(), wait_ms);
            }
        }
    }

    /// One connection from start to end. Returns how long to wait before the next try.
    fn run_once(&mut self) -> Result<u32, Fail> {
        self.shared.kicked.store(false, Ordering::SeqCst);
        self.deferred.clear();
        self.channel_id = None;
        let settings = Settings::load();
        let client_id = settings.client_id.trim().to_string();
        self.redirect_uri = settings.redirect_uri.clone();
        self.secrets = Secrets::load();
        if client_id.is_empty() || self.secrets.client_secret.is_empty() {
            self.reset(Link::NeedsSetup, t("Set up your Discord app: right-click → Discord app",
                "Configurează aplicația Discord: clic dreapta → Aplicația Discord"));
            return Ok(INFINITE);
        }

        let Some(conn) = Ipc::open() else {
            self.reset(Link::Offline, t("Discord is not running", "Discord nu rulează"));
            return Ok(3000);
        };
        let pipe_name = conn.name.clone();
        self.conn = Some(conn);
        if self.kicked() || self.stopping() {
            return Ok(0);
        }
        util::log(&format!("Connected to {}", pipe_name));
        self.publish(|v| {
            v.link = Link::Connecting;
            v.message = t("Connecting to Discord…", "Mă conectez la Discord…").to_string();
        });

        self.send(ipc::OP_HANDSHAKE, &obj(vec![("v", Json::Num(1.0)), ("client_id", s(&client_id))]))?;
        let Some(ready) = self.next(REQUEST_TIMEOUT)? else {
            return Err(Fail::Timeout("Discord did not answer the handshake".into()));
        };
        if ready.data.get("evt").str() != Some("READY") {
            util::log(&format!(
                "Unexpected first frame: {} {}",
                ready.data.get("cmd").str().unwrap_or(""),
                ready.data.get("evt").str().unwrap_or("")
            ));
        }
        self.take_user(ready.data.get("data").get("user"));

        if !self.authenticate(&client_id)? {
            return Ok(INFINITE);
        }

        self.try_command("SUBSCRIBE", "VOICE_SETTINGS_UPDATE", None)?;
        self.try_command("SUBSCRIBE", "VOICE_CHANNEL_SELECT", None)?;
        let settings_reply = self.request("GET_VOICE_SETTINGS", None, None, REQUEST_TIMEOUT)?;
        self.apply_voice_settings(settings_reply.get("data"));
        let channel = self.request("GET_SELECTED_VOICE_CHANNEL", None, None, REQUEST_TIMEOUT)?;
        self.apply_channel(channel.get("data"))?;
        self.publish(|v| {
            v.link = Link::Ready;
            v.message.clear();
        });
        util::log("Ready");

        while !self.stopping() {
            if let Some(f) = self.next(1000)? {
                self.handle(f)?;
            }
        }
        Ok(0)
    }

    fn authenticate(&mut self, client_id: &str) -> Result<bool, Fail> {
        let force = self.shared.authorize_requested.swap(false, Ordering::SeqCst);

        if !force && self.secrets.has_token() {
            if !self.secrets.refresh_token.is_empty() && self.secrets.expires_ticks < util::now_ticks() + 86400 * util::TICKS_PER_SECOND {
                self.try_refresh(client_id);
            }
            if self.secrets.has_token() && self.try_authenticate()? {
                return Ok(true);
            }
            if !self.secrets.refresh_token.is_empty() && self.try_refresh(client_id) && self.try_authenticate()? {
                return Ok(true);
            }
        }

        // Discord's Authorize window pops up by itself only once per run; after that the user asks for it.
        if !force && self.auto_authorize_used {
            self.reset(Link::NeedsAuthorize, t("Not authorized. Right-click → Authorize again",
                "Neautorizat. Clic dreapta → Reautorizează în Discord"));
            return Ok(false);
        }
        self.auto_authorize_used = true;

        self.publish(|v| {
            v.link = Link::WaitingForAuthorize;
            v.message = t("Click Authorize in Discord", "Apasă Authorize în Discord").to_string();
        });
        util::log("Asking Discord for authorization");
        let args = obj(vec![
            ("client_id", s(client_id)),
            ("scopes", Json::Arr(vec![s("rpc"), s("rpc.voice.read")])),
        ]);
        let code = match self.request("AUTHORIZE", Some(args), None, AUTHORIZE_TIMEOUT) {
            Ok(reply) => reply.get("data").get("code").string().unwrap_or_default(),
            Err(Fail::Rpc(_, message)) => {
                util::log(&format!("AUTHORIZE refused: {}", message));
                if message.to_ascii_lowercase().contains("redirect_uri") {
                    // Discord needs a redirect on the application to authorize over RPC.
                    self.reset(Link::NeedsAuthorize, t("Add the redirect http://localhost to your Discord app (OAuth2 → Redirects), then right-click → Authorize again",
                        "Adaugă redirect-ul http://localhost în aplicația ta Discord (OAuth2 → Redirects), apoi clic dreapta → Reautorizează în Discord"));
                } else {
                    self.reset_text(Link::NeedsAuthorize, format!("{}{}", t("Authorization failed: ", "Autorizarea a eșuat: "), message));
                }
                return Ok(false);
            }
            Err(Fail::Timeout(_)) => {
                self.reset(Link::NeedsAuthorize, t("No answer in Discord. Right-click → Authorize again",
                    "Niciun răspuns în Discord. Clic dreapta → Reautorizează în Discord"));
                return Ok(false);
            }
            Err(e) => return Err(e),
        };
        if code.is_empty() {
            return Err(Fail::Other("Discord sent no authorization code".into()));
        }

        if let Err(e) = oauth::exchange_code(&mut self.secrets, client_id, &code, &self.redirect_uri) {
            util::log(&format!("Token exchange failed: {}", e.message));
            if e.error == "invalid_client" {
                self.reset(Link::NeedsAuthorize, t("Discord does not accept the Client Secret. Right-click → Discord app (Client ID / Secret)… and paste it again",
                    "Discord nu acceptă Client Secret-ul. Clic dreapta → Aplicația Discord (Client ID / Secret)… și pune-l din nou"));
            } else {
                self.reset_text(Link::NeedsAuthorize, format!("{}{}",
                    t("Discord refused the token exchange (check the Client Secret and the redirect http://localhost): ",
                        "Discord a refuzat schimbul de token (verifică Client Secret și redirect-ul http://localhost): "),
                    e.message));
            }
            return Ok(false);
        }
        self.save_secrets();
        util::log(&format!("Got a token, valid until {}", util::ticks_utc_text(self.secrets.expires_ticks)));

        if !self.try_authenticate()? {
            self.reset(Link::NeedsAuthorize, t("Discord did not accept the new token", "Discord nu a acceptat token-ul nou"));
            return Ok(false);
        }
        Ok(true)
    }

    fn try_authenticate(&mut self) -> Result<bool, Fail> {
        let args = obj(vec![("access_token", s(&self.secrets.access_token))]);
        match self.request("AUTHENTICATE", Some(args), None, REQUEST_TIMEOUT) {
            Ok(reply) => {
                let user = reply.get("data").get("user").clone();
                self.take_user(&user);
                util::log("Authenticated");
                Ok(true)
            }
            Err(Fail::Rpc(_, message)) => {
                util::log(&format!("AUTHENTICATE refused: {}", message));
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    fn try_refresh(&mut self, client_id: &str) -> bool {
        match oauth::refresh(&mut self.secrets, client_id) {
            Ok(()) => {
                self.save_secrets();
                util::log(&format!("Token refreshed, valid until {}", util::ticks_utc_text(self.secrets.expires_ticks)));
                true
            }
            Err(e) => {
                util::log(&format!("Token refresh failed: {}", e.message));
                if e.error != "network" {
                    self.secrets.forget_tokens();
                    self.save_secrets();
                }
                false
            }
        }
    }

    fn save_secrets(&self) {
        if let Err(e) = self.secrets.save() {
            util::log(&format!("Could not save secrets: {}", e));
        }
    }

    fn handle(&mut self, f: Frame) -> Result<(), Fail> {
        if f.op != ipc::OP_FRAME || f.data.get("cmd").str() != Some("DISPATCH") {
            return Ok(());
        }
        let evt = f.data.get("evt").str().unwrap_or("").to_string();
        let data = f.data.get("data");
        let result = match evt.as_str() {
            "VOICE_SETTINGS_UPDATE" => {
                self.apply_voice_settings(data);
                Ok(())
            }
            "VOICE_CHANNEL_SELECT" => {
                let id = data.get("channel_id").string();
                if id != self.channel_id {
                    let mut channel = Json::Null;
                    if let Some(id) = &id {
                        channel = self.request("GET_SELECTED_VOICE_CHANNEL", None, None, REQUEST_TIMEOUT)?.get("data").clone();
                        if channel.is_null() {
                            let args = obj(vec![("channel_id", s(id))]);
                            channel = self.request("GET_CHANNEL", Some(args), None, REQUEST_TIMEOUT)?.get("data").clone();
                        }
                    }
                    self.apply_channel(&channel)
                } else {
                    Ok(())
                }
            }
            "SPEAKING_START" | "SPEAKING_STOP" => {
                let me = self.shared.state.lock().unwrap().user_id.clone();
                if data.get("user_id").string().as_deref() == Some(me.as_str()) {
                    let on = evt == "SPEAKING_START";
                    self.publish(|v| v.speaking = on && !v.muted());
                }
                Ok(())
            }
            "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE" => {
                self.apply_voice_state(data);
                Ok(())
            }
            _ => Ok(()),
        };
        match result {
            Err(Fail::Rpc(_, message)) => {
                util::log(&format!("While handling {}: {}", evt, message));
                Ok(())
            }
            other => other,
        }
    }

    fn apply_voice_settings(&mut self, data: &Json) {
        if !data.has("mute") {
            return;
        }
        let mute = data.get("mute").bool();
        let deaf = data.get("deaf").bool();
        self.publish(|v| {
            v.self_mute = mute;
            v.self_deaf = deaf;
            if v.muted() {
                v.speaking = false;
            }
        });
    }

    fn apply_channel(&mut self, channel: &Json) -> Result<(), Fail> {
        let id = channel.get("id").string();
        if let Some(old) = self.channel_id.clone() {
            if Some(&old) != id.as_ref() {
                for evt in CHANNEL_EVENTS {
                    self.try_command("UNSUBSCRIBE", evt, Some(&old))?;
                }
            }
        }
        if let Some(new_id) = &id {
            if Some(new_id) != self.channel_id.as_ref() {
                for evt in CHANNEL_EVENTS {
                    self.try_command("SUBSCRIBE", evt, Some(new_id))?;
                }
            }
        }
        self.channel_id = id.clone();

        let me = self.shared.state.lock().unwrap().user_id.clone();
        let (mut server_mute, mut server_deaf, mut suppress) = (false, false, false);
        for entry in channel.get("voice_states").items() {
            if entry.get("user").get("id").string().as_deref() == Some(me.as_str()) {
                let vs = entry.get("voice_state");
                server_mute = vs.get("mute").bool();
                server_deaf = vs.get("deaf").bool();
                suppress = vs.get("suppress").bool();
            }
        }
        let in_voice = id.is_some();
        self.publish(|v| {
            v.in_voice = in_voice;
            v.server_mute = server_mute;
            v.server_deaf = server_deaf;
            v.suppress = suppress;
            v.speaking = false;
        });
        util::log(if in_voice { "In a voice channel" } else { "Not in a voice channel" });
        Ok(())
    }

    fn apply_voice_state(&mut self, data: &Json) {
        let me = self.shared.state.lock().unwrap().user_id.clone();
        if data.get("user").get("id").string().as_deref() != Some(me.as_str()) {
            return;
        }
        let vs = data.get("voice_state");
        if vs.is_null() {
            return;
        }
        let (server_mute, server_deaf, suppress) = (vs.get("mute").bool(), vs.get("deaf").bool(), vs.get("suppress").bool());
        self.publish(|v| {
            v.server_mute = server_mute;
            v.server_deaf = server_deaf;
            v.suppress = suppress;
            if v.muted() {
                v.speaking = false;
            }
        });
    }

    fn try_command(&mut self, cmd: &str, evt: &str, channel: Option<&str>) -> Result<(), Fail> {
        let args = channel.map(|c| obj(vec![("channel_id", s(c))]));
        match self.request(cmd, args, Some(evt), REQUEST_TIMEOUT) {
            Ok(_) => Ok(()),
            Err(Fail::Rpc(_, message)) => {
                util::log(&format!("{} {} failed: {}", cmd, evt, message));
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn take_user(&mut self, user: &Json) {
        let Some(id) = user.get("id").string().filter(|i| !i.is_empty()) else {
            return;
        };
        let hash = user.get("avatar").string().unwrap_or_default();
        let disc = user.get("discriminator").string().unwrap_or_default();
        let name = user.get("global_name").string().or_else(|| user.get("username").string()).unwrap_or_default();
        let mut changed = false;
        self.publish(|v| {
            changed = v.user_id != id || v.avatar_hash != hash;
            v.user_id = id.clone();
            v.avatar_hash = hash.clone();
            v.discriminator = disc.clone();
            v.username = name.clone();
        });
        if changed {
            (self.shared.on_user)(&id, &hash, &disc);
        }
    }

    fn send(&mut self, op: i32, payload: &Json) -> Result<(), Fail> {
        let conn = self.conn.as_mut().ok_or(Fail::Cancelled)?;
        conn.send(op, payload).map_err(Fail::Lost)
    }

    fn request(&mut self, cmd: &str, args: Option<Json>, evt: Option<&str>, timeout_ms: u32) -> Result<Json, Fail> {
        let nonce = format!("{}-{}", std::process::id(), NONCE.fetch_add(1, Ordering::Relaxed));
        let mut payload = vec![
            ("cmd", s(cmd)),
            ("args", args.unwrap_or_else(|| Json::Obj(Vec::new()))),
            ("nonce", s(&nonce)),
        ];
        if let Some(e) = evt {
            payload.push(("evt", s(e)));
        }
        self.send(ipc::OP_FRAME, &json::obj(payload))?;
        let deadline = unsafe { GetTickCount64() } + timeout_ms as u64;
        loop {
            if self.stopping() || self.kicked() {
                return Err(Fail::Cancelled);
            }
            let now = unsafe { GetTickCount64() };
            if now >= deadline {
                return Err(Fail::Timeout(format!("Discord did not answer {}", cmd)));
            }
            let left = ((deadline - now) as u32).min(1000);
            let Some(f) = self.take(left)? else { continue };
            check_closed(&f)?;
            if f.data.get("nonce").str() == Some(nonce.as_str()) {
                if f.data.get("evt").str() == Some("ERROR") {
                    let error = f.data.get("data");
                    let code = error.get("code").int(0);
                    let message = error.get("message").string().unwrap_or_else(|| "error".into());
                    return Err(Fail::Rpc(code, format!("{} {}: {}", cmd, code, message)));
                }
                return Ok(f.data);
            }
            self.deferred.push_back(f);
        }
    }

    /// Next frame: first the ones queued while waiting for an answer, then the pipe.
    fn next(&mut self, timeout_ms: u32) -> Result<Option<Frame>, Fail> {
        if let Some(f) = self.deferred.pop_front() {
            check_closed(&f)?;
            return Ok(Some(f));
        }
        let f = self.take(timeout_ms)?;
        if let Some(f) = &f {
            check_closed(f)?;
        }
        Ok(f)
    }

    fn take(&mut self, timeout_ms: u32) -> Result<Option<Frame>, Fail> {
        let wake = self.shared.wake();
        let conn = self.conn.as_mut().ok_or(Fail::Cancelled)?;
        match conn.take(timeout_ms, wake) {
            Ok(f) => Ok(f),
            Err(TakeError::Closed(why)) => {
                if !self.kicked() && !self.stopping() {
                    util::log(&format!("Discord pipe closed: {}", why));
                }
                Err(Fail::Lost(why))
            }
            Err(TakeError::Woken) => {
                if self.kicked() || self.stopping() {
                    Err(Fail::Cancelled)
                } else {
                    Ok(None)
                }
            }
        }
    }

    fn reset(&mut self, link: Link, message: &str) {
        self.reset_text(link, message.to_string());
    }

    fn reset_text(&mut self, link: Link, message: String) {
        self.channel_id = None;
        self.publish(move |v| {
            v.link = link;
            v.message = message;
            v.in_voice = false;
            v.self_mute = false;
            v.self_deaf = false;
            v.server_mute = false;
            v.server_deaf = false;
            v.suppress = false;
            v.speaking = false;
        });
    }

    fn publish(&self, change: impl FnOnce(&mut Voice)) {
        let copy = {
            let mut state = self.shared.state.lock().unwrap();
            change(&mut state);
            state.clone()
        };
        (self.shared.on_change)(&copy);
    }
}

fn check_closed(f: &Frame) -> Result<(), Fail> {
    if f.op == ipc::OP_CLOSE {
        return Err(Fail::Closed(
            f.data.get("code").int(0),
            f.data.get("message").string().unwrap_or_else(|| "closed".into()),
        ));
    }
    Ok(())
}
