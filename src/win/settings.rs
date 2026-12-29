//! The settings window: a list of pages, each a list of rows.
//!
//! Controls are standard Windows buttons and edit boxes, so keyboard and
//! screen readers work. Only their painting is replaced (custom draw).
//! The window and everything in it exists only while it is open.

use super::app::{self, App};
use super::theme::{self, Palette};
use super::*;
use super::{claude, http, review, startup};
use crate::config::{Config, format_minutes, parse_duration, parse_hotkey};
use crate::engine::{Activity, Phase, format_left};
use crate::{hooks, log, sim, update};
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::SystemServices::SS_NOPREFIX;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Welcome,
    General,
    Claude,
    Activity,
    Diagnostics,
}
const NAV: [(Page, &str); 4] = [
    (Page::General, "General"),
    (Page::Claude, "Claude Code"),
    (Page::Activity, "Activity"),
    (Page::Diagnostics, "Diagnostics"),
];

/// Control identifiers. Toggles and fields map to one setting each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u16)]
enum Id {
    // toggles
    Autostart = 100,
    ManualDisplay,
    ManualBattery,
    DisplayBattery,
    Hotkey,
    ClaudeOn,
    Paused,
    Desktop,
    Terminal,
    ClaudeDisplay,
    ClaudeBattery,
    ClaudeLock,
    Details,
    // fields
    Presets,
    HotkeyText,
    Grace,
    Waiting,
    Stale,
    Background,
    Dirs,
    Custom,
    Report,
    // buttons
    StartCustom,
    CheckUpdate,
    Setup,
    Remove,
    Copy,
    Finish,
    RunChecks,
    Simulate,
    Export,
    ShowLog,
    ClearLog,
    // live text
    TextManual,
    TextHotkey,
    TextUpdate,
    TextClaude,
    TextWhy,
    TextSessions,
    TextWelcome,
}

fn id_from(v: usize) -> Option<Id> {
    let v = v as u16;
    // Contiguous and `repr(u16)`, bounded by the first and last variant.
    (Id::Autostart as u16..=Id::TextWelcome as u16)
        .contains(&v)
        .then(|| unsafe { std::mem::transmute::<u16, Id>(v) })
}

enum Row {
    Head(&'static str),
    Text(&'static str),
    Live(Id),
    Toggle(Id, &'static str, &'static str),
    Field(Id, &'static str, &'static str, i32),
    Buttons(&'static [(Id, &'static str)]),
    Report,
}

fn rows(page: Page) -> Vec<Row> {
    use Row::*;
    match page {
        Page::Welcome => vec![
            Head("Welcome to Awake"),
            Text(
                "Awake sits in the notification area. Left-click the eye to keep this PC on, right-click it for more.",
            ),
            Head("Claude Code"),
            Text(
                "Awake can also keep the PC on by itself while Claude Code is working. Choose what to follow:",
            ),
            Toggle(Id::Desktop, "Claude Code in the Desktop app", "Recommended"),
            Toggle(Id::Terminal, "Claude Code in the terminal and in editors", "Optional"),
            Text(
                "This adds entries to your Claude Code user settings. You see the exact change first and decide then. Both choices use the same entries; Awake tells the two apart when an event arrives.",
            ),
            Buttons(&[(Id::Setup, "Review the change..."), (Id::Copy, "Copy for manual setup")]),
            Live(Id::TextWelcome),
            Head("Windows"),
            Toggle(Id::Autostart, "Start Awake with Windows", "It starts quietly in the notification area"),
            Buttons(&[(Id::Finish, "Finish")]),
        ],
        Page::General => vec![
            Head("Manual Awake"),
            Live(Id::TextManual),
            Field(Id::Custom, "Keep on for", "For example 90, 1:30 or 2h 15m", 110),
            Buttons(&[(Id::StartCustom, "Start")]),
            Toggle(
                Id::ManualDisplay,
                "Keep the display on too",
                "Otherwise the screen may turn off while the PC stays on",
            ),
            Toggle(Id::ManualBattery, "Allow on battery", ""),
            Field(Id::Presets, "Menu durations", "In minutes, separated by commas", 180),
            Head("Keyboard shortcut"),
            Toggle(Id::Hotkey, "Use a shortcut for manual Awake", ""),
            Field(Id::HotkeyText, "Shortcut", "Ctrl, Alt or Win, plus a letter, digit or F-key", 180),
            Live(Id::TextHotkey),
            Head("Windows"),
            Toggle(Id::Autostart, "Start with Windows", "It starts quietly in the notification area"),
            Toggle(
                Id::DisplayBattery,
                "Allow keeping the display on while on battery",
                "Applies to manual Awake and Claude automation",
            ),
            Head("Updates"),
            Live(Id::TextUpdate),
            Buttons(&[(Id::CheckUpdate, "Check for updates")]),
        ],
        Page::Claude => vec![
            Head("Integration"),
            Live(Id::TextClaude),
            Buttons(&[
                (Id::Setup, "Set up or repair..."),
                (Id::Remove, "Remove..."),
                (Id::Copy, "Copy for manual setup"),
            ]),
            Head("Automation"),
            Toggle(Id::ClaudeOn, "Keep the PC on while Claude Code works", ""),
            Toggle(Id::Paused, "Pause for now", "Ends when you resume or restart Awake"),
            Toggle(Id::Desktop, "Desktop app", ""),
            Toggle(Id::Terminal, "Terminal and editors", ""),
            Toggle(Id::ClaudeDisplay, "Keep the display on too", ""),
            Toggle(Id::ClaudeBattery, "Allow on battery", ""),
            Toggle(Id::ClaudeLock, "Pause while Windows is locked", ""),
            Head("Time limits, in minutes"),
            Field(Id::Grace, "Grace period", "Stay on this long after all work has finished", 70),
            Field(Id::Waiting, "Waiting for you", "Give up this long after Claude asked you something", 70),
            Field(
                Id::Stale,
                "No sign of life",
                "Check on a working thread after this long without an event",
                70,
            ),
            Field(
                Id::Background,
                "Background tasks only",
                "Limit when just a background task, such as a server, is left",
                70,
            ),
            Head("More"),
            Field(Id::Dirs, "Extra configuration folders", "Full paths, separated by semicolons", 260),
            Text(
                "The Claude Desktop app has its own option to keep the computer awake (Settings, Claude Code). While that is on, the PC can stay on longer than Awake asks for. Threads that run in Anthropic's cloud do not need this PC and are not counted.",
            ),
        ],
        Page::Activity => vec![
            Head("Why is the PC on?"),
            Live(Id::TextWhy),
            Head("Claude Code threads"),
            Live(Id::TextSessions),
        ],
        Page::Diagnostics => vec![
            Head("Diagnostics"),
            Buttons(&[
                (Id::RunChecks, "Run checks"),
                (Id::Simulate, "Run simulator"),
                (Id::ShowLog, "Show log"),
            ]),
            Report,
            Toggle(
                Id::Details,
                "Include names, paths and ids when saving",
                "Off: they are replaced before the report is saved",
            ),
            Buttons(&[(Id::Export, "Save report..."), (Id::ClearLog, "Clear log")]),
        ],
    }
}

