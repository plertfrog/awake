//! One HTTPS request, made only when the user asks for an update check.

use super::{last_error, wide};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Networking::WinHttp::*;

const MAX_BODY: usize = 1024 * 1024;

struct Inet(*mut c_void);
impl Drop for Inet {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}
fn check(h: *mut c_void) -> Result<Inet, String> {
    if h.is_null() { Err(format!("network error ({})", last_error())) } else { Ok(Inet(h)) }
}

/// HTTPS only. Certificates are verified by Windows.
pub fn get(host: &str, path: &str) -> Result<Vec<u8>, String> {
    let (agent, host, verb, path) = (wide("Awake"), wide(host), wide("GET"), wide(path));
    unsafe {
        let s = check(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 10_000, 10_000);
        let c = check(WinHttpConnect(s.0, host.as_ptr(), 443, 0))?;
        let r = check(WinHttpOpenRequest(
            c.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        if WinHttpSendRequest(r.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(r.0, null_mut()) == 0
        {
            return Err(format!("network error ({})", last_error()));
        }
        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut len,
            null_mut(),
        );
        match status {
            200 => {}
            404 => return Err("no published release was found".into()),
            n => return Err(format!("the server answered {n}")),
        }
        let mut body = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut n = 0;
            if WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) == 0 {
                return Err(format!("network error ({})", last_error()));
            }
            if n == 0 {
                return Ok(body);
            }
            body.extend(&buf[..n as usize]);
            if body.len() > MAX_BODY {
                return Err("the answer was too large".into());
            }
        }
    }
}
