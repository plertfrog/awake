//! Tests against real Windows: pipe, power requests, hook program, processes,
//! and the settings file on disk. Nothing here touches the user's own files.
#![cfg(windows)]

use awake::engine::Hold;
use awake::event::{HookEvent, Kind, Surface};
use awake::win::{claude, pipe, power::PowerHold};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_awake");
/// The pipe name is per process, so tests using it take turns.
static PIPE: Mutex<()> = Mutex::new(());

fn isolate() -> std::sync::MutexGuard<'static, ()> {
    let guard = PIPE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: tests that read the environment hold the lock.
    unsafe { std::env::set_var("AWAKE_INSTANCE", format!("t{}", std::process::id())) };
    guard
}

fn hook(stdin: &[u8], envs: &[(&str, &str)]) -> (std::process::Output, Duration) {
    let t = Instant::now();
    let mut c = Command::new(EXE)
        .arg(awake::hooks::HOOK_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("CLAUDE_CODE_REMOTE")
        .env_remove("CLAUDE_CONFIG_DIR")
        .envs(envs.iter().copied())
        .spawn()
        .unwrap();
    let _ = c.stdin.take().unwrap().write_all(stdin);
    (c.wait_with_output().unwrap(), t.elapsed())
}

#[test]
fn hook_program_delivers_events_and_stays_silent() {
    let _g = isolate();
    let mut server = pipe::Server::new().unwrap();
    assert!(pipe::Server::new().is_err(), "a second owner of the name is refused");
    let t = std::thread::spawn(move || (server.receive().unwrap(), server));
    let body = br#"{"session_id":"s-1","hook_event_name":"Stop","cwd":"C:\\w\\proj","last_assistant_message":"SECRET","background_tasks":[{"type":"shell"}]}"#;
    let env = [("CLAUDE_CODE_ENTRYPOINT", "claude-desktop"), ("CLAUDE_PID", "42")];
    let (out, _) = hook(body, &env);
    let (ev, _server) = t.join().unwrap();
    let ev = ev.unwrap();
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
    assert_eq!((ev.kind, ev.surface, ev.pid), (Kind::Stop, Surface::Desktop, Some(42)));
    assert_eq!(ev.project.as_deref(), Some("proj"));
    assert_eq!(ev.background, Some(vec!["shell".into()]));
    assert!(ev.ts > 1_700_000_000_000);
}

#[test]
fn hook_program_never_disturbs_claude() {
    let _g = isolate();
    // No Awake running, garbage, nothing at all, and a very large payload.
    let big = format!(
        r#"{{"session_id":"s","hook_event_name":"PostToolBatch","tool_output":"{}"}}"#,
        "x".repeat(8_000_000)
    );
    for body in [&br#"{"session_id":"s","hook_event_name":"Stop"}"#[..], b"garbage", b"", big.as_bytes()] {
        let (out, took) = hook(body, &[]);
        assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
        assert!(took < Duration::from_secs(2), "{took:?}");
    }
}

#[test]
fn hook_program_gives_up_when_input_never_ends() {
    let _g = isolate();
    let t = Instant::now();
    let mut c = Command::new(EXE).arg(awake::hooks::HOOK_ARG).stdin(Stdio::piped()).spawn().unwrap();
    let _open = c.stdin.take();
    assert!(c.wait().unwrap().success());
    assert!(t.elapsed() < Duration::from_secs(4));
}

#[test]
fn many_hooks_at_once_all_arrive() {
    let _g = isolate();
    let mut server = pipe::Server::new().unwrap();
    const N: usize = 60;
    let clients: Vec<_> = (0..N)
        .map(|i| {
            std::thread::spawn(move || {
                pipe::send(&HookEvent::new(Kind::PromptSubmit, &format!("s{i}")).encode(), 5000)
            })
        })
        .collect();
    let mut got: Vec<String> = (0..N).map(|_| server.receive().unwrap().unwrap().sid).collect();
    for c in clients {
        c.join().unwrap().unwrap();
    }
    got.sort();
    got.dedup();
    assert_eq!(got.len(), N);
}

#[test]
fn bad_clients_do_not_stop_the_server() {
    use std::fs::OpenOptions;
    let _g = isolate();
    let mut server = pipe::Server::new().unwrap();
    let name = pipe::name().unwrap();
    let t = std::thread::spawn(move || {
        // Opens and says nothing, then sends junk, then behaves.
        let silent = OpenOptions::new().read(true).write(true).open(&name).unwrap();
        std::thread::sleep(Duration::from_millis(1300));
        drop(silent);
        assert!(pipe::send(b"{\"v\":1}", 3000).is_err());
        assert!(pipe::send(&vec![b'x'; 200_000], 3000).is_err());
        pipe::send(&HookEvent::new(Kind::Stop, "ok").encode(), 3000).unwrap();
    });
    let mut bad = 0;
    let good = loop {
        match server.receive().unwrap() {
            Ok(ev) => break ev,
            Err(_) => bad += 1,
        }
        assert!(bad < 10);
    };
    assert_eq!(good.sid, "ok");
    assert!(bad >= 3);
    t.join().unwrap();
}

#[test]
fn power_requests_can_be_taken_changed_and_released() {
    let mut p = PowerHold::new().unwrap();
    let both = Hold { system: true, display: true };
    for h in [both, both, Hold { system: true, display: false }, Hold::default(), both] {
        p.apply(h).unwrap();
        assert_eq!(p.current(), h);
    }
    p.renew().unwrap();
    assert_eq!(p.current(), both);
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("awake-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn settings_file_install_backup_remove() {
    let d = temp("settings");
    let file = d.join("settings.json");
    let original = "{\r\n  \"model\": \"x\",\r\n  \"hooks\": { \"Stop\": [ { \"hooks\": [ { \"type\": \"command\", \"command\": \"mine\" } ] } ] }\r\n}\r\n";
    std::fs::write(&file, original).unwrap();
    let backup = claude::commit(&claude::prepare(&d, true).unwrap()).unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
    assert!(claude::status(&d).unwrap().healthy());
    assert!(claude::prepare(&d, true).unwrap().plan.changes.is_empty());
    claude::commit(&claude::prepare(&d, false).unwrap()).unwrap();
    let v = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
    assert_eq!(v(&std::fs::read_to_string(&file).unwrap()), v(original));
    let left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(!left.iter().any(|n| n.to_string_lossy().contains("tmp")), "{left:?}");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn settings_changed_during_approval_are_not_overwritten() {
    let d = temp("race");
    let file = d.join("settings.json");
    std::fs::write(&file, "{}").unwrap();
    let pending = claude::prepare(&d, true).unwrap();
    std::fs::write(&file, "{\"new\":1}").unwrap();
    assert!(claude::commit(&pending).unwrap_err().contains("changed while"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"new\":1}");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn missing_file_and_missing_folder() {
    let d = temp("fresh");
    let p = claude::prepare(&d, true).unwrap();
    assert!(p.before.is_none());
    assert!(claude::commit(&p).unwrap().is_none(), "nothing to back up");
    assert!(claude::status(&d).unwrap().healthy());
    std::fs::remove_dir_all(&d).unwrap();
    assert!(claude::commit(&claude::prepare(&d, true).unwrap()).is_err());
    assert!(!d.exists());
}

#[test]
fn read_only_file_is_left_alone() {
    let d = temp("ro");
    let file = d.join("settings.json");
    std::fs::write(&file, "{}").unwrap();
    let mut perm = std::fs::metadata(&file).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&file, perm.clone()).unwrap();
    assert!(claude::commit(&claude::prepare(&d, true).unwrap()).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(&file, perm).unwrap();
    std::fs::remove_dir_all(d).unwrap();
}
