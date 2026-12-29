//! `awake.exe --awake-claude-hook`: runs once per Claude Code event.
//!
//! Must be quick, silent and harmless. It never prints (Claude Code would
//! read the output), never blocks a session, and always exits with 0.

use super::pipe;
use crate::event::{HookEnv, from_hook};
use std::io::{BufReader, stdin};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TOTAL_LIMIT: Duration = Duration::from_millis(1200);

pub fn run() {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    // Whatever goes wrong below, Claude Code is not kept waiting.
    // Only Awake's own self-test asks for a failure code.
    let strict = std::env::var_os("AWAKE_HOOK_STRICT").is_some() as i32;
    std::thread::spawn(move || {
        std::thread::sleep(TOTAL_LIMIT);
        std::process::exit(strict);
    });
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    // Cloud sessions cannot reach this PC, and their work is not here.
    if var("CLAUDE_CODE_REMOTE").as_deref() == Some("true") {
        return;
    }
    let env = HookEnv {
        entrypoint: var("CLAUDE_CODE_ENTRYPOINT"),
        pid: var("CLAUDE_PID").and_then(|p| p.parse().ok()),
        config_dir: var("CLAUDE_CONFIG_DIR"),
        ts,
    };
    if let Ok(Some(ev)) = from_hook(BufReader::new(stdin().lock()), env)
        && pipe::send(&ev.encode(), 900).is_ok()
    {
        return;
    }
    std::process::exit(strict);
}
