//! Start with Windows, through the per-user Run key.

use super::{exe_path, from_wide, instance, wide};
use std::ptr::null_mut;
use windows_sys::Win32::System::Registry::*;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Written by Task Manager when the user turns a startup entry off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

fn value_name() -> String {
    format!("Awake{}", instance())
}

pub fn command() -> String {
    format!("\"{}\" --autostart", exe_path().display())
}

pub fn read() -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut n = size_of_val(&buf) as u32;
    let (key, name) = (wide(RUN), wide(&value_name()));
    let e = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut n,
        )
    };
    (e == 0).then(|| from_wide(&buf))
}

pub fn disabled_in_task_manager() -> bool {
    let mut buf = [0u8; 32];
    let mut n = buf.len() as u32;
    let (key, name) = (wide(APPROVED), wide(&value_name()));
    let e = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_BINARY,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut n,
        )
    };
    e == 0 && n > 0 && buf[0] & 1 == 1
}

pub fn set(on: bool) -> std::io::Result<()> {
    let (key, name) = (wide(RUN), wide(&value_name()));
    let e = unsafe {
        if on {
            let v = wide(&command());
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                v.as_ptr().cast(),
                (v.len() * 2) as u32,
            )
        } else if read().is_none() {
            0
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr())
        }
    };
    if e == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(e as i32)) }
}

pub fn read_dword(path: &str, name: &str) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    let (path, name) = (wide(path), wide(name));
    let e = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut v).cast(),
            &mut n,
        )
    };
    (e == 0).then_some(v)
}
