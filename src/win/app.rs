//! The running application: one hidden window, one message loop.
//!
//! Every input becomes a window message, so all state lives on one thread.
//! The only other permanent thread sleeps in the pipe server. After each
//! input [`App::refresh`] runs, and one timer is armed for the next deadline.

use super::power::PowerHold;
use super::process::{self, Watcher};
use super::tray::{Face, Tray};
use super::*;
use super::{claude, diag, pipe, power, settings, startup, theme};
use crate::config::{self, Config, Loaded, format_minutes};
use crate::engine::{Effect, Engine, Hold, Ms, Phase, QueryResult, short_id};
use crate::event::{HookEvent, Kind, Surface};
use crate::log::Log;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::RegisterPowerSettingNotification;
use windows_sys::Win32::System::Recovery::RegisterApplicationRestart;
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::SystemServices::GUID_ACDC_POWER_SOURCE;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::NIN_SELECT;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_HOOK: u32 = WM_APP + 2;
const WM_EXITED: u32 = WM_APP + 3;
const WM_QUERIED: u32 = WM_APP + 4;
const WM_PIPE_DOWN: u32 = WM_APP + 5;
pub const WM_REPORT: u32 = WM_APP + 6;
pub const WM_SHOW: u32 = WM_APP + 7;
const WM_QUIT_APP: u32 = WM_APP + 8;
/// The header defines it as `NIN_SELECT | NINF_KEY`.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const TIMER: usize = 1;
const HOTKEY: i32 = 1;

static EVENTS: Mailbox<HookEvent> = Mailbox::new();
static QUERIED: Mailbox<(Ms, Option<String>, Vec<QueryResult>)> = Mailbox::new();
static REPORTS: Mailbox<String> = Mailbox::new();

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

