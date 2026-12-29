//! Colours, fonts and small drawing helpers that follow Windows settings.

use super::{startup::read_dword, wide};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::SetWindowTheme;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// `AWAKE_THEME=light|dark` overrides the Windows setting, for UI tests.
fn forced() -> Option<bool> {
    std::env::var("AWAKE_THEME").ok().map(|v| v == "dark")
}
pub fn apps_dark() -> bool {
    if let Some(d) = forced() {
        return d;
    }
    read_dword(PERSONALIZE, "AppsUseLightTheme") == Some(0)
}
pub fn taskbar_dark() -> bool {
    read_dword(PERSONALIZE, "SystemUsesLightTheme") != Some(1)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub contrast: bool,
    pub bg: u32,
    pub nav: u32,
    pub field: u32,
    pub text: u32,
    pub subtle: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub button: u32,
    pub hot: u32,
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

pub fn high_contrast() -> bool {
    let mut h: HIGHCONTRASTW = unsafe { std::mem::zeroed() };
    h.cbSize = size_of::<HIGHCONTRASTW>() as u32;
    unsafe {
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, h.cbSize, (&raw mut h).cast(), 0) != 0
            && h.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}

pub fn palette() -> Palette {
    if high_contrast() {
        let c = |i| unsafe { GetSysColor(i) };
        return Palette {
            dark: false,
            contrast: true,
            bg: c(COLOR_WINDOW),
            nav: c(COLOR_WINDOW),
            field: c(COLOR_WINDOW),
            text: c(COLOR_WINDOWTEXT),
            subtle: c(COLOR_WINDOWTEXT),
            accent: c(COLOR_HIGHLIGHT),
            on_accent: c(COLOR_HIGHLIGHTTEXT),
            button: c(COLOR_BTNFACE),
            hot: c(COLOR_BTNFACE),
        };
    }
    let accent = read_dword(r"Software\Microsoft\Windows\DWM", "AccentColor")
        .map_or(rgb(0, 0x67, 0xC0), |c| c & 0xFF_FFFF);
    let luma = (accent & 255) * 299 + (accent >> 8 & 255) * 587 + (accent >> 16 & 255) * 114;
    let on_accent = if luma > 140_000 { 0 } else { rgb(255, 255, 255) };
    let base = Palette {
        dark: true,
        contrast: false,
        bg: rgb(0x20, 0x20, 0x20),
        nav: rgb(0x1A, 0x1A, 0x1A),
        field: rgb(0x2D, 0x2D, 0x2D),
        text: rgb(0xF3, 0xF3, 0xF3),
        subtle: rgb(0xA8, 0xA8, 0xA8),
        accent,
        on_accent,
        button: rgb(0x37, 0x37, 0x37),
        hot: rgb(0x43, 0x43, 0x43),
    };
    if apps_dark() {
        return base;
    }
    Palette {
        dark: false,
        bg: rgb(0xF9, 0xF9, 0xF9),
        nav: rgb(0xF0, 0xF0, 0xF0),
        field: rgb(0xFF, 0xFF, 0xFF),
        text: rgb(0x1B, 0x1B, 0x1B),
        subtle: rgb(0x5F, 0x5F, 0x5F),
        button: rgb(0xE9, 0xE9, 0xE9),
        hot: rgb(0xDE, 0xDE, 0xDE),
        ..base
    }
}

pub fn dark_title(hwnd: HWND, dark: bool) {
    let v = dark as i32;
    unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const v).cast(), 4) };
}

/// Dark scroll bars and edit borders for standard controls.
pub fn dark_control(hwnd: HWND, dark: bool, edit: bool) {
    let name = wide(match (dark, edit) {
        (true, true) => "DarkMode_CFD",
        (true, false) => "DarkMode_Explorer",
        _ => "Explorer",
    });
    unsafe { SetWindowTheme(hwnd, name.as_ptr(), null()) };
}

/// Lets the native tray menu follow the dark setting.
///
/// This is the one undocumented call in Awake (uxtheme ordinals 135 and 136,
/// unchanged since Windows 10 1903). It is looked up at run time, and without
/// it the menu is simply light. The documented choice, an owner-drawn menu,
/// would lose screen-reader support.
pub fn follow_dark_menus() {
    unsafe {
        let lib = wide("uxtheme.dll");
        let m = LoadLibraryExW(lib.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if m.is_null() {
            return;
        }
        if let (Some(set), Some(flush)) =
            (GetProcAddress(m, 135 as *const u8), GetProcAddress(m, 136 as *const u8))
        {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set(1); // follow the system setting
            flush();
        }
    }
}

pub fn font(dpi: u32, points: i32, weight: i32, face: &str) -> HFONT {
    let face = wide(face);
    unsafe {
        CreateFontW(
            -(points * dpi as i32 / 72),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            0,
            face.as_ptr(),
        )
    }
}

pub fn fill(dc: HDC, r: &RECT, color: u32) {
    unsafe {
        let b = CreateSolidBrush(color);
        FillRect(dc, r, b);
        DeleteObject(b);
    }
}

/// An anti-aliased rounded rectangle, which plain GDI cannot draw.
pub fn fill_round(dc: HDC, r: &RECT, radius: f32, color: u32) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
        return;
    }
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (bi.bmiHeader.biWidth, bi.bmiHeader.biHeight) = (w, -h);
        (bi.bmiHeader.biPlanes, bi.bmiHeader.biBitCount) = (1, 32);
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() {
            return;
        }
        let px = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize);
        let (hw, hh) = (w as f32 / 2.0, h as f32 / 2.0);
        let radius = radius.min(hw).min(hh);
        for y in 0..h {
            for x in 0..w {
                // Signed distance to the rounded edge gives the coverage.
                let dx = ((x as f32 + 0.5 - hw).abs() - (hw - radius)).max(0.0);
                let dy = ((y as f32 + 0.5 - hh).abs() - (hh - radius)).max(0.0);
                let a = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                let ch = |s: u32| ((color >> s & 255) as f32 * a) as u32;
                px[(y * w + x) as usize] = ((a * 255.0) as u32) << 24 | ch(0) << 16 | ch(8) << 8 | ch(16);
            }
        }
        let mem = CreateCompatibleDC(dc);
        let old = SelectObject(mem, bmp);
        let bf = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        AlphaBlend(dc, r.left, r.top, w, h, mem, 0, 0, w, h, bf);
        SelectObject(mem, old);
        DeleteDC(mem);
        DeleteObject(bmp);
    }
}