// ---- mapping to settings ---------------------------------------------------

fn flag(c: &mut Config, id: Id) -> Option<&mut bool> {
    Some(match id {
        Id::Autostart => &mut c.autostart,
        Id::ManualDisplay => &mut c.manual.display,
        Id::ManualBattery => &mut c.manual.on_battery,
        Id::DisplayBattery => &mut c.display_on_battery,
        Id::Hotkey => &mut c.hotkey_enabled,
        Id::ClaudeOn => &mut c.claude.enabled,
        Id::Desktop => &mut c.claude.desktop,
        Id::Terminal => &mut c.claude.terminal,
        Id::ClaudeDisplay => &mut c.claude.display,
        Id::ClaudeBattery => &mut c.claude.on_battery,
        Id::ClaudeLock => &mut c.claude.pause_when_locked,
        _ => return None,
    })
}

fn field_text(c: &Config, id: Id) -> String {
    match id {
        Id::Presets => c.manual.presets.iter().map(u32::to_string).collect::<Vec<_>>().join(", "),
        Id::HotkeyText => c.hotkey.clone(),
        Id::Grace => c.claude.grace_minutes.to_string(),
        Id::Waiting => c.claude.waiting_minutes.to_string(),
        Id::Stale => c.claude.stale_minutes.to_string(),
        Id::Background => c.claude.background_minutes.to_string(),
        Id::Dirs => c.claude.config_dirs.join("; "),
        _ => String::new(),
    }
}

/// Stores an edited field. False if the text makes no sense.
fn store_field(c: &mut Config, id: Id, text: &str) -> bool {
    let number = text.trim().parse::<u32>();
    let slot = match id {
        Id::Grace => &mut c.claude.grace_minutes,
        Id::Waiting => &mut c.claude.waiting_minutes,
        Id::Stale => &mut c.claude.stale_minutes,
        Id::Background => &mut c.claude.background_minutes,
        Id::Presets => {
            let v: Option<Vec<u32>> =
                text.split([',', ';']).filter(|s| !s.trim().is_empty()).map(parse_duration).collect();
            return v.map(|v| c.manual.presets = v).is_some();
        }
        Id::HotkeyText => {
            let ok = parse_hotkey(text).is_some();
            if ok {
                c.hotkey = text.trim().to_string();
            }
            return ok;
        }
        Id::Dirs => {
            let v: Vec<String> = text
                .split(';')
                .map(|s| s.trim().trim_matches('"').to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let ok = v.iter().all(|d| std::path::Path::new(d).is_absolute());
            if ok {
                c.claude.config_dirs = v;
            }
            return ok;
        }
        _ => return true,
    };
    number.map(|n| *slot = n).is_ok()
}

fn live_text(a: &App, id: Id, ui: &Messages) -> String {
    let now = now();
    match id {
        Id::TextManual => match a.engine.manual() {
            None => "Off. Left-click the tray icon to switch it on.".into(),
            Some(m) => match m.until {
                None => "On until you turn it off.".into(),
                Some(t) => format!("On, {} left.", format_left(t.saturating_sub(now))),
            },
        },
        Id::TextHotkey => a.hotkey_error.clone().unwrap_or_default(),
        Id::TextUpdate => {
            let base = format!("Awake {}. Awake never checks by itself.", update::version());
            if ui.update.is_empty() { base } else { format!("{base}\n{}", ui.update) }
        }
        Id::TextWelcome => ui.setup.clone(),
        Id::TextClaude => {
            let state = match (&a.alert, a.engine.config.claude.hooks_expected) {
                (Some(p), _) => format!("Needs attention: {p}"),
                (None, true) => "Set up.".into(),
                (None, false) => "Not set up yet. Without it, Awake only finds work when it starts.".into(),
            };
            let seen = match a.last_event {
                Some((t, _)) => {
                    format!(" Last event {} ago.", format_left(now.saturating_sub(t)))
                }
                None => " No event since Awake started.".into(),
            };
            if ui.setup.is_empty() {
                format!("{state}{seen}")
            } else {
                format!("{state}{seen}\n{}", ui.setup)
            }
        }
        Id::TextWhy => {
            let r = a.engine.reasons(now);
            let mut t = if r.is_empty() { "Awake is not holding the PC on.".into() } else { r.join("\n") };
            if a.engine.paused() {
                t += "\nClaude automation is paused.";
            }
            t
        }
        Id::TextSessions => sessions_text(a),
        _ => String::new(),
    }
}

fn sessions_text(a: &App) -> String {
    let mut v: Vec<_> = a.engine.sessions().collect();
    v.sort_by_key(|s| (!a.engine.holds(s), s.activity() == Activity::Idle, s.label()));
    let active = v.iter().filter(|s| s.activity() != Activity::Idle).count();
    let mut t = format!("{active} active, {} known", v.len());
    if let Phase::Grace { until } = a.engine.phase() {
        t += &format!(". Releasing in {}", format_left(until.saturating_sub(now())));
    }
    for s in v.iter().take(40) {
        let mark = if a.engine.holds(s) { "\u{25CF}" } else { "\u{25CB}" };
        t += &format!("\n{mark} {}: {}", s.label(), s.detail());
        if a.engine.holds(s) {
            t += " (keeps the PC on)";
        }
    }
    t
}

// ---- window ----------------------------------------------------------------

#[derive(Default)]
struct Messages {
    setup: String,
    update: String,
    report: String,
}

enum Item {
    /// A single control that spans the width.
    Wide(HWND, Kind),
    /// Label, description, edit box, width of the box.
    Field(HWND, HWND, HWND, i32),
    Buttons(Vec<HWND>),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Head,
    Text,
    Toggle,
    Report,
}

struct Ui {
    hwnd: HWND,
    panel: HWND,
    nav: Vec<HWND>,
    page: Page,
    items: Vec<Item>,
    pal: Palette,
    dpi: u32,
    fonts: [HFONT; 4],    // body, small, head, mono
    brushes: [HBRUSH; 3], // bg, nav, field
    scroll: i32,
    height: i32,
    messages: Messages,
    details: bool,
    busy: bool,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}
fn ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|u| u.try_borrow_mut().ok()?.as_mut().map(f))
}

