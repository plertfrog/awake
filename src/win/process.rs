//! Finding and asking Claude Code, and noticing when its processes end.

use super::{Handle, from_wide, last_error};
use crate::agents::{self, AgentInfo, is_cli_path};
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

const QUERY_TIMEOUT_MS: u32 = 10_000;
const MAX_OUTPUT: u64 = 1024 * 1024;

pub fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let h = Handle(h);
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        (QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut n) != 0)
            .then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// The program file of a running Claude Code process. One snapshot, no polling.
pub fn find_running_cli() -> Option<String> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let snap = Handle(snap);
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap.0, &mut e);
        while more != 0 {
            if from_wide(&e.szExeFile).eq_ignore_ascii_case("claude.exe")
                && let Some(p) = image_path(e.th32ProcessID).filter(|p| is_cli_path(p))
            {
                return Some(p);
            }
            more = Process32NextW(snap.0, &mut e);
        }
        None
    }
}

/// Runs the Claude Code binary hidden, with a time and output limit.
pub fn run_cli(exe: &str, args: &[&str], config_dir: Option<&str>) -> Result<Vec<u8>, String> {
    if !is_cli_path(exe) {
        return Err("not a known Claude Code location".into());
    }
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir(std::env::var_os("SystemRoot").unwrap_or("C:\\".into()))
        .creation_flags(CREATE_NO_WINDOW);
    // Do not let it think it belongs to a session we were started from.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("CLAUDE") {
            cmd.env_remove(k);
        }
    }
    if let Some(d) = config_dir {
        cmd.env("CLAUDE_CONFIG_DIR", d);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not start: {e}"))?;
    let out = child.stdout.take().ok_or("no output pipe")?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.take(MAX_OUTPUT).read_to_end(&mut buf);
        buf
    });
    let done = unsafe { WaitForSingleObject(child.as_raw_handle(), QUERY_TIMEOUT_MS) };
    if done != WAIT_OBJECT_0 {
        // Our own short-lived helper, never a session.
        let _ = child.kill();
        let _ = child.wait();
        return Err("no answer within 10 seconds".into());
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let buf = reader.join().map_err(|_| "reader failed")?;
    if status.success() { Ok(buf) } else { Err(format!("ended with {status}")) }
}

pub fn query(exe: &str, config_dir: Option<&str>) -> Result<Vec<AgentInfo>, String> {
    agents::parse(&run_cli(exe, &["agents", "--json"], config_dir)?)
}

/// Waits on Claude processes without polling. Each exit posts one message.
#[derive(Default)]
pub struct Watcher {
    waits: HashMap<u32, (Handle, HANDLE)>,
}

struct Target {
    hwnd: isize,
    msg: u32,
    pid: u32,
}

unsafe extern "system" fn exited(ctx: *mut c_void, _timed_out: u8) {
    // Runs once per registration, so it can take ownership back.
    let t = unsafe { Box::from_raw(ctx.cast::<Target>()) };
    unsafe { PostMessageW(t.hwnd as HWND, t.msg, t.pid as usize, 0) };
}

impl Watcher {
    /// Returns false when the process is already gone.
    pub fn watch(&mut self, pid: u32, hwnd: HWND, msg: u32) -> bool {
        if self.waits.contains_key(&pid) {
            return true;
        }
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if h.is_null() {
                // Access denied means it exists; the failsafe covers it.
                return last_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32);
            }
            let h = Handle(h);
            let ctx = Box::into_raw(Box::new(Target { hwnd: hwnd as isize, msg, pid }));
            let mut wait = std::ptr::null_mut();
            let flags = WT_EXECUTEONLYONCE | WT_EXECUTEINWAITTHREAD;
            if RegisterWaitForSingleObject(&mut wait, h.0, Some(exited), ctx.cast(), INFINITE, flags) == 0 {
                drop(Box::from_raw(ctx));
                return true;
            }
            self.waits.insert(pid, (h, wait));
        }
        true
    }

    /// Call when the exit message arrived.
    pub fn finished(&mut self, pid: u32) {
        if let Some((_h, wait)) = self.waits.remove(&pid) {
            unsafe { UnregisterWait(wait) };
        }
    }
}
