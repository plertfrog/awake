//! The notification-area icon.

use super::{copy_wide, theme};
use crate::icon::{self, Look};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Face {
    pub awake: bool,
    pub alert: bool,
}

pub struct Tray {
    hwnd: HWND,
    msg: u32,
    icon: HICON,
    shown: Option<(Face, bool, i32)>,
    tip: String,
    added: bool,
}

impl Tray {
    pub fn new(hwnd: HWND, msg: u32) -> Self {
        Tray { hwnd, msg, icon: null_mut(), shown: None, tip: String::new(), added: false }
    }

    fn data(&self, flags: u32) -> NOTIFYICONDATAW {
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = self.hwnd;
        d.uID = 1;
        d.uFlags = flags;
        d.uCallbackMessage = self.msg;
        d.hIcon = self.icon;
        copy_wide(&mut d.szTip, &self.tip);
        d
    }

    /// Explorer restarted, or its icon settings changed. Start over.
    pub fn reset(&mut self) {
        self.added = false;
        self.shown = None;
    }

    pub fn update(&mut self, face: Face, tip: &str) {
        let dark = theme::taskbar_dark();
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(self.hwnd).max(96)) };
        let want = Some((face, dark, size));
        if self.added && self.shown == want && self.tip == tip {
            return;
        }
        if self.shown != want {
            let ink = match (face.awake, dark) {
                (true, true) => icon::AMBER,
                (true, false) => [0xB4, 0x5F, 0x06], // darker, for contrast on light
                (false, true) => [0xF0; 3],
                (false, false) => [0x30; 3],
            };
            let look = if face.awake { Look::Open } else { Look::Closed };
            let new = make_icon(size as u32, look, ink, face.alert);
            let old = std::mem::replace(&mut self.icon, new);
            if !old.is_null() {
                unsafe { DestroyIcon(old) };
            }
            self.shown = want;
        }
        self.tip = tip.to_string();
        let mut d = self.data(NIF_ICON | NIF_TIP | NIF_SHOWTIP | NIF_MESSAGE);
        unsafe {
            if self.added && Shell_NotifyIconW(NIM_MODIFY, &d) != 0 {
                return;
            }
            // At sign-in the taskbar may not exist yet. `TaskbarCreated`
            // arrives when it does, and brings us back here.
            self.added = Shell_NotifyIconW(NIM_ADD, &d) != 0;
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }

    pub fn remove(&mut self) {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data(0)) };
        self.added = false;
    }
}

pub fn make_icon(size: u32, look: Look, ink: icon::Rgb, alert: bool) -> HICON {
    let bgra: Vec<u8> =
        icon::render(size, look, ink, alert).chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    let mask = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
    unsafe {
        let color = CreateBitmap(size as i32, size as i32, 1, 32, bgra.as_ptr().cast());
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, mask.as_ptr().cast());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let h = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        h
    }
}
