//! Diagnostics: named checks with a plain result and, if needed, a remedy.

use super::app::App;
use super::*;
use super::{claude, power, process, startup};
use crate::engine::{Activity, Hold, short_id};
use crate::hooks::MIN_CLAUDE_VERSION;
use crate::{hooks, update};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// A copy of what the checks need, so they can run off the main thread.
pub struct Facts {
    dirs: Vec<PathBuf>,
    query_dirs: Vec<Option<String>>,
    cli: Option<String>,
    pipe_ok: bool,
    seen: [u32; 3],
    last_event: Option<String>,
    last_query: Option<Result<usize, String>>,
    sessions: Vec<String>,
    hotkey_error: Option<String>,
    autostart: bool,
    data: PathBuf,
    enabled: [bool; 3],
    hold: String,
}

impl Facts {
    pub fn collect(a: &App) -> Self {
        let c = &a.engine.config.claude;
        Facts {
            dirs: claude::all_dirs(&c.config_dirs),
            query_dirs: a.query_dirs(),
            cli: a.cli.clone(),
            pipe_ok: a.pipe_ok,
            seen: a.seen,
            last_event: a
                .last_event
                .map(|(t, k)| format!("{k:?}, {} ago", crate::engine::format_left(now().saturating_sub(t)))),
            last_query: a.last_query.clone(),
            sessions: a
                .engine
                .sessions()
                .map(|s| {
                    let holds = if a.engine.holds(s) { "holds" } else { "does not hold" };
                    format!("{} {:?}: {}, {holds}", short_id(&s.id), s.surface, s.detail())
                })
                .collect(),
            hotkey_error: a.hotkey_error.clone(),
            autostart: a.engine.config.autostart,
            data: a.data.clone(),
            enabled: [c.enabled, c.desktop, c.terminal],
            hold: format!(
                "{}; {} thread(s) working",
                match a.engine.hold() {
                    Hold { display: true, .. } => "PC and display",
                    Hold { system: true, .. } => "PC only",
                    _ => "nothing",
                },
                a.engine.sessions().filter(|s| s.activity() == Activity::Working).count()
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Ok,
    Info,
    Warn,
    Fail,
}

pub fn report(f: &Facts) -> String {
    let mut rows: Vec<(Mark, &str, String)> = Vec::new();
    let mut add = |m, name, text: String| rows.push((m, name, text));

    for d in &f.dirs {
        let place = d.display();
        match claude::status(d) {
            Err(e) => add(Mark::Fail, "Claude hooks", format!("{e} {place}")),
            Ok(s) if s.all_disabled => {
                add(Mark::Fail, "Claude hooks", format!("disableAllHooks is on in {place}"))
            }
            Ok(s) if s.healthy() => {
                add(Mark::Ok, "Claude hooks", format!("all {} installed in {place}", s.installed))
            }
            Ok(s) if s.absent() => add(
                Mark::Warn,
                "Claude hooks",
                format!("not installed in {place}. Use Set up on the Claude page."),
            ),
            Ok(s) => add(
                Mark::Fail,
                "Claude hooks",
                format!(
                    "missing: {:?}, outdated: {:?}. Use Set up on the Claude page. {place}",
                    s.missing, s.outdated
                ),
            ),
        }
    }
    if let Some(m) = claude::managed_block() {
        add(Mark::Fail, "Claude policy", m.into());
    }

    match (f.pipe_ok, ping()) {
        (false, _) => add(Mark::Fail, "Event channel", "not open. Restart Awake.".into()),
        (true, Ok(ms)) => add(Mark::Ok, "Event channel", format!("test event delivered in {ms} ms")),
        (true, Err(e)) => add(Mark::Fail, "Event channel", format!("test event was not delivered: {e}")),
    }

    match f.cli.clone().or_else(process::find_running_cli) {
        None => add(
            Mark::Info,
            "Claude Code",
            "no running session found, so its state could not be queried".into(),
        ),
        Some(exe) => {
            let v = process::run_cli(&exe, &["--version"], None)
                .map(|b| String::from_utf8_lossy(&b).trim().to_string());
            let v = v.unwrap_or_else(|e| format!("unknown ({e})"));
            let number = v.split_whitespace().next().unwrap_or("");
            let old = update::is_newer(MIN_CLAUDE_VERSION, number);
            add(
                if old { Mark::Warn } else { Mark::Ok },
                "Claude Code",
                if old {
                    format!("version {number} is older than {MIN_CLAUDE_VERSION}; some events are missing")
                } else {
                    format!("version {v}")
                },
            );
            for d in &f.query_dirs {
                let place = d.as_ref().map_or("default folder".into(), String::clone);
                match process::query(&exe, d.as_deref()) {
                    Ok(l) => add(Mark::Ok, "State query", format!("{} live session(s) in {place}", l.len())),
                    Err(e) => add(
                        Mark::Warn,
                        "State query",
                        format!("{e} ({place}). Awake falls back to its timeouts."),
                    ),
                }
            }
        }
    }
    if let Some(Err(e)) = &f.last_query {
        add(Mark::Info, "Last state query", e.clone());
    }

    let [enabled, desktop, terminal] = f.enabled;
    add(Mark::Info, "Automation", format!("enabled {enabled}, Desktop {desktop}, terminal {terminal}"));
    let [d, t, u] = f.seen;
    add(
        if d + t + u > 0 { Mark::Ok } else { Mark::Info },
        "Events since start",
        format!(
            "Desktop {d}, terminal {t}, unknown {u}. Last: {}",
            f.last_event.as_deref().unwrap_or("none")
        ),
    );
    add(Mark::Info, "Holding now", f.hold.clone());
    for s in &f.sessions {
        add(Mark::Info, "Session", s.clone());
    }

    if power::modern_standby() {
        add(Mark::Info, "Power", "Modern Standby PC. On battery, Windows itself ends keep-awake requests 5 minutes after the sleep timeout.".into());
    }
    match (f.autostart, startup::read()) {
        (true, None) => add(
            Mark::Warn,
            "Startup",
            "is on, but the Windows entry is missing. Switch it off and on again.".into(),
        ),
        (true, Some(c)) if c != startup::command() => {
            add(Mark::Warn, "Startup", "points to another copy of Awake. Switch it off and on again.".into())
        }
        (true, _) if startup::disabled_in_task_manager() => {
            add(Mark::Warn, "Startup", "was turned off in Task Manager.".into())
        }
        (on, _) => add(Mark::Ok, "Startup", if on { "registered" } else { "off" }.into()),
    }
    if let Some(e) = &f.hotkey_error {
        add(Mark::Warn, "Shortcut", e.clone());
    }
    let ok = writable(&f.data);
    add(if ok { Mark::Ok } else { Mark::Fail }, "Data folder", f.data.display().to_string());

    let bad = rows.iter().filter(|r| r.0 == Mark::Fail).count();
    let warn = rows.iter().filter(|r| r.0 == Mark::Warn).count();
    let mut out = format!(
        "Awake {} ({}), {}\r\n{bad} problem(s), {warn} warning(s)\r\n\r\n",
        update::version(),
        std::env::consts::ARCH,
        timestamp()
    );
    for (m, name, text) in rows {
        let tag = match m {
            Mark::Ok => "ok  ",
            Mark::Info => "info",
            Mark::Warn => "WARN",
            Mark::Fail => "FAIL",
        };
        out += &format!("{tag}  {name}: {text}\r\n");
    }
    out
}

/// Starts the real hook command the way Claude Code does, end to end.
pub fn ping() -> Result<u64, String> {
    let start = now();
    let mut child = Command::new(exe_path())
        .arg(hooks::HOOK_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("AWAKE_HOOK_STRICT", "1")
        .env_remove("CLAUDE_CODE_REMOTE")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(br#"{"hook_event_name":"AwakePing","session_id":"ping"}"#);
    }
    let s = child.wait().map_err(|e| e.to_string())?;
    if s.success() { Ok(now() - start) } else { Err("no acknowledgement".into()) }
}