const WM_LIVE: u32 = WM_APP + 50;
const WM_REVEAL: u32 = WM_APP + 52;
const TIMER: usize = 9;

pub fn is_dialog_message(m: &MSG) -> bool {
    match ui(|u| u.hwnd) {
        Some(h) => unsafe { IsDialogMessageW(h, m) != 0 },
        None => false,
    }
}

/// The engine state changed. Posted, because the caller holds the app state.
pub fn changed() {
    if let Some(h) = ui(|u| u.hwnd) {
        unsafe { PostMessageW(h, WM_LIVE, 0, 0) };
    }
}

pub fn close() {
    if let Some(h) = ui(|u| u.hwnd) {
        commit_fields();
        unsafe { DestroyWindow(h) };
    }
}

pub fn set_report(text: String) {
    let edit = ui(|u| {
        u.busy = false;
        u.messages.report = text.clone();
        unsafe { GetDlgItem(u.panel, Id::Report as i32) }
    });
    if let Some(e) = edit.filter(|e| !e.is_null()) {
        set_text(e, &text);
    }
}

pub fn open(page: Option<Page>) {
    let onboarded = app::with(|a| a.engine.config.onboarded).unwrap_or(true);
    let page = if onboarded { page.unwrap_or(Page::General) } else { Page::Welcome };
    if let Some(h) = ui(|u| u.hwnd) {
        if page != Page::General {
            show_page(page);
        }
        unsafe {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
            SetForegroundWindow(h);
        }
        return;
    }
    unsafe {
        let inst = GetModuleHandleW(null());
        let (class, panel_class) = (wide("AwakeSettings"), wide("AwakePanel"));
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.hInstance = inst;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpfnWndProc = Some(proc);
        wc.lpszClassName = class.as_ptr();
        wc.hIcon = LoadIconW(inst, std::ptr::without_provenance(1));
        RegisterClassW(&wc);
        wc.lpfnWndProc = Some(panel_proc);
        wc.lpszClassName = panel_class.as_ptr();
        RegisterClassW(&wc);

        let title = wide("Awake");
        let style = WS_OVERLAPPEDWINDOW & !WS_MAXIMIZEBOX | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            title.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            400,
            400,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd);
        let px = |v: i32| v * dpi as i32 / 96;
        // Large, but never larger than the screen's work area.
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        let wa = mi.rcWork;
        let (w, h) = (px(780).min(wa.right - wa.left), px(640).min(wa.bottom - wa.top));
        let (x, y) = ((wa.left + wa.right - w) / 2, (wa.top + wa.bottom - h) / 2);
        SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);

        let empty = wide("");
        let panel = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            panel_class.as_ptr(),
            empty.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_CLIPCHILDREN,
            0,
            0,
            10,
            10,
            hwnd,
            null_mut(),
            inst,
            null(),
        );
        let button = wide("BUTTON");
        let nav = NAV
            .iter()
            .enumerate()
            .map(|(i, (_, label))| {
                let first = if i == 0 { WS_GROUP | WS_TABSTOP } else { 0 };
                let label = wide(label);
                CreateWindowExW(
                    0,
                    button.as_ptr(),
                    label.as_ptr(),
                    WS_CHILD | first | BS_AUTORADIOBUTTON as u32,
                    0,
                    0,
                    10,
                    10,
                    hwnd,
                    (1 + i) as HMENU,
                    inst,
                    null(),
                )
            })
            .collect();
        let u = Ui {
            hwnd,
            panel,
            nav,
            page,
            items: vec![],
            pal: theme::palette(),
            dpi,
            fonts: [null_mut(); 4],
            brushes: [null_mut(); 3],
            scroll: 0,
            height: 0,
            messages: Messages::default(),
            details: false,
            busy: false,
        };
        UI.with(|s| *s.borrow_mut() = Some(u));
        restyle();
        show_page(page);
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, TIMER, 1000, None);
    }
}

/// (Re)creates fonts and brushes for the current theme and scale.
fn restyle() {
    let Some((hwnd, panel, pal, nav, font)) = ui(|u| unsafe {
        free_style(u);
        u.pal = theme::palette();
        let f = |pt, w| theme::font(u.dpi, pt, w, "Segoe UI Variable Text");
        u.fonts = [f(10, 400), f(9, 400), f(14, 600), theme::font(u.dpi, 9, 400, "Consolas")];
        u.brushes = [u.pal.bg, u.pal.nav, u.pal.field].map(|c| CreateSolidBrush(c));
        (u.hwnd, u.panel, u.pal, u.nav.clone(), u.fonts[0])
    }) else {
        return;
    };
    theme::dark_title(hwnd, pal.dark);
    theme::dark_control(panel, pal.dark, false);
    for n in nav {
        unsafe { SendMessageW(n, WM_SETFONT, font as usize, 1) };
    }
}

fn free_style(u: &mut Ui) {
    for o in u.fonts.iter_mut().chain(u.brushes.iter_mut()) {
        if !o.is_null() {
            unsafe { DeleteObject(*o) };
            *o = null_mut();
        }
    }
}

