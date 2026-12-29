//! Windows integration. All `unsafe` code in the project lives below here.

pub mod app;
pub mod claude;
pub mod diag;
pub mod hook;
pub mod http;
pub mod pipe;
pub mod power;
pub mod process;
pub mod review;
pub mod settings;
pub mod startup;
mod theme;
mod tray;

use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetTickCount64};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|c| *c != 0).chain([0]).collect()
}

/// Copies into a fixed, zero-terminated UTF-16 field.
pub fn copy_wide(dst: &mut [u16], s: &str) {
    dst.fill(0);
    let n = dst.len() - 1;
    for (d, c) in dst[..n].iter_mut().zip(s.encode_utf16()) {
        *d = c;
    }
}

pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Milliseconds since boot. Keeps counting while the PC sleeps.
pub fn now() -> u64 {
    unsafe { GetTickCount64() }
}

pub fn last_error() -> std::io::Error {
    std::io::Error::last_os_error()
}

pub fn timestamp() -> String {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Hands values to the window thread. The message is only a nudge and carries
/// no pointer, so a stray or forged message can do no harm.
pub struct Mailbox<T>(std::sync::Mutex<Vec<T>>);

impl<T> Mailbox<T> {
    pub const fn new() -> Self {
        Mailbox(std::sync::Mutex::new(Vec::new()))
    }
    /// `hwnd` is an address, because raw handles cannot cross threads.
    pub fn send(&self, hwnd: isize, msg: u32, value: T) {
        self.0.lock().unwrap().push(value);
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(hwnd as HWND, msg, 0, 0) };
    }
    /// Everything that arrived, oldest first.
    pub fn take(&self) -> Vec<T> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// The current user's security identifier in text form.
pub fn user_sid() -> std::io::Result<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last_error());
        }
        let token = Handle(token);
        let mut buf = [0u64; 32]; // aligned for TOKEN_USER
        let mut len = 0;
        let size = size_of_val(&buf) as u32;
        if GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), size, &mut len) == 0 {
            return Err(last_error());
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut text = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(last_error());
        }
        let len = (0..).take_while(|i| *text.add(*i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(out)
    }
}

/// Suffix that lets automated tests run beside a real Awake.
pub fn instance() -> String {
    std::env::var("AWAKE_INSTANCE").ok().filter(|s| !s.is_empty()).map_or(String::new(), |s| {
        let clean: String = s.chars().filter(char::is_ascii_alphanumeric).take(24).collect();
        format!("-{clean}")
    })
}

pub fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("awake.exe"))
}

/// The setup program puts this file next to the executable.
pub fn is_installed() -> bool {
    exe_path().with_file_name("installed.txt").exists()
}

/// Installed: `%LOCALAPPDATA%\Awake`. Portable: `awake-data` beside the
/// program, or the AppData folder when that place is not writable.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("AWAKE_DATA_DIR") {
        return d.into();
    }
    let appdata =
        std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("Awake");
    if is_installed() {
        return appdata;
    }
    let portable = exe_path().with_file_name("awake-data");
    if writable(&portable) { portable } else { appdata }
}

pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!("probe{}.tmp", std::process::id()));
    let ok = std::fs::create_dir_all(dir).is_ok() && std::fs::write(&probe, "x").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

pub fn open_url(url: &str) {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let (verb, url) = (wide("open"), wide(url));
    unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), url.as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

/// Extra Claude folders from the saved settings, for use without the app.
pub fn config_dirs_from_disk() -> Vec<String> {
    match crate::config::load(&data_dir().join("config.json")) {
        crate::config::Loaded::Ok(c) => c.claude.config_dirs,
        _ => vec![],
    }
}
