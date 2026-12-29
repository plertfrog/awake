//! Local delivery of hook events over a named pipe.
//!
//! Only the current user may open the pipe, remote clients are rejected, and
//! every message is size-limited and validated by [`HookEvent::decode`].

use super::{Handle, instance, last_error, user_sid, wide};
use crate::event::{HookEvent, MAX_WIRE_BYTES};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::*;
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::Threading::*;

const ACK: u8 = 1;
/// A connected client that says nothing is dropped after this long.
const CLIENT_TIMEOUT_MS: u32 = 1000;

pub fn name() -> std::io::Result<String> {
    Ok(format!(r"\\.\pipe\Awake-v1-{}{}", user_sid()?, instance()))
}

pub struct Server {
    pipe: Handle,
    event: Handle,
}

// The handles are used by one thread at a time.
unsafe impl Send for Server {}

impl Server {
    pub fn new() -> std::io::Result<Self> {
        let sddl = wide(&format!("D:P(A;;GA;;;{})", user_sid()?));
        let name = wide(&name()?);
        unsafe {
            let mut sd = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, null_mut())
                == 0
            {
                return Err(last_error());
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let pipe = CreateNamedPipeW(
                name.as_ptr(),
                // FIRST_PIPE_INSTANCE: fail if someone else owns the name.
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64,
                MAX_WIRE_BYTES as u32,
                0,
                &sa,
            );
            let err = last_error();
            LocalFree(sd);
            if pipe == INVALID_HANDLE_VALUE {
                return Err(err);
            }
            let event = CreateEventW(null(), 1, 0, null());
            Ok(Server { pipe: Handle(pipe), event: Handle(event) })
        }
    }

    /// Blocks until one client was served. Uses no CPU while waiting.
    pub fn receive(&mut self) -> std::io::Result<Result<HookEvent, &'static str>> {
        unsafe {
            let connected = self.wait(INFINITE, |p, o| ConnectNamedPipe(p, o));
            if let Err(e) = connected
                && e.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32)
                && e.raw_os_error() != Some(ERROR_NO_DATA as i32)
            {
                return Err(e);
            }
            let mut buf = vec![0u8; MAX_WIRE_BYTES + 1];
            let got = self.wait(CLIENT_TIMEOUT_MS, |p, o| {
                ReadFile(p, buf.as_mut_ptr(), buf.len() as u32, null_mut(), o)
            });
            let result = match got {
                Ok(n) => HookEvent::decode(&buf[..n as usize]),
                Err(_) => Err("client sent nothing usable"),
            };
            if result.is_ok() {
                let ack = [ACK];
                let _ = self.wait(CLIENT_TIMEOUT_MS, |p, o| WriteFile(p, ack.as_ptr(), 1, null_mut(), o));
                // Wait for the client to close; disconnecting discards data.
                let mut b = [0u8];
                let _ = self.wait(CLIENT_TIMEOUT_MS, |p, o| ReadFile(p, b.as_mut_ptr(), 1, null_mut(), o));
            }
            DisconnectNamedPipe(self.pipe.0);
            Ok(result)
        }
    }

    /// Runs one overlapped operation with a time limit.
    unsafe fn wait(
        &self,
        timeout: u32,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> std::io::Result<u32> {
        unsafe {
            let mut o: OVERLAPPED = std::mem::zeroed();
            o.hEvent = self.event.0;
            ResetEvent(self.event.0);
            if start(self.pipe.0, &mut o) == 0 {
                let e = last_error();
                if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                    return Err(e);
                }
            }
            if WaitForSingleObject(self.event.0, timeout) != WAIT_OBJECT_0 {
                CancelIoEx(self.pipe.0, &o);
            }
            let mut n = 0;
            // Waits for the cancellation too, so `o` stays valid long enough.
            if GetOverlappedResult(self.pipe.0, &o, &mut n, 1) == 0 {
                return Err(last_error());
            }
            Ok(n)
        }
    }
}

/// Sends one event and waits for the acknowledgement.
pub fn send(bytes: &[u8], wait_ms: u32) -> std::io::Result<()> {
    let name = wide(&name()?);
    let deadline = super::now() + wait_ms as u64;
    unsafe {
        let pipe = loop {
            let h = CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                // The server may learn who we are but not act as us.
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            );
            if h != INVALID_HANDLE_VALUE {
                break Handle(h);
            }
            let e = last_error();
            let left = deadline.saturating_sub(super::now()) as u32;
            if e.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) || left == 0 {
                return Err(e);
            }
            WaitNamedPipeW(name.as_ptr(), left);
        };
        let mode = PIPE_READMODE_MESSAGE;
        SetNamedPipeHandleState(pipe.0, &mode, null(), null());
        let (mut ack, mut n) = ([0u8; 1], 0);
        let ok = TransactNamedPipe(
            pipe.0,
            bytes.as_ptr().cast(),
            bytes.len() as u32,
            ack.as_mut_ptr().cast(),
            1,
            &mut n,
            null_mut(),
        );
        if ok == 0 || ack[0] != ACK {
            return Err(last_error());
        }
        Ok(())
    }
}