fn show_page(page: Page) {
    commit_fields();
    let Some((panel, hwnd, nav, fonts, pal, old, report)) = ui(|u| {
        u.page = page;
        u.scroll = 0;
        let old = std::mem::take(&mut u.items);
        (u.panel, u.hwnd, u.nav.clone(), u.fonts, u.pal, old, u.messages.report.clone())
    }) else {
        return;
    };
    unsafe {
        for item in old {
            let all = match item {
                Item::Wide(h, _) => vec![h],
                Item::Field(a, b, c, _) => vec![a, b, c],
                Item::Buttons(v) => v,
            };
            for h in all {
                DestroyWindow(h);
            }
        }
        for (i, n) in nav.iter().enumerate() {
            ShowWindow(*n, if page == Page::Welcome { SW_HIDE } else { SW_SHOWNA });
            SendMessageW(*n, BM_SETCHECK, (NAV[i].0 == page) as usize, 0);
        }
        let inst = GetModuleHandleW(null());
        let make = |class: &str, text: &str, style: u32, id: usize, font: HFONT, edge: u32| {
            let (c, t) = (wide(class), wide(text));
            let h = CreateWindowExW(
                edge,
                c.as_ptr(),
                t.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                10,
                10,
                panel,
                id as HMENU,
                inst,
                null(),
            );
            SendMessageW(h, WM_SETFONT, font as usize, 0);
            h
        };
        let mut items = Vec::new();
        for row in rows(page) {
            items.push(match row {
                Row::Head(t) => Item::Wide(make("STATIC", t, SS_NOPREFIX, 0, fonts[2], 0), Kind::Head),
                Row::Text(t) => Item::Wide(make("STATIC", t, SS_NOPREFIX, 0, fonts[0], 0), Kind::Text),
                Row::Live(id) => {
                    Item::Wide(make("STATIC", "", SS_NOPREFIX, id as usize, fonts[0], 0), Kind::Text)
                }
                Row::Toggle(id, label, desc) => {
                    // The description is part of the name, so it is read out.
                    let t = if desc.is_empty() { label.into() } else { format!("{label}\n{desc}") };
                    let style = WS_TABSTOP | (BS_AUTOCHECKBOX | BS_MULTILINE) as u32;
                    Item::Wide(make("BUTTON", &t, style, id as usize, fonts[0], 0), Kind::Toggle)
                }
                Row::Field(id, label, desc, w) => {
                    let l = make("STATIC", label, SS_NOPREFIX, 0, fonts[0], 0);
                    let d = make("STATIC", desc, SS_NOPREFIX, 1, fonts[1], 0);
                    let style = WS_TABSTOP | ES_AUTOHSCROLL as u32;
                    let e = make("EDIT", "", style, id as usize, fonts[0], WS_EX_CLIENTEDGE);
                    let m = (6 * GetDpiForWindow(panel) / 96) as isize;
                    SendMessageW(e, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, m << 16 | m);
                    theme::dark_control(e, pal.dark, true);
                    Item::Field(l, d, e, w)
                }
                Row::Buttons(list) => Item::Buttons(
                    list.iter()
                        .map(|(id, t)| {
                            make("BUTTON", t, WS_TABSTOP | BS_PUSHBUTTON as u32, *id as usize, fonts[0], 0)
                        })
                        .collect(),
                ),
                Row::Report => {
                    let style = WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY) as u32;
                    let e = make("EDIT", "", style, Id::Report as usize, fonts[3], WS_EX_CLIENTEDGE);
                    SendMessageW(e, EM_SETLIMITTEXT, 0, 0);
                    theme::dark_control(e, pal.dark, false);
                    set_text(
                        e,
                        if report.is_empty() { "Run checks to see how Awake is doing." } else { &report },
                    );
                    Item::Wide(e, Kind::Report)
                }
            });
        }
        ui(|u| u.items = items);
        load_values();
        update_live();
        layout();
        InvalidateRect(hwnd, null(), 1);
    }
}

/// Copies settings into the toggles and fields of the current page.
fn load_values() {
    let Some((mut cfg, paused)) = app::with(|a| (a.engine.config.clone(), a.engine.paused())) else {
        return;
    };
    let Some((controls, details)) = ui(|u| (controls(u), u.details)) else { return };
    for (h, id) in controls {
        let on = match id {
            Id::Paused => Some(paused),
            Id::Details => Some(details),
            _ => flag(&mut cfg, id).map(|b| *b),
        };
        if let Some(on) = on {
            unsafe { SendMessageW(h, BM_SETCHECK, on as usize, 0) };
        } else if (Id::Presets as u16..=Id::Dirs as u16).contains(&(id as u16)) {
            set_text(h, &field_text(&cfg, id));
            unsafe { SendMessageW(h, EM_SETMODIFY, 0, 0) };
        }
    }
}

fn controls(u: &Ui) -> Vec<(HWND, Id)> {
    u.items
        .iter()
        .flat_map(|i| match i {
            Item::Wide(h, _) => vec![*h],
            Item::Field(_, _, e, _) => vec![*e],
            Item::Buttons(v) => v.clone(),
        })
        .filter_map(|h| Some((h, id_from(unsafe { GetDlgCtrlID(h) } as usize)?)))
        .collect()
}

