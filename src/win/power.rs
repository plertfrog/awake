//! Keep-awake through Windows power requests.
//!
//! `PowerSetRequest` is used instead of `SetThreadExecutionState`: it belongs
//! to a handle rather than a thread, and `powercfg /requests` shows its reason.
//! Windows drops the request by itself if Awake ends or crashes.

use super::{Handle, last_error, wide};
use crate::engine::Hold;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows_sys::Win32::System::Threading::*;

pub struct PowerHold {
    handle: Handle,
    current: Hold,
}

impl PowerHold {
    pub fn new() -> std::io::Result<Self> {
        let mut reason = wide("Awake is keeping this PC awake (manual or Claude Code activity)");
        let ctx = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: reason.as_mut_ptr() },
        };
        let h = unsafe { PowerCreateRequest(&ctx) };
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        Ok(PowerHold { handle: Handle(h), current: Hold::default() })
    }

    pub fn current(&self) -> Hold {
        self.current
    }

    /// Changes only what differs. On failure the state stays "not held", so
    /// the next call tries again.
    pub fn apply(&mut self, want: Hold) -> std::io::Result<()> {
        // A display request alone does not stop sleep; both are needed.
        let system = set(&self.handle, PowerRequestSystemRequired, &mut self.current.system, want.system);
        let display = set(&self.handle, PowerRequestDisplayRequired, &mut self.current.display, want.display);
        system.and(display)
    }

    /// Windows ends requests when the user chooses Sleep. Take them again.
    pub fn renew(&mut self) -> std::io::Result<()> {
        let want = self.current;
        self.apply(Hold::default())?;
        self.apply(want)
    }
}

fn set(h: &Handle, kind: POWER_REQUEST_TYPE, now: &mut bool, want: bool) -> std::io::Result<()> {
    if *now == want {
        return Ok(());
    }
    let ok = unsafe { if want { PowerSetRequest(h.0, kind) } else { PowerClearRequest(h.0, kind) } };
    if ok == 0 {
        return Err(last_error());
    }
    *now = want;
    Ok(())
}

/// Desktops report "unknown" or "online"; only a clear "offline" is battery.
pub fn on_ac() -> bool {
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    unsafe { GetSystemPowerStatus(&mut s) == 0 || s.ACLineStatus != 0 }
}

pub fn modern_standby() -> bool {
    let mut c: SYSTEM_POWER_CAPABILITIES = unsafe { std::mem::zeroed() };
    unsafe { GetPwrCapabilities(&mut c) != 0 && c.AoAc != 0 }
}
