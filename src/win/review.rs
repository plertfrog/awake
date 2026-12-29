//! The approval screen for changes to Claude Code's settings.
//! Nothing is written unless the user presses the approval button here.

use super::app;
use super::claude::{self, Pending};
use super::{config_dirs_from_disk, data_dir, theme, wide};
use crate::{config, hooks};
use std::cell::Cell;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{EM_SETSEL, SetWindowTheme};
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static ANSWER: Cell<Option<bool>> = const { Cell::new(None) };
    static BRUSH: Cell<HBRUSH> = const { Cell::new(null_mut()) };
}

fn describe(p: &Pending, install: bool) -> String {
    let mut t = format!("File to change\r\n    {}\r\n\r\nWhy\r\n", p.path.display());
    t += if install {
        "    Claude Code will start Awake briefly when a session starts, works, waits or\r\n    \
         finishes, so Awake knows when to keep this PC on. Awake passes on only the event\r\n    \
         type, session id, folder name and task types. Prompts, replies and code are\r\n    \
         discarded at once and never stored.\r\n"
    } else {
        "    Awake stops receiving events. Claude automation then no longer works.\r\n"
    };
    t += "\r\nSafety\r\n    ";
    t += if p.before.is_some() {
        "The current file is copied first, to settings.json.awake-backup-<time> in the\r\n    \
         same folder. All other settings and hooks stay as they are.\r\n"
    } else {
        "The file does not exist yet and will be created.\r\n"
    };
    t += &format!("\r\nChanges ({})\r\n", p.plan.changes.len());
    for c in &p.plan.changes {
        t += &format!("    {c}\r\n");
    }
    if install {
        t += "\r\nExact entries to add\r\n";
        t += &hooks::snippet(&claude::exe_text()).replace('\n', "\r\n");
    }
    t
}

#[derive(Clone, Copy, PartialEq)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed,
}

/// Shows the change for one directory. Returns a message for the user.
/// `owner` is null when the setup program asks, without the running app.
pub fn run(owner: HWND, dir: &Path, install: bool) -> (Outcome, String) {
    let pending = match claude::prepare(dir, install) {
        Ok(p) => p,
        Err(e) => return (Outcome::Failed, e),
    };
    if pending.plan.changes.is_empty() {
        app::with(|a| set_expected(a, install));
        let what = if install { "Already set up." } else { "There is nothing to remove." };
        return (Outcome::Done, format!("{what} No change was needed."));
    }
    let title = if install { "Set up Claude Code integration" } else { "Remove Claude Code integration" };
    if !ask(owner, title, &describe(&pending, install)) {
        return (Outcome::Cancelled, "Cancelled. Nothing was changed.".into());
    }
    match claude::commit(&pending) {
        Err(e) => {
            app::with(|a| a.note("Claude settings change failed"));
            (Outcome::Failed, e)
        }
        Ok(backup) => {
            app::with(|a| {
                a.note(if install { "Claude hooks installed" } else { "Claude hooks removed" });
                set_expected(a, install);
                a.engine.request_query();
                a.refresh();
            });
            let b = backup.map_or(String::new(), |b| {
                format!(" Backup: {}", b.file_name().unwrap_or_default().to_string_lossy())
            });
            let done = if install { "Integration is set up." } else { "Integration was removed." };
            (Outcome::Done, format!("{done}{b}"))
        }
    }
}

fn set_expected(a: &mut app::App, on: bool) {
    a.engine.config.claude.hooks_expected = on;
    a.config_changed();
    a.check_health();
    a.refresh();
}

/// For the setup program, after the user chose the option there. Every file
/// still gets its own approval window, and only failures are reported.
pub fn setup_hooks() {
    let path = data_dir().join("config.json");
    let mut cfg = match config::load(&path) {
        config::Loaded::Ok(c) => c,
        _ => config::Config::default(),
    };
    let (mut done, mut failed) = (false, false);
    for dir in claude::all_dirs(&cfg.claude.config_dirs) {
        let (outcome, text) = run(null_mut(), &dir, true);
        done |= outcome == Outcome::Done;
        if outcome == Outcome::Failed {
            failed = true;
            let text = wide(&format!(
                "{text}\n\nYou can try again in Awake under Settings > Claude Code > Set up or repair."
            ));
            let title = wide("Set up Claude Code integration");
            let style = MB_ICONWARNING | MB_SETFOREGROUND;
            unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), style) };
        }
    }
    if done && !cfg.claude.hooks_expected {
        cfg.claude.hooks_expected = true;
        failed |= config::save(&path, &cfg).is_err();
    }
    std::process::exit(failed as i32);
}