fn text_of(h: HWND) -> String {
    let mut buf = [0u16; 4096];
    let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn set_text(h: HWND, t: &str) {
    let t = wide(t);
    unsafe { SetWindowTextW(h, t.as_ptr()) };
}

/// Refreshes live texts and moves things only if a text changed.
fn update_live() {
    let Some(live) = ui(|u| {
        app::with(|a| {
            controls(u)
                .into_iter()
                .filter(|(_, id)| *id as u16 >= Id::TextManual as u16)
                .map(|(h, id)| (h, live_text(a, id, &u.messages)))
                .collect::<Vec<_>>()
        })
    })
    .flatten() else {
        return;
    };
    let mut moved = false;
    for (h, t) in live {
        let old = text_of(h);
        if old != t {
            // A changing countdown keeps its line count; avoid a relayout.
            moved |= old.lines().count() != t.lines().count() || old.len().abs_diff(t.len()) > 6;
            set_text(h, &t);
        }
    }
    if moved {
        layout();
    }
}

/// Saves fields the user edited. Nonsense is refused and restored.
fn commit_fields() {
    let Some(fields) = ui(|u| {
        controls(u)
            .into_iter()
            .filter(|(_, id)| (Id::Presets as u16..=Id::Dirs as u16).contains(&(*id as u16)))
            .collect::<Vec<_>>()
    }) else {
        return;
    };
    for (h, id) in fields {
        if unsafe { SendMessageW(h, EM_GETMODIFY, 0, 0) } == 0 {
            continue;
        }
        unsafe { SendMessageW(h, EM_SETMODIFY, 0, 0) };
        let text = text_of(h);
        let shown = app::with(|a| {
            let ok = store_field(&mut a.engine.config, id, &text);
            if ok {
                a.config_changed();
                if id == Id::HotkeyText {
                    a.apply_hotkey();
                }
            } else {
                unsafe { MessageBeep(MB_ICONWARNING) };
            }
            field_text(&a.engine.config, id)
        });
        if let Some(s) = shown {
            set_text(h, &s);
            unsafe { SendMessageW(h, EM_SETMODIFY, 0, 0) };
        }
    }
}

// ---- layout ----------------------------------------------------------------

fn layout() {
    let Some((hwnd, panel, nav, page, dpi)) = ui(|u| (u.hwnd, u.panel, u.nav.clone(), u.page, u.dpi)) else {
        return;
    };
    let px = |v: i32| v * dpi as i32 / 96;
    unsafe {
        let mut c: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut c);
        let nav_w = if page == Page::Welcome { 0 } else { px(170) };
        for (i, n) in nav.iter().enumerate() {
            let y = px(12) + i as i32 * px(40);
            MoveWindow(*n, px(8), y, px(154), px(36), 1);
        }
        MoveWindow(panel, nav_w, 0, c.right - nav_w, c.bottom, 1);
        place(panel, dpi, c.bottom);
    }
}

fn place(panel: HWND, dpi: u32, view: i32) {
    let px = |v: i32| v * dpi as i32 / 96;
    let mut c: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(panel, &mut c) };
    let left = px(24);
    let width = (c.right - 2 * left).max(px(200));
    // Measure first, then move, so the borrow is not held while moving.
    let Some((moves, total)) = ui(|u| unsafe {
        let dc = GetDC(panel);
        let measure = |h: HWND, font: HFONT, w: i32| {
            let old = SelectObject(dc, font);
            let t = wide(&text_of(h));
            let mut r = RECT { left: 0, top: 0, right: w, bottom: 0 };
            DrawTextW(dc, t.as_ptr(), -1, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(dc, old);
            r.bottom
        };
        let mut y = px(16);
        let mut moves: Vec<(HWND, i32, i32, i32, i32)> = vec![];
        for item in &u.items {
            match item {
                Item::Wide(h, kind) => {
                    let (before, hgt, after) = match kind {
                        Kind::Head => (px(8), measure(*h, u.fonts[2], width), px(8)),
                        Kind::Text => match measure(*h, u.fonts[0], width) {
                            _ if text_of(*h).is_empty() => (0, 0, 0),
                            n => (0, n, px(10)),
                        },
                        Kind::Toggle => {
                            let two = text_of(*h).contains('\n');
                            (0, px(if two { 48 } else { 36 }), px(4))
                        }
                        Kind::Report => (0, px(330), px(10)),
                    };
                    y += before;
                    // A toggle draws its label inset, so its row starts further out.
                    let out = if matches!(kind, Kind::Toggle) { px(6) } else { 0 };
                    moves.push((*h, left - out, y, width + 2 * out, hgt));
                    y += hgt + after;
                }
                Item::Field(l, d, e, w) => {
                    let w = px(*w);
                    let text_w = width - w - px(16);
                    let lh = measure(*l, u.fonts[0], text_w);
                    let dh = measure(*d, u.fonts[1], text_w);
                    moves.push((*l, left, y + px(4), text_w, lh));
                    moves.push((*d, left, y + px(4) + lh, text_w, dh));
                    let eh = measure(*l, u.fonts[0], text_w) + px(6);
                    moves.push((*e, left + width - w, y + px(8), w, eh));
                    y += (px(4) + lh + dh).max(px(36)) + px(8);
                }
                Item::Buttons(v) => {
                    let mut x = left;
                    for h in v {
                        let old = SelectObject(dc, u.fonts[0]);
                        let t = wide(&text_of(*h));
                        let mut r: RECT = std::mem::zeroed();
                        DrawTextW(dc, t.as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE);
                        SelectObject(dc, old);
                        let w = (r.right + px(28)).max(px(90));
                        moves.push((*h, x, y + px(2), w, px(32)));
                        x += w + px(8);
                    }
                    y += px(32) + px(14);
                }
            }
        }
        ReleaseDC(panel, dc);
        u.height = y + px(12);
        u.scroll = u.scroll.clamp(0, (u.height - view).max(0));
        (moves, (u.height, u.scroll))
    }) else {
        return;
    };
    let (height, scroll) = total;
    unsafe {
        for (h, x, y, w, hgt) in moves {
            MoveWindow(h, x, y - scroll, w, hgt, 1);
        }
        let mut si: SCROLLINFO = std::mem::zeroed();
        si.cbSize = size_of::<SCROLLINFO>() as u32;
        si.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
        si.nMax = height - 1;
        si.nPage = view as u32;
        si.nPos = scroll;
        SetScrollInfo(panel, SB_VERT, &si, 1);
    }
}

fn scroll_to(panel: HWND, y: i32) {
    let mut c: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(panel, &mut c) };
    let delta = ui(|u| {
        let new = y.clamp(0, (u.height - c.bottom).max(0));
        let d = u.scroll - new;
        u.scroll = new;
        (d, new)
    });
    if let Some((d, pos)) = delta.filter(|d| d.0 != 0) {
        unsafe {
            ScrollWindowEx(
                panel,
                0,
                d,
                null(),
                null(),
                null_mut(),
                null_mut(),
                SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE,
            );
            SetScrollPos(panel, SB_VERT, pos, 1);
        }
    }
}