pub struct App {
    pub hwnd: HWND,
    pub engine: Engine,
    pub log: Log,
    pub data: PathBuf,
    pub alert: Option<String>,
    pub hotkey_error: Option<String>,
    pub cli: Option<String>,
    pub last_query: Option<Result<usize, String>>,
    pub last_event: Option<(Ms, Kind)>,
    pub seen: [u32; 3],
    pub pipe_ok: bool,
    power: Option<PowerHold>,
    watcher: Watcher,
    tray: Tray,
    tray_click: Ms,
    tip_time: Ms,
    logged: (Hold, &'static str, bool),
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app state. Returns `None` if it is already in use, which
/// can only happen for messages Windows sends in the middle of our own call.
/// `f` must not open menus or dialogs.
pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

fn class() -> Vec<u16> {
    wide(&format!("AwakeMain{}", instance()))
}

/// Tells a running Awake to do something. False if none is running.
fn signal(msg: u32) -> bool {
    unsafe {
        let h = FindWindowW(class().as_ptr(), std::ptr::null());
        !h.is_null() && PostMessageW(h, msg, 0, 0) != 0
    }
}

/// Used by the setup program. Waits until the process has ended, because only
/// then can its file be replaced.
pub fn quit_running() {
    unsafe {
        let h = FindWindowW(class().as_ptr(), std::ptr::null());
        let mut pid = 0;
        if h.is_null() || GetWindowThreadProcessId(h, &mut pid) == 0 {
            return;
        }
        let process = Handle(OpenProcess(PROCESS_SYNCHRONIZE, 0, pid));
        if PostMessageW(h, WM_QUIT_APP, 0, 0) != 0 && !process.0.is_null() {
            WaitForSingleObject(process.0, 5000);
        }
    }
}

pub fn run(autostart: bool) {
    let mutex = wide(&format!("Local\\Awake{}", instance()));
    let _mutex = Handle(unsafe { CreateMutexW(std::ptr::null(), 0, mutex.as_ptr()) });
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if !autostart {
            signal(WM_SHOW);
        }
        return;
    }
    let data = data_dir();
    let _ = std::fs::create_dir_all(&data);
    let mut log = Log::open(data.join("awake.log"));
    let stamp = timestamp();
    log.line(&stamp, &format!("start version {}", crate::update::version()));
    panic_log(data.join("awake.log"));

    let mut cfg = match config::load(&data.join("config.json")) {
        Loaded::Ok(c) => c,
        Loaded::Missing => Config::default(),
        Loaded::Reset(why) => {
            log.line(&stamp, &format!("settings were unreadable ({why}), using defaults"));
            Config::default()
        }
    };
    // Setup registers the startup entry itself.
    if !cfg.onboarded && is_installed() {
        cfg.autostart = startup::read().is_some();
    }

    theme::follow_dark_menus();
    unsafe {
        let name = wide("TaskbarCreated");
        TASKBAR_CREATED.store(RegisterWindowMessageW(name.as_ptr()), Ordering::Relaxed);
        let class = class();
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = GetModuleHandleW(std::ptr::null());
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        // A normal hidden window: message-only ones miss system broadcasts.
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            wc.hInstance,
            null(),
        );
        if hwnd.is_null() {
            log.line(&stamp, "could not create the main window");
            return;
        }
        WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        RegisterPowerSettingNotification(hwnd, &GUID_ACDC_POWER_SOURCE, DEVICE_NOTIFY_WINDOW_HANDLE);
        // After a crash Windows starts us again, quietly.
        let args = wide("--autostart");
        RegisterApplicationRestart(args.as_ptr(), 0);

        let power = PowerHold::new();
        let mut app = App {
            hwnd,
            engine: Engine::new(cfg),
            alert: None,
            hotkey_error: None,
            cli: None,
            last_query: None,
            last_event: None,
            seen: [0; 3],
            pipe_ok: false,
            watcher: Watcher::default(),
            tray: Tray::new(hwnd, WM_TRAY),
            tray_click: 0,
            tip_time: 0,
            logged: (Hold::default(), "", false),
            data,
            log,
            power: None,
        };
        match power {
            Ok(p) => app.power = Some(p),
            Err(e) => app.note(&format!("power requests are unavailable: {e}")),
        }
        app.engine.host.on_ac = power::on_ac();
        app.start_pipe();
        app.apply_hotkey();
        app.check_health();
        app.engine.request_query();
        let onboard = !app.engine.config.onboarded;
        app.refresh();
        APP.with(|a| *a.borrow_mut() = Some(app));
        if onboard || !autostart {
            settings::open(None);
        }

        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if !settings::is_dialog_message(&m) {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}

/// Panics end the process (Windows then restarts it). Leave a trace first,
/// with the place only, because a message could contain data.
fn panic_log(path: PathBuf) {
    std::panic::set_hook(Box::new(move |info| {
        let at = info.location().map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
        Log::open(path.clone()).line(&timestamp(), &format!("internal error at {at}"));
    }));
}

impl App {
    pub fn note(&mut self, text: &str) {
        self.log.line(&timestamp(), text);
    }

    /// Call after every change. Acts on effects and re-arms the timer.
    pub fn refresh(&mut self) {
        let now = now();
        for e in self.engine.poll(now) {
            match e {
                Effect::Query => self.start_query(now),
                Effect::ManualExpired => self.note("manual timer ended"),
                Effect::Watch(pid) => {
                    if let Some(p) = process::image_path(pid)
                        && crate::agents::is_cli_path(&p)
                    {
                        self.cli = Some(p);
                    }
                    if !self.watcher.watch(pid, self.hwnd, WM_EXITED) {
                        unsafe { PostMessageW(self.hwnd, WM_EXITED, pid as usize, 0) };
                    }
                }
            }
        }
        let want = self.engine.hold();
        let failed = self.power.as_mut().is_none_or(|p| p.apply(want).is_err());
        if failed && want.system {
            self.alert = Some("Windows refused the keep-awake request.".into());
        }
        let phase = match self.engine.phase() {
            Phase::Off => "off",
            Phase::Active => "active",
            Phase::Grace { .. } => "grace period",
            Phase::Verifying { .. } => "final check",
        };
        let manual = self.engine.manual().is_some();
        if self.logged != (want, phase, manual) {
            self.logged = (want, phase, manual);
            let m = if manual { "on" } else { "off" };
            self.note(&format!(
                "hold system={} display={} manual={m} claude={phase}",
                want.system, want.display
            ));
        }
        unsafe {
            match self.engine.next_deadline() {
                Some(d) => {
                    let ms = d.saturating_sub(now).clamp(1, i32::MAX as u64) as u32;
                    SetTimer(self.hwnd, TIMER, ms, None);
                }
                None => {
                    KillTimer(self.hwnd, TIMER);
                }
            }
        }
        self.update_tray();
        settings::changed();
    }

    fn update_tray(&mut self) {
        let hold = self.engine.hold();
        let mut lines = vec![match (hold.system, hold.display) {
            (false, _) => "Awake: off".to_string(),
            (true, false) => "Awake: keeping the PC on".into(),
            (true, true) => "Awake: keeping PC and display on".into(),
        }];
        lines.extend(self.engine.reasons(now()));
        if self.engine.paused() {
            lines.push("Claude automation paused".into());
        }
        if self.alert.is_some() {
            lines.push("Needs attention: open Settings".into());
        }
        let face = Face { awake: hold.system, alert: self.alert.is_some() };
        self.tray.update(face, &lines.join("\n"));
        self.tip_time = now();
    }

    fn start_pipe(&mut self) {
        let hwnd = self.hwnd as isize;
        match pipe::Server::new() {
            Err(e) => {
                self.pipe_ok = false;
                self.note(&format!("hook channel failed: {e}"));
                self.alert = Some("The channel for Claude events could not be opened.".into());
            }
            Ok(mut server) => {
                self.pipe_ok = true;
                std::thread::spawn(move || {
                    let mut failures = 0;
                    loop {
                        match server.receive() {
                            Ok(Ok(ev)) => {
                                failures = 0;
                                EVENTS.send(hwnd, WM_HOOK, ev);
                            }
                            Ok(Err(_)) => {}
                            Err(_) if failures < 5 => {
                                failures += 1;
                                std::thread::sleep(std::time::Duration::from_millis(200 * failures));
                            }
                            Err(_) => {
                                unsafe { PostMessageW(hwnd as HWND, WM_PIPE_DOWN, 0, 0) };
                                return;
                            }
                        }
                    }
                });
            }
        }
    }

    /// The default directory, extra ones from settings, and any seen in use.
    pub fn query_dirs(&self) -> Vec<Option<String>> {
        let mut v = vec![None];
        let env = std::env::var("CLAUDE_CONFIG_DIR").ok();
        let used = self.engine.sessions().filter_map(|s| s.config_dir.clone());
        for d in self.engine.config.claude.config_dirs.iter().cloned().chain(env).chain(used) {
            if v.len() < 9 && !v.contains(&Some(d.clone())) {
                v.push(Some(d));
            }
        }
        v
    }

    fn start_query(&mut self, asked: Ms) {
        let (hwnd, dirs) = (self.hwnd as isize, self.query_dirs());
        let known = self.cli.clone();
        let tracking = self.engine.sessions().next().is_some();
        std::thread::spawn(move || {
            let exe = known.filter(|p| std::path::Path::new(p).exists()).or_else(process::find_running_cli);
            let results: Vec<QueryResult> = dirs
                .into_iter()
                .map(|dir| QueryResult {
                    sessions: match &exe {
                        Some(e) => process::query(e, dir.as_deref()),
                        None if tracking => Err("Claude Code was not found".into()),
                        None => Ok(vec![]),
                    },
                    config_dir: dir,
                })
                .collect();
            QUERIED.send(hwnd, WM_QUERIED, (asked, exe, results));
        });
    }

    fn on_queried(&mut self, asked: Ms, exe: Option<String>, results: Vec<QueryResult>) {
        self.cli = exe.or(self.cli.take());
        let mut total = Ok(0);
        for r in &results {
            match (&r.sessions, &mut total) {
                (Ok(l), Ok(n)) => *n += l.len(),
                (Err(e), _) => total = Err(e.clone()),
                _ => {}
            }
        }
        if let Err(e) = &total {
            let e = e.clone();
            self.note(&format!("state query failed: {e}"));
        }
        self.last_query = Some(total);
        self.engine.on_query(results, asked, now());
    }

    fn on_hook(&mut self, ev: HookEvent) {
        if ev.kind == Kind::Ping {
            return;
        }
        let i = match ev.surface {
            Surface::Desktop => 0,
            Surface::Terminal => 1,
            Surface::Unknown => 2,
        };
        self.seen[i] = self.seen[i].saturating_add(1);
        self.last_event = Some((now(), ev.kind));
        // Tool batches are frequent and say little; leave them out of the log.
        if ev.kind != Kind::ToolBatch {
            self.note(&format!("{} {:?} {:?}", short_id(&ev.sid), ev.surface, ev.kind));
        }
        self.engine.on_event(&ev, now());
    }

    /// Cheap startup check. It reads one small file per directory.
    pub fn check_health(&mut self) {
        let c = &self.engine.config.claude;
        self.alert = None;
        if !self.pipe_ok {
            self.alert = Some("The channel for Claude events is closed.".into());
        }
        if !c.enabled || !c.hooks_expected {
            return;
        }
        for dir in claude::all_dirs(&c.config_dirs) {
            let problem = match claude::status(&dir) {
                Err(e) => Some(e),
                Ok(s) if s.all_disabled => Some("Hooks are turned off in Claude Code.".into()),
                Ok(s) if s.absent() => Some("Awake's hooks are missing from Claude Code.".into()),
                Ok(s) if !s.healthy() => Some("Awake's hooks in Claude Code need an update.".into()),
                Ok(_) => None,
            };
            if let Some(p) = problem {
                self.note(&format!("health check: {p}"));
                self.alert = Some(p);
            }
        }
    }

    pub fn apply_hotkey(&mut self) {
        unsafe { UnregisterHotKey(self.hwnd, HOTKEY) };
        self.hotkey_error = None;
        let c = &self.engine.config;
        if !c.hotkey_enabled {
            return;
        }
        if let Some((mods, key)) = config::parse_hotkey(&c.hotkey)
            && unsafe { RegisterHotKey(self.hwnd, HOTKEY, mods | MOD_NOREPEAT, key) } == 0
        {
            let e = format!("{} is already used by another program.", c.hotkey);
            self.note("shortcut could not be registered");
            self.hotkey_error = Some(e);
        }
    }

    /// Saves preferences and applies them.
    pub fn config_changed(&mut self) {
        self.engine.config.normalize();
        if let Err(e) = config::save(&self.data.join("config.json"), &self.engine.config) {
            self.note(&format!("settings could not be saved: {e}"));
            self.alert = Some("Settings could not be saved.".into());
        }
        self.refresh();
    }

    pub fn toggle_manual(&mut self) {
        if self.engine.manual().is_some() {
            self.engine.clear_manual();
        } else {
            self.engine.set_manual(None, now());
        }
        self.refresh();
    }

    pub fn start_manual(&mut self, minutes: Option<u32>) {
        self.engine.set_manual(minutes, now());
        self.refresh();
    }
}

// ---- menu -----------------------------------------------------------------

const CMD_TOGGLE: usize = 1;
const CMD_PC: usize = 2;
const CMD_DISPLAY: usize = 3;
const CMD_FOREVER: usize = 4;
const CMD_CUSTOM: usize = 5;
const CMD_PAUSE: usize = 6;
const CMD_REPAIR: usize = 7;
const CMD_SETTINGS: usize = 8;
const CMD_EXIT: usize = 9;
const CMD_PRESET: usize = 100;

fn show_menu(hwnd: HWND, x: i32, y: i32) {
    let add = |m: HMENU, flags: u32, id: usize, text: &str| {
        let t = wide(text);
        unsafe { AppendMenuW(m, MF_STRING | flags, id, t.as_ptr()) };
    };
    let check = |on: bool| if on { MF_CHECKED } else { 0 };
    let Some((menu, presets)) = with(|a| unsafe {
        let c = &a.engine.config;
        let manual = a.engine.manual();
        let (menu, time, mode) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu());
        for (i, m) in c.manual.presets.iter().enumerate() {
            add(time, 0, CMD_PRESET + i, &format_minutes(*m));
        }
        AppendMenuW(time, MF_SEPARATOR, 0, null());
        add(time, 0, CMD_FOREVER, "Until I turn it off");
        add(time, 0, CMD_CUSTOM, "Custom...");
        add(mode, 0, CMD_PC, "Computer only");
        add(mode, 0, CMD_DISPLAY, "Computer and display");
        let picked = if c.manual.display { CMD_DISPLAY } else { CMD_PC };
        CheckMenuRadioItem(mode, CMD_PC as u32, CMD_DISPLAY as u32, picked as u32, MF_BYCOMMAND);

        add(menu, check(manual.is_some()), CMD_TOGGLE, "Manual Awake");
        add(menu, MF_POPUP, time as usize, "Keep on for");
        add(menu, MF_POPUP, mode as usize, "Manual mode");
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let status = if !c.claude.enabled {
            "Claude: automation is off".into()
        } else if a.engine.paused() {
            "Claude: paused".into()
        } else {
            a.engine
                .reasons(now())
                .into_iter()
                .find(|r| r.starts_with("Claude"))
                .unwrap_or_else(|| "Claude: idle".into())
        };
        add(menu, MF_GRAYED, 0, &status);
        if c.claude.enabled {
            add(menu, check(a.engine.paused()), CMD_PAUSE, "Pause Claude automation");
        }
        if a.alert.is_some() {
            add(menu, 0, CMD_REPAIR, "Fix a problem...");
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        add(menu, 0, CMD_SETTINGS, "Settings...");
        add(menu, 0, CMD_EXIT, "Exit");
        (menu, c.manual.presets.clone())
    }) else {
        return;
    };
    let cmd = unsafe {
        // Without this the menu would not close on an outside click.
        SetForegroundWindow(hwnd);
        let align = GetSystemMetrics(SM_MENUDROPALIGNMENT);
        let flags = TPM_RETURNCMD
            | TPM_NONOTIFY
            | TPM_BOTTOMALIGN
            | if align != 0 { TPM_RIGHTALIGN } else { TPM_LEFTALIGN };
        let cmd = TrackPopupMenuEx(menu, flags, x, y, hwnd, null()) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd
    };
    match cmd {
        CMD_TOGGLE => drop(with(App::toggle_manual)),
        CMD_PC | CMD_DISPLAY => drop(with(|a| {
            a.engine.config.manual.display = cmd == CMD_DISPLAY;
            a.config_changed();
        })),
        CMD_FOREVER => drop(with(|a| a.start_manual(None))),
        CMD_CUSTOM => settings::open(Some(settings::Page::General)),
        CMD_PAUSE => drop(with(|a| {
            let p = !a.engine.paused();
            a.engine.set_paused(p);
            a.note(if p { "automation paused" } else { "automation resumed" });
            if !p {
                a.engine.request_query();
            }
            a.refresh();
        })),
        CMD_REPAIR => settings::open(Some(settings::Page::Claude)),
        CMD_SETTINGS => settings::open(None),
        CMD_EXIT => unsafe {
            DestroyWindow(hwnd);
        },
        c if c >= CMD_PRESET => {
            if let Some(m) = presets.get(c - CMD_PRESET) {
                with(|a| a.start_manual(Some(*m)));
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            with(App::refresh);
        }
        WM_HOOK => {
            with(|a| {
                for ev in EVENTS.take() {
                    a.on_hook(ev);
                }
                a.refresh();
            });
        }
        WM_EXITED => {
            with(|a| {
                a.watcher.finished(w as u32);
                a.engine.on_process_exit(w as u32, now());
                a.refresh();
            });
        }
        WM_QUERIED => {
            with(|a| {
                for (asked, exe, results) in QUERIED.take() {
                    a.on_queried(asked, exe, results);
                }
                a.refresh();
            });
        }
        WM_PIPE_DOWN => {
            with(|a| {
                a.note("hook channel stopped, opening it again");
                a.start_pipe();
                a.refresh();
            });
        }
        WM_REPORT => {
            if let Some(text) = REPORTS.take().pop() {
                settings::set_report(text);
            }
        }
        WM_TRAY => match l as u32 & 0xFFFF {
            NIN_SELECT | NIN_KEYSELECT => {
                with(|a| {
                    // A double-click must not switch on and straight off.
                    if now() - a.tray_click > 400 {
                        a.tray_click = now();
                        a.toggle_manual();
                    }
                });
            }
            WM_CONTEXTMENU => {
                show_menu(hwnd, w as i16 as i32, (w >> 16) as i16 as i32);
            }
            WM_MOUSEMOVE => {
                with(|a| {
                    if now() - a.tip_time > 1000 {
                        a.update_tray();
                    }
                });
            }
            _ => {}
        },
        WM_HOTKEY => {
            with(App::toggle_manual);
        }
        WM_POWERBROADCAST => {
            with(|a| {
                a.engine.host.on_ac = power::on_ac();
                if w as u32 == PBT_APMRESUMEAUTOMATIC {
                    a.note("resumed from sleep");
                    if let Some(p) = &mut a.power {
                        let _ = p.renew();
                    }
                    a.engine.request_query();
                }
                a.refresh();
            });
            return 1;
        }
        WM_WTSSESSION_CHANGE => {
            with(|a| {
                match w as u32 {
                    WTS_SESSION_LOCK => a.engine.host.locked = true,
                    WTS_SESSION_UNLOCK => a.engine.host.locked = false,
                    _ => return,
                }
                a.refresh();
            });
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DPICHANGED | WM_DISPLAYCHANGE => {
            with(App::update_tray);
        }
        WM_SHOW => settings::open(None),
        WM_QUIT_APP => unsafe {
            DestroyWindow(hwnd);
        },
        WM_ENDSESSION if w != 0 => {
            with(|a| a.note("Windows is shutting down"));
        }
        WM_DESTROY => {
            settings::close();
            with(|a| {
                a.note("exit");
                a.tray.remove();
                a.power = None;
            });
            unsafe { PostQuitMessage(0) };
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            with(|a| {
                a.tray.reset();
                a.update_tray();
            });
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    0
}

/// Runs work on another thread and shows the text in the report box.
pub fn background_report(f: impl FnOnce() -> String + Send + 'static) {
    let Some(hwnd) = with(|a| a.hwnd as isize) else { return };
    std::thread::spawn(move || {
        REPORTS.send(hwnd, WM_REPORT, f());
    });
}

pub fn run_diagnostics() {
    if let Some(facts) = with(|a| diag::Facts::collect(a)) {
        background_report(move || diag::report(&facts));
    }
}
