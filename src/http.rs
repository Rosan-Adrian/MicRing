// HTTP(S) through WinHTTP: Windows' own TLS, nothing extra in the EXE.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::*;

use crate::util::{from_wide, wide};

pub struct Response {
    pub status: u32,
    pub status_text: String,
    pub body: Vec<u8>,
}

struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Sends a request and reads the whole answer. Err = no HTTP answer at all (network, TLS, timeout).
pub fn request(method: &str, url: &str, headers: &str, body: &[u8]) -> Result<Response, String> {
    unsafe {
        let wurl = wide(url);
        let mut host = [0u16; 256];
        let mut path = [0u16; 2048];
        let mut parts: URL_COMPONENTS = std::mem::zeroed();
        parts.dwStructSize = std::mem::size_of::<URL_COMPONENTS>() as u32;
        parts.lpszHostName = host.as_mut_ptr();
        parts.dwHostNameLength = host.len() as u32;
        parts.lpszUrlPath = path.as_mut_ptr();
        parts.dwUrlPathLength = path.len() as u32;
        parts.dwSchemeLength = 1;
        parts.dwExtraInfoLength = 1;
        if WinHttpCrackUrl(wurl.as_ptr(), 0, 0, &mut parts) == 0 {
            return Err(format!("bad URL ({})", last_error()));
        }
        let host_text = from_wide(&host);
        let mut path_text = from_wide(&path);
        if parts.dwExtraInfoLength > 0 && !parts.lpszExtraInfo.is_null() {
            let extra = std::slice::from_raw_parts(parts.lpszExtraInfo, parts.dwExtraInfoLength as usize);
            path_text.push_str(&String::from_utf16_lossy(extra));
        }
        let secure = parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;

        let agent = wide("MicRing/2.0");
        let session = Handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0));
        if session.0.is_null() {
            return Err(format!("WinHttpOpen failed ({})", last_error()));
        }
        WinHttpSetTimeouts(session.0, 20000, 20000, 20000, 20000);
        let whost = wide(&host_text);
        let connection = Handle(WinHttpConnect(session.0, whost.as_ptr(), parts.nPort, 0));
        if connection.0.is_null() {
            return Err(format!("could not connect to {} ({})", host_text, last_error()));
        }
        let wmethod = wide(method);
        let wpath = wide(&path_text);
        let req = Handle(WinHttpOpenRequest(
            connection.0,
            wmethod.as_ptr(),
            wpath.as_ptr(),
            null(),
            null(),
            null(),
            if secure { WINHTTP_FLAG_SECURE } else { 0 },
        ));
        if req.0.is_null() {
            return Err(format!("WinHttpOpenRequest failed ({})", last_error()));
        }
        let wheaders = wide(headers);
        let header_len = if headers.is_empty() { 0 } else { u32::MAX }; // -1 = NUL-terminated
        let ok = WinHttpSendRequest(
            req.0,
            if headers.is_empty() { null() } else { wheaders.as_ptr() },
            header_len,
            if body.is_empty() { null() } else { body.as_ptr() as *const _ },
            body.len() as u32,
            body.len() as u32,
            0,
        );
        if ok == 0 {
            return Err(format!("could not reach {} ({})", host_text, error_text(last_error())));
        }
        if WinHttpReceiveResponse(req.0, null_mut()) == 0 {
            return Err(format!("no answer from {} ({})", host_text, error_text(last_error())));
        }
        let mut status: u32 = 0;
        let mut size = 4u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut u32 as *mut _,
            &mut size,
            null_mut(),
        );
        let mut text = [0u16; 128];
        let mut text_size = (text.len() * 2) as u32;
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_TEXT, null(), text.as_mut_ptr() as *mut _, &mut text_size, null_mut());
        let mut body_out = Vec::new();
        loop {
            let mut available = 0u32;
            if WinHttpQueryDataAvailable(req.0, &mut available) == 0 {
                return Err(format!("the answer broke off ({})", error_text(last_error())));
            }
            if available == 0 {
                break;
            }
            let start = body_out.len();
            body_out.resize(start + available as usize, 0);
            let mut read = 0u32;
            if WinHttpReadData(req.0, body_out[start..].as_mut_ptr() as *mut _, available, &mut read) == 0 {
                return Err(format!("the answer broke off ({})", error_text(last_error())));
            }
            body_out.truncate(start + read as usize);
            if body_out.len() > 8 * 1024 * 1024 {
                return Err("answer too large".to_string());
            }
        }
        Ok(Response { status, status_text: from_wide(&text), body: body_out })
    }
}

fn last_error() -> u32 {
    unsafe { windows_sys::Win32::Foundation::GetLastError() }
}

fn error_text(code: u32) -> String {
    match code {
        12002 => "timeout".to_string(),
        12007 => "name not resolved".to_string(),
        12029 => "cannot connect".to_string(),
        12030 => "connection aborted".to_string(),
        12175 => "TLS error".to_string(),
        _ => format!("WinHTTP error {}", code),
    }
}

/// application/x-www-form-urlencoded value.
pub fn form_escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}