/// Keeps the control that has the keyboard focus in view.
fn reveal(panel: HWND, child: HWND) {
    unsafe {
        let (mut r, mut c): (RECT, RECT) = std::mem::zeroed();
        GetWindowRect(child, &mut r);
        MapWindowPoints(null_mut(), panel, (&raw mut r).cast(), 2);
        GetClientRect(panel, &mut c);
        let pos = ui(|u| u.scroll).unwrap_or(0);
        if r.top < 0 {
            scroll_to(panel, pos + r.top - 16);
        } else if r.bottom > c.bottom {
            scroll_to(panel, pos + (r.bottom - c.bottom + 16).min(r.top));
        }
    }
}

// ---- actions ---------------------------------------------------------------

fn clicked(id: Id, control: HWND) {
    let owner = ui(|u| u.hwnd).unwrap_or(null_mut());
    let checked = unsafe { SendMessageW(control, BM_GETCHECK, 0, 0) } == 1;
    match id {
        Id::Details => drop(ui(|u| u.details = checked)),
        Id::Paused => drop(app::with(|a| {
            a.engine.set_paused(checked);
            if !checked {
                a.engine.request_query();
            }
            a.refresh();
        })),
        Id::StartCustom => {
            let field = ui(|u| unsafe { GetDlgItem(u.panel, Id::Custom as i32) });
            match field.map(text_of).as_deref().and_then(parse_duration) {
                Some(m) => {
                    app::with(|a| {
                        a.start_manual(Some(m));
                        a.note(&format!("manual timer started for {}", format_minutes(m)));
                    });
                }
                None => unsafe {
                    MessageBeep(MB_ICONWARNING);
                    if let Some(f) = field {
                        SetFocus(f);
                    }
                },
            }
        }
        Id::Setup | Id::Remove => {
            commit_fields();
            let extra = app::with(|a| a.engine.config.claude.config_dirs.clone()).unwrap_or_default();
            let mut last = String::new();
            for dir in claude::all_dirs(&extra) {
                last = review::run(owner, &dir, id == Id::Setup).1;
            }
            ui(|u| u.messages.setup = last);
            update_live();
        }
        Id::Copy => {
            let ok = copy_text(owner, &hooks::snippet(&claude::exe_text()));
            let file = claude::settings_file(&claude::default_dir());
            let m = if ok {
                format!("Copied. Merge the \"hooks\" part into {}", file.display())
            } else {
                "The clipboard is busy. Please try again.".into()
            };
            ui(|u| u.messages.setup = m);
            update_live();
        }
        Id::Finish => {
            app::with(|a| {
                a.engine.config.onboarded = true;
                let on = a.engine.config.autostart;
                apply_autostart(a, on);
                a.config_changed();
            });
            show_page(Page::Activity);
        }
        Id::RunChecks => {
            busy("Checking...");
            app::run_diagnostics();
        }
        Id::Simulate => set_report(sim::report()),
        Id::ShowLog => {
            let t = app::with(|a| a.log.read()).unwrap_or_default();
            set_report(if t.is_empty() { "The log is empty.".into() } else { t });
        }
        Id::ClearLog => {
            app::with(|a| a.log.clear());
            set_report("The log is empty.".into());
        }
        Id::Export => export(owner),
        Id::CheckUpdate => check_update(owner),
        _ => {
            app::with(|a| {
                let Some(f) = flag(&mut a.engine.config, id) else { return };
                *f = checked;
                match id {
                    Id::Hotkey => a.apply_hotkey(),
                    Id::Autostart if a.engine.config.onboarded => apply_autostart(a, checked),
                    Id::ClaudeOn => a.check_health(),
                    _ => {}
                }
                if checked && matches!(id, Id::ClaudeOn | Id::Desktop | Id::Terminal) {
                    a.engine.request_query();
                }
                a.config_changed();
            });
        }
    }
}

fn apply_autostart(a: &mut App, on: bool) {
    if let Err(e) = startup::set(on) {
        a.note(&format!("startup entry could not be changed: {e}"));
        a.engine.config.autostart = startup::read().is_some();
    }
}

fn busy(text: &str) {
    set_report(text.into());
    ui(|u| u.busy = true);
}

fn check_update(owner: HWND) {
    let Some(repo) = update::REPOSITORY else {
        ui(|u| u.messages.update = "This build has no release page configured.".into());
        update_live();
        return;
    };
    ui(|u| u.messages.update = "Checking...".into());
    update_live();
    let h = owner as isize;
    std::thread::spawn(move || {
        let found = http::get("api.github.com", &format!("/repos/{repo}/releases/latest"))
            .and_then(|b| update::latest_from(&b).ok_or("the answer was not understood".into()));
        FOUND.send(h, WM_UPDATE, found);
    });
}
const WM_UPDATE: u32 = WM_APP + 51;
static FOUND: Mailbox<Result<String, String>> = Mailbox::new();

fn update_found(owner: HWND, found: Result<String, String>) {
    let newer = matches!(&found, Ok(v) if update::is_newer(v, update::version()));
    let text = match &found {
        Ok(v) if newer => format!("Version {} is available.", v.trim_start_matches('v')),
        Ok(_) => "You have the latest version.".into(),
        Err(e) => format!("Could not check: {e}."),
    };
    ui(|u| u.messages.update = text);
    update_live();
    if let (true, Some(repo)) = (newer, update::REPOSITORY) {
        let (t, c) = (wide("A newer version is available. Open the download page?"), wide("Awake"));
        let yes = unsafe { MessageBoxW(owner, t.as_ptr(), c.as_ptr(), MB_YESNO | MB_ICONINFORMATION) };
        if yes == IDYES {
            open_url(&format!("https://github.com/{repo}/releases/latest"));
        }
    }
}

