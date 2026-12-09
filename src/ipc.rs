// One connection to Discord's local RPC pipe (\\.\pipe\discord-ipc-N).
// Each frame is [opcode i32 LE][length i32 LE][UTF-8 JSON]. Overlapped I/O, so one thread can wait for
// a frame and for a wake-up (reconnect, exit) at the same time. PINGs are answered right here.

use std::collections::VecDeque;
use std::ptr::{null, null_mut};
use std::sync::RwLock;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, ReadFile, WriteFile};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

use crate::json::Json;
use crate::util;

pub const OP_HANDSHAKE: i32 = 0;
pub const OP_FRAME: i32 = 1;
pub const OP_CLOSE: i32 = 2;
pub const OP_PING: i32 = 3;
pub const OP_PONG: i32 = 4;
const MAX_FRAME: usize = 16 * 1024 * 1024;
const READ_CHUNK: usize = 16 * 1024;

static PIPE_PREFIX: RwLock<String> = RwLock::new(String::new());

/// Only for --session-test, to talk to tools\FakeDiscord instead of Discord.
pub fn set_pipe_prefix(prefix: &str) {
    *PIPE_PREFIX.write().unwrap() = prefix.to_string();
}

fn pipe_prefix() -> String {
    let p = PIPE_PREFIX.read().unwrap();
    if p.is_empty() { "discord-ipc-".to_string() } else { p.clone() }
}

pub struct Frame {
    pub op: i32,
    pub data: Json,
}

pub enum TakeError {
    Closed(String), // the pipe is gone
    Woken,          // the wake event fired
}

pub struct Ipc {
    pipe: HANDLE,
    read_event: HANDLE,
    write_event: HANDLE,
    read_ov: Box<OVERLAPPED>,
    read_buf: Box<[u8]>,
    pending: bool,
    inbox: Vec<u8>,
    frames: VecDeque<Frame>,
    closed: Option<String>,
    pub name: String,
}

unsafe impl Send for Ipc {}

impl Ipc {
    /// None when no Discord pipe is there (Discord closed).
    pub fn open() -> Option<Ipc> {
        let prefix = pipe_prefix();
        for i in 0..10 {
            let name = format!("{}{}", prefix, i);
            let full = util::wide(&format!(r"\\.\pipe\{}", name));
            unsafe {
                if WaitNamedPipeW(full.as_ptr(), 1) == 0 && GetLastError() == ERROR_FILE_NOT_FOUND {
                    continue;
                }
                let mut handle = INVALID_HANDLE_VALUE;
                for _attempt in 0..2 {
                    handle = CreateFileW(full.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, null(), OPEN_EXISTING, FILE_FLAG_OVERLAPPED, null_mut());
                    if handle != INVALID_HANDLE_VALUE || GetLastError() != ERROR_PIPE_BUSY {
                        break;
                    }
                    WaitNamedPipeW(full.as_ptr(), 1000);
                }
                if handle == INVALID_HANDLE_VALUE {
                    continue;
                }
                let read_event = CreateEventW(null(), 1, 0, null());
                let write_event = CreateEventW(null(), 1, 0, null());
                let mut read_ov: Box<OVERLAPPED> = Box::new(std::mem::zeroed());
                read_ov.hEvent = read_event;
                return Some(Ipc {
                    pipe: handle,
                    read_event,
                    write_event,
                    read_ov,
                    read_buf: vec![0u8; READ_CHUNK].into_boxed_slice(),
                    pending: false,
                    inbox: Vec::new(),
                    frames: VecDeque::new(),
                    closed: None,
                    name,
                });
            }
        }
        None
    }

    pub fn send(&mut self, op: i32, payload: &Json) -> Result<(), String> {
        self.send_raw(op, payload.write().as_bytes())
    }

