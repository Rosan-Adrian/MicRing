// The client secret and the Discord tokens, encrypted with DPAPI for the current Windows user in
// %APPDATA%\MicRing\secrets.dat. Same format as MicRing 1.x, so an upgrade keeps the saved secret.

use std::sync::Mutex;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

use crate::util;

const ENTROPY: &[u8] = b"MicRing.secrets.v1";
static GATE: Mutex<()> = Mutex::new(());

#[derive(Clone, Default)]
pub struct Secrets {
    pub client_secret: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_ticks: i64, // .NET ticks, UTC; 0 = unknown
}

impl Secrets {
    pub fn has_token(&self) -> bool {
        !self.access_token.is_empty()
    }

    pub fn forget_tokens(&mut self) {
        self.access_token.clear();
        self.refresh_token.clear();
        self.expires_ticks = 0;
    }

    pub fn load() -> Secrets {
        let _guard = GATE.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = Secrets::default();
        let path = util::folder().join("secrets.dat");
        let Ok(sealed) = std::fs::read(&path) else {
            return s;
        };
        let Some(plain) = unprotect(&sealed) else {
            util::log("Could not read secrets.dat (DPAPI); starting without saved secrets.");
            return s;
        };
        let text = String::from_utf8_lossy(&plain);
        for line in text.split('\n') {
            let Some(eq) = line.find('=') else { continue };
            if eq == 0 {
                continue;
            }
            let value = line[eq + 1..].trim().to_string();
            match &line[..eq] {
                "ClientSecret" => s.client_secret = value,
                "AccessToken" => s.access_token = value,
                "RefreshToken" => s.refresh_token = value,
                "ExpiresUtc" => s.expires_ticks = value.parse::<i64>().ok().filter(|&t| t > 0).unwrap_or(0),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) -> Result<(), String> {
        let _guard = GATE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = util::folder();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let plain = format!(
            "ClientSecret={}\nAccessToken={}\nRefreshToken={}\nExpiresUtc={}\n",
            self.client_secret, self.access_token, self.refresh_token, self.expires_ticks
        );
        let sealed = protect(plain.as_bytes()).ok_or_else(|| "DPAPI could not encrypt the secrets".to_string())?;
        let path = dir.join("secrets.dat");
        let temp = dir.join("secrets.dat.tmp");
        std::fs::write(&temp, sealed).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, &path).map_err(|e| e.to_string())
    }
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
}

fn protect(data: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = blob(data);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptProtectData(&input, std::ptr::null(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return None;
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(result)
    }
}

fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = blob(data);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptUnprotectData(&input, std::ptr::null_mut(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return None;
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        // Wipe the plain text before giving the memory back.
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        LocalFree(out.pbData as _);
        Some(result)
    }
}