fn export(owner: HWND) {
    let Some((details, report)) = ui(|u| (u.details, u.messages.report.clone())) else { return };
    let Some(log_text) = app::with(|a| a.log.read()) else { return };
    let mut text = format!("{report}\r\n\r\n---- log ----\r\n{log_text}");
    if !details {
        text = log::redact(&text, &std::env::var("USERNAME").unwrap_or_default());
    }
    let mut file = [0u16; 1024];
    copy_wide(&mut file, "awake-report.txt");
    let (filter, ext) = (wide("Text file|*.txt|").map_bar(), wide("txt"));
    let mut o: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    o.hwndOwner = owner;
    o.lpstrFilter = filter.as_ptr();
    o.lpstrFile = file.as_mut_ptr();
    o.nMaxFile = file.len() as u32;
    o.lpstrDefExt = ext.as_ptr();
    o.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetSaveFileNameW(&mut o) } != 0 {
        let done = std::fs::write(from_wide(&file), text);
        if let Err(e) = done {
            let (t, c) = (wide(&format!("The report could not be saved: {e}")), wide("Awake"));
            unsafe { MessageBoxW(owner, t.as_ptr(), c.as_ptr(), MB_ICONWARNING) };
        }
    }
}

trait MapBar {
    fn map_bar(self) -> Self;
}
impl MapBar for Vec<u16> {
    /// File dialog filters separate their parts with zeros.
    fn map_bar(self) -> Self {
        self.into_iter().map(|c| if c == b'|' as u16 { 0 } else { c }).collect()
    }
}

fn copy_text(owner: HWND, text: &str) -> bool {
    let t = wide(&text.replace('\n', "\r\n"));
    unsafe {
        if OpenClipboard(owner) == 0 {
            return false;
        }
        EmptyClipboard();
        let g = GlobalAlloc(GMEM_MOVEABLE, t.len() * 2);
        let p = if g.is_null() { null_mut() } else { GlobalLock(g) };
        let mut ok = false;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(t.as_ptr(), p.cast(), t.len());
            GlobalUnlock(g);
            // On success the clipboard owns the memory.
            ok = !SetClipboardData(CF_UNICODETEXT as u32, g).is_null();
        }
        if !ok && !g.is_null() {
            GlobalFree(g);
        }
        CloseClipboard();
        ok
    }
}

// ---- painting --------------------------------------------------------------

/// Draws a standard button as a switch, a push button or a page tab.
unsafe fn draw_button(d: &NMCUSTOMDRAW) -> LRESULT {
    if d.dwDrawStage != CDDS_PREPAINT {
        return CDRF_DODEFAULT as LRESULT;
    }
    let Some((p, fonts, dpi, in_panel)) =
        ui(|u| (u.pal, u.fonts, u.dpi, unsafe { GetParent(d.hdr.hwndFrom) } == u.panel))
    else {
        return CDRF_DODEFAULT as LRESULT;
    };
    unsafe {
        let px = |v: i32| v * dpi as i32 / 96;
        let (dc, h, r) = (d.hdc, d.hdr.hwndFrom, d.rc);
        let state = d.uItemState;
        let hot = state & (CDIS_HOT | CDIS_SELECTED) != 0;
        let on = SendMessageW(h, BM_GETCHECK, 0, 0) == 1;
        let kind = GetWindowLongW(h, GWL_STYLE) & BS_TYPEMASK;
        let base = if in_panel { p.bg } else { p.nav };
        theme::fill(dc, &r, base);
        SetBkMode(dc, TRANSPARENT as i32);
        let text = text_of(h);
        let draw = |s: &str, mut r: RECT, font: HFONT, color: u32, flags: u32| {
            let old = SelectObject(dc, font);
            SetTextColor(dc, color);
            let s = wide(s);
            DrawTextW(dc, s.as_ptr(), -1, &mut r, flags | DT_END_ELLIPSIS);
            SelectObject(dc, old);
        };
        let line = DT_SINGLELINE | DT_VCENTER;
        if kind == BS_AUTOCHECKBOX {
            if hot {
                theme::fill_round(dc, &r, px(4) as f32, p.field);
            }
            let (label, desc) = text.split_once('\n').unwrap_or((&text, ""));
            let tr = RECT { left: r.left + px(6), right: r.right - px(56), ..r };
            if desc.is_empty() {
                draw(label, tr, fonts[0], p.text, line);
            } else {
                draw(label, RECT { top: r.top + px(5), ..tr }, fonts[0], p.text, DT_SINGLELINE);
                draw(desc, RECT { top: r.top + px(25), ..tr }, fonts[1], p.subtle, DT_SINGLELINE);
            }
            let (w, hh) = (px(40), px(20));
            let top = (r.top + r.bottom - hh) / 2;
            let track = RECT { left: r.right - w - px(6), top, right: r.right - px(6), bottom: top + hh };
            theme::fill_round(dc, &track, hh as f32, if on { p.accent } else { p.subtle });
            if !on {
                let i = px(1).max(1);
                let inner = RECT {
                    left: track.left + i,
                    top: top + i,
                    right: track.right - i,
                    bottom: track.bottom - i,
                };
                theme::fill_round(dc, &inner, hh as f32, base);
            }
            let k = px(12);
            let kx = if on { track.right - k - px(4) } else { track.left + px(4) };
            let ky = top + (hh - k) / 2;
            let knob = RECT { left: kx, top: ky, right: kx + k, bottom: ky + k };
            theme::fill_round(dc, &knob, k as f32, if on { p.on_accent } else { p.subtle });
        } else if kind == BS_AUTORADIOBUTTON {
            if on || hot {
                theme::fill_round(dc, &r, px(5) as f32, if on { p.button } else { p.hot });
            }
            if on {
                let bar = RECT {
                    left: r.left,
                    top: r.top + px(10),
                    right: r.left + px(3),
                    bottom: r.bottom - px(10),
                };
                theme::fill_round(dc, &bar, px(2) as f32, p.accent);
            }
            draw(&text, RECT { left: r.left + px(14), ..r }, fonts[0], p.text, line);
        } else {
            theme::fill_round(dc, &r, px(5) as f32, if hot { p.hot } else { p.button });
            if p.contrast {
                FrameRect(dc, &r, GetSysColorBrush(COLOR_WINDOWTEXT));
            }
            draw(&text, r, fonts[0], p.text, line | DT_CENTER);
        }
        let cues = SendMessageW(h, WM_QUERYUISTATE, 0, 0) as u32 & UISF_HIDEFOCUS == 0;
        if state & CDIS_FOCUS != 0 && cues {
            if in_panel {
                PostMessageW(GetParent(h), WM_REVEAL, 0, h as isize);
            }
            let f = RECT { left: r.left + 1, top: r.top + 1, right: r.right - 1, bottom: r.bottom - 1 };
            let b = CreateSolidBrush(p.text);
            FrameRect(dc, &f, b);
            DeleteObject(b);
        }
    }
    CDRF_SKIPDEFAULT as LRESULT
}