    fn send_raw(&mut self, op: i32, body: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(body.len() as i32).to_le_bytes());
        frame.extend_from_slice(body);
        unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.write_event;
            let mut written = 0u32;
            if WriteFile(self.pipe, frame.as_ptr(), frame.len() as u32, null_mut(), &mut ov) == 0 {
                if GetLastError() != ERROR_IO_PENDING {
                    return Err("Discord closed the pipe".to_string());
                }
            }
            if GetOverlappedResult(self.pipe, &ov, &mut written, 1) == 0 || written as usize != frame.len() {
                return Err("Discord closed the pipe".to_string());
            }
        }
        Ok(())
    }

    /// Next frame, Ok(None) after timeout_ms, or an error when the pipe closed or `wake` fired.
    pub fn take(&mut self, timeout_ms: u32, wake: HANDLE) -> Result<Option<Frame>, TakeError> {
        let deadline = unsafe { GetTickCount64() } + timeout_ms as u64;
        loop {
            if let Some(f) = self.frames.pop_front() {
                return Ok(Some(f));
            }
            if let Some(why) = &self.closed {
                return Err(TakeError::Closed(why.clone()));
            }
            if !self.pending {
                self.start_read();
                continue;
            }
            let now = unsafe { GetTickCount64() };
            let left = deadline.saturating_sub(now) as u32;
            let handles = [self.read_event, wake];
            let r = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, left) };
            if r == WAIT_OBJECT_0 {
                self.finish_read();
            } else if r == WAIT_OBJECT_0 + 1 {
                return Err(TakeError::Woken);
            } else if r == WAIT_TIMEOUT {
                return Ok(None);
            } else {
                self.closed = Some("wait failed".to_string());
            }
        }
    }

    fn start_read(&mut self) {
        unsafe {
            *self.read_ov = std::mem::zeroed();
            self.read_ov.hEvent = self.read_event;
            let ok = ReadFile(self.pipe, self.read_buf.as_mut_ptr(), self.read_buf.len() as u32, null_mut(), &mut *self.read_ov);
            if ok == 0 && GetLastError() != ERROR_IO_PENDING && GetLastError() != ERROR_MORE_DATA {
                self.closed = Some("Discord closed the pipe".to_string());
                return;
            }
            // Finished at once or pending: either way the event tells us.
            self.pending = true;
        }
    }

    fn finish_read(&mut self) {
        let mut n = 0u32;
        let ok = unsafe { GetOverlappedResult(self.pipe, &*self.read_ov, &mut n, 0) };
        self.pending = false;
        if ok == 0 && unsafe { GetLastError() } != ERROR_MORE_DATA {
            self.closed = Some("Discord closed the pipe".to_string());
            return;
        }
        if n == 0 {
            return;
        }
        self.inbox.extend_from_slice(&self.read_buf[..n as usize]);
        self.parse();
    }

    fn parse(&mut self) {
        while self.inbox.len() >= 8 {
            let op = i32::from_le_bytes(self.inbox[0..4].try_into().unwrap());
            let len = i32::from_le_bytes(self.inbox[4..8].try_into().unwrap());
            if len < 0 || len as usize > MAX_FRAME {
                self.closed = Some(format!("bad frame length {}", len));
                return;
            }
            let len = len as usize;
            if self.inbox.len() < 8 + len {
                return;
            }
            let body: Vec<u8> = self.inbox[8..8 + len].to_vec();
            self.inbox.drain(..8 + len);
            if op == OP_PING {
                if self.send_raw(OP_PONG, &body).is_err() {
                    self.closed = Some("Discord closed the pipe".to_string());
                    return;
                }
                continue;
            }
            let text = String::from_utf8_lossy(&body);
            let data = match Json::parse(&text) {
                Some(d) => d,
                None => {
                    util::log("Unreadable frame from Discord");
                    Json::Null
                }
            };
            self.frames.push_back(Frame { op, data });
        }
    }
}

impl Drop for Ipc {
    fn drop(&mut self) {
        unsafe {
            if self.pending {
                CancelIoEx(self.pipe, &*self.read_ov);
                let mut n = 0u32;
                GetOverlappedResult(self.pipe, &*self.read_ov, &mut n, 1);
            }
            CloseHandle(self.pipe);
            CloseHandle(self.read_event);
            CloseHandle(self.write_event);
        }
    }
}
