// Plain settings in %APPDATA%\MicRing\settings.ini (same file and keys as MicRing 1.x).
// The client secret and the tokens live in secrets.dat instead.

use crate::util;

pub const DEFAULT_REDIRECT: &str = "http://localhost";
pub const SIZE_SMALL: i32 = 85;
pub const SIZE_NORMAL: i32 = 100;
pub const SIZE_LARGE: i32 = 120;

#[derive(Clone, Debug)]
pub struct Settings {
    pub client_id: String,
    pub redirect_uri: String,
    pub monitor: String,        // device name, e.g. \\.\DISPLAY2; empty = first monitor that is not the main one
    pub monitor_bounds: String, // x,y,w,h of that monitor when it was picked, to find it again if the name changes
    pub custom_position: bool,  // false = next to the clock
    pub offset_x: i32,          // custom position, from the monitor's top-left corner, in pixels
    pub offset_y: i32,
    pub size_percent: i32,
    pub language: String, // "", "en" or "ro"
    pub last_user_id: String,
    pub last_avatar_hash: String,
    pub last_discriminator: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            client_id: String::new(),
            redirect_uri: DEFAULT_REDIRECT.to_string(),
            monitor: String::new(),
            monitor_bounds: String::new(),
            custom_position: false,
            offset_x: 0,
            offset_y: 0,
            size_percent: SIZE_NORMAL,
            language: String::new(),
            last_user_id: String::new(),
            last_avatar_hash: String::new(),
            last_discriminator: String::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Ok(text) = std::fs::read_to_string(util::folder().join("settings.ini")) else {
            return s;
        };
        let text = text.trim_start_matches('\u{feff}');
        for line in text.lines() {
            let Some(eq) = line.find('=') else { continue };
            if eq == 0 {
                continue;
            }
            let key = line[..eq].trim().to_ascii_lowercase();
            let value = line[eq + 1..].trim().to_string();
            match key.as_str() {
                "clientid" => s.client_id = value,
                "redirecturi" => s.redirect_uri = if value.is_empty() { DEFAULT_REDIRECT.to_string() } else { value },
                "monitor" => s.monitor = value,
                "monitorbounds" => s.monitor_bounds = value,
                "customposition" => s.custom_position = value == "1",
                "offsetx" => s.offset_x = int(&value, 0, -100000, 100000),
                "offsety" => s.offset_y = int(&value, 0, -100000, 100000),
                "size" => s.size_percent = int(&value, SIZE_NORMAL, 50, 200),
                "language" => s.language = value,
                "lastuserid" => s.last_user_id = value,
                "lastavatarhash" => s.last_avatar_hash = value,
                "lastdiscriminator" => s.last_discriminator = value,
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let dir = util::folder();
        let _ = std::fs::create_dir_all(&dir);
        let text = format!(
            "ClientId={}\r\nRedirectUri={}\r\nMonitor={}\r\nMonitorBounds={}\r\nCustomPosition={}\r\nOffsetX={}\r\nOffsetY={}\r\nSize={}\r\nLanguage={}\r\nLastUserId={}\r\nLastAvatarHash={}\r\nLastDiscriminator={}\r\n",
            self.client_id,
            self.redirect_uri,
            self.monitor,
            self.monitor_bounds,
            if self.custom_position { "1" } else { "0" },
            self.offset_x,
            self.offset_y,
            self.size_percent,
            self.language,
            self.last_user_id,
            self.last_avatar_hash,
            self.last_discriminator
        );
        if let Err(e) = std::fs::write(dir.join("settings.ini"), text) {
            util::log(&format!("Could not save settings: {}", e));
        }
    }
}

fn int(text: &str, fallback: i32, min: i32, max: i32) -> i32 {
    text.parse::<i32>().map(|v| v.clamp(min, max)).unwrap_or(fallback)
}