unsafe fn erase(hwnd: HWND, dc: HDC, nav: bool) -> LRESULT {
    if let Some(b) = ui(|u| u.brushes[nav as usize]) {
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            FillRect(dc, &r, b);
        }
    }
    1
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return erase(hwnd, w as HDC, false),
            WM_REVEAL => {
                if GetFocus() == l as HWND {
                    reveal(hwnd, l as HWND);
                }
                return 0;
            }
            WM_NOTIFY if (*(l as *const NMHDR)).code == NM_CUSTOMDRAW => {
                return draw_button(&*(l as *const NMCUSTOMDRAW));
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                let small = GetDlgCtrlID(l as HWND) == 1;
                let edit = msg == WM_CTLCOLOREDIT || GetDlgCtrlID(l as HWND) == Id::Report as i32;
                if let Some((p, b)) = ui(|u| (u.pal, u.brushes)) {
                    SetTextColor(w as HDC, if small { p.subtle } else { p.text });
                    SetBkColor(w as HDC, if edit { p.field } else { p.bg });
                    return b[if edit { 2 } else { 0 }] as LRESULT;
                }
            }
            WM_COMMAND => {
                let (code, h) = ((w >> 16) as u32, l as HWND);
                if let Some(id) = id_from(w & 0xFFFF) {
                    // Edit and button notifications share numbers.
                    let edit = (Id::Presets as u16..=Id::Report as u16).contains(&(id as u16));
                    match code {
                        BN_CLICKED if !edit && !h.is_null() => clicked(id, h),
                        EN_KILLFOCUS if edit => commit_fields(),
                        EN_SETFOCUS if edit => reveal(hwnd, h),
                        _ => {}
                    }
                }
                return 0;
            }
            WM_VSCROLL => {
                let mut si: SCROLLINFO = std::mem::zeroed();
                si.cbSize = size_of::<SCROLLINFO>() as u32;
                si.fMask = SIF_ALL;
                GetScrollInfo(hwnd, SB_VERT, &mut si);
                let y = match (w & 0xFFFF) as i32 {
                    SB_LINEUP => si.nPos - 40,
                    SB_LINEDOWN => si.nPos + 40,
                    SB_PAGEUP => si.nPos - si.nPage as i32,
                    SB_PAGEDOWN => si.nPos + si.nPage as i32,
                    SB_THUMBTRACK | SB_THUMBPOSITION => si.nTrackPos,
                    _ => si.nPos,
                };
                scroll_to(hwnd, y);
                return 0;
            }
            WM_MOUSEWHEEL => {
                let pos = ui(|u| u.scroll).unwrap_or(0);
                scroll_to(hwnd, pos - (w >> 16) as i16 as i32 * 80 / 120);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return erase(hwnd, w as HDC, true),
            WM_NOTIFY if (*(l as *const NMHDR)).code == NM_CUSTOMDRAW => {
                return draw_button(&*(l as *const NMCUSTOMDRAW));
            }
            WM_COMMAND => {
                let (id, code) = (w & 0xFFFF, (w >> 16) as u32);
                match id {
                    1..=4 if code == BN_CLICKED && !(l as HWND).is_null() => {
                        // Arrow keys also land here; do not rebuild for nothing.
                        if ui(|u| u.page) != Some(NAV[id - 1].0) {
                            show_page(NAV[id - 1].0);
                        }
                    }
                    // Enter inside a field.
                    1 if (l as HWND).is_null() => commit_fields(),
                    // Escape.
                    2 if (l as HWND).is_null() => close(),
                    _ => {}
                }
            }
            WM_SIZE if w as u32 != SIZE_MINIMIZED => layout(),
            WM_GETMINMAXINFO => {
                let dpi = GetDpiForWindow(hwnd) as i32;
                let m = &mut *(l as *mut MINMAXINFO);
                m.ptMinTrackSize = POINT { x: 600 * dpi / 96, y: 420 * dpi / 96 };
            }
            WM_DPICHANGED => {
                let r = &*(l as *const RECT);
                let page = ui(|u| {
                    u.dpi = w as u32 & 0xFFFF;
                    u.page
                });
                restyle();
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if let Some(p) = page {
                    show_page(p);
                }
            }
            WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
                let same = ui(|u| {
                    let p = theme::palette();
                    (p.dark, p.contrast, p.accent) == (u.pal.dark, u.pal.contrast, u.pal.accent)
                });
                if same == Some(false) {
                    restyle();
                    if let Some(p) = ui(|u| u.page) {
                        show_page(p);
                    }
                }
            }
            WM_LIVE => {
                load_toggles();
                update_live();
            }
            // Countdown texts. Runs only while the window exists and is visible.
            WM_TIMER => {
                if IsIconic(hwnd) == 0 {
                    update_live();
                }
            }
            WM_UPDATE => {
                if let Some(found) = FOUND.take().pop() {
                    update_found(hwnd, found);
                }
            }
            WM_CLOSE => close(),
            WM_DESTROY => {
                KillTimer(hwnd, TIMER);
                UI.with(|u| {
                    if let Some(mut u) = u.borrow_mut().take() {
                        free_style(&mut u);
                    }
                });
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        0
    }
}

/// Toggles can change from the tray menu while the window is open.
fn load_toggles() {
    let Some((mut cfg, paused)) = app::with(|a| (a.engine.config.clone(), a.engine.paused())) else {
        return;
    };
    for (h, id) in ui(|u| controls(u)).unwrap_or_default() {
        let on = if id == Id::Paused { Some(paused) } else { flag(&mut cfg, id).map(|b| *b) };
        if let Some(on) = on {
            unsafe {
                if (SendMessageW(h, BM_GETCHECK, 0, 0) == 1) != on {
                    SendMessageW(h, BM_SETCHECK, on as usize, 0);
                }
            }
        }
    }
}