/// Whether any known settings file holds Awake entries. An unreadable file
/// counts, so the uninstaller tells the user about it.
pub fn any_hooks() -> bool {
    claude::all_dirs(&config_dirs_from_disk())
        .iter()
        .any(|d| claude::prepare(d, false).map_or(true, |p| !p.plan.changes.is_empty()))
}

/// For the uninstaller, after the user agreed there. Removes only Awake's own
/// entries, with a backup, from every directory in the settings.
pub fn remove_all_silently() {
    let mut failed = false;
    for dir in claude::all_dirs(&config_dirs_from_disk()) {
        match claude::prepare(&dir, false) {
            Ok(p) if p.plan.changes.is_empty() => {}
            Ok(p) => failed |= claude::commit(&p).is_err(),
            Err(_) => failed = true,
        }
    }
    std::process::exit(failed as i32);
}

/// A modal window with scrollable text and two buttons.
fn ask(owner: HWND, title: &str, text: &str) -> bool {
    unsafe {
        let class = wide("AwakeReview");
        let inst = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = inst;
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassW(&wc); // Fails harmlessly the second time.

        let pal = theme::palette();
        let dpi = if owner.is_null() { GetDpiForSystem() } else { GetDpiForWindow(owner) }.max(96);
        let px = |v: i32| v * dpi as i32 / 96;
        BRUSH.set(CreateSolidBrush(pal.bg));
        ANSWER.set(None);

        let mut o: RECT = std::mem::zeroed();
        if owner.is_null() {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut o).cast(), 0);
        } else {
            GetWindowRect(owner, &mut o);
        }
        let (w, h) = (px(680), px(560));
        let title = wide(title);
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            (o.left + o.right - w) / 2,
            ((o.top + o.bottom - h) / 2).max(0),
            w,
            h,
            owner,
            null_mut(),
            inst,
            null(),
        );
        if hwnd.is_null() {
            DeleteObject(BRUSH.replace(null_mut()));
            return false;
        }
        theme::dark_title(hwnd, pal.dark);
        let mut c: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut c);
        let mono = theme::font(dpi, 9, 400, "Consolas");
        let ui = theme::font(dpi, 10, 400, "Segoe UI");
        let make = |class: &str, text: &str, style: u32, id: usize, x, y, w, h, font: HFONT| {
            let (cl, tx) = (wide(class), wide(text));
            let k = CreateWindowExW(
                0,
                cl.as_ptr(),
                tx.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
                x,
                y,
                w,
                h,
                hwnd,
                id as HMENU,
                inst,
                null(),
            );
            SendMessageW(k, WM_SETFONT, font as usize, 1);
            let theme = wide(if pal.dark { "DarkMode_Explorer" } else { "Explorer" });
            SetWindowTheme(k, theme.as_ptr(), null());
            k
        };
        let m = px(16);
        let (bw, bh) = (px(150), px(34));
        let by = c.bottom - m - bh;
        let edit_style = WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32;
        let edit = make("EDIT", text, edit_style, 10, m, m, c.right - 2 * m, by - 2 * m, mono);
        let yes = make(
            "BUTTON",
            "&Make this change",
            BS_PUSHBUTTON as u32,
            IDOK as usize,
            c.right - m - 2 * bw - px(8),
            by,
            bw,
            bh,
            ui,
        );
        // Cancel is the default, so a stray Enter changes nothing.
        let no = make(
            "BUTTON",
            "Cancel",
            BS_DEFPUSHBUTTON as u32,
            IDCANCEL as usize,
            c.right - m - bw,
            by,
            bw,
            bh,
            ui,
        );
        let _ = yes;
        SendMessageW(edit, EM_SETSEL, 0, 0);

        EnableWindow(owner, 0);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(no);
        let mut msg: MSG = std::mem::zeroed();
        while ANSWER.get().is_none() {
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                PostQuitMessage(0); // Hand the quit to the main loop.
                break;
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // Enable the owner first, or another program would come forward.
        EnableWindow(owner, 1);
        DestroyWindow(hwnd);
        SetForegroundWindow(owner);
        DeleteObject(mono);
        DeleteObject(ui);
        DeleteObject(BRUSH.replace(null_mut()));
        ANSWER.get() == Some(true)
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => match (w & 0xFFFF) as i32 {
                IDOK => ANSWER.set(Some(true)),
                IDCANCEL => ANSWER.set(Some(false)),
                _ => {}
            },
            WM_CLOSE => ANSWER.set(Some(false)),
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN => {
                let p = theme::palette();
                SetTextColor(w as HDC, p.text);
                SetBkColor(w as HDC, p.bg);
                return BRUSH.get() as LRESULT;
            }
            WM_ERASEBKGND => {
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                FillRect(w as HDC, &r, BRUSH.get());
                return 1;
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        0
    }
}
