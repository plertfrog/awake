//! The minimal activity event that travels from a Claude Code hook to Awake.
//!
//! A hook payload contains prompts, tool output and Claude's replies. This
//! module is the privacy boundary: [`HookInput`] names only the metadata
//! fields, so serde skips everything else without storing it, and
//! [`HookEvent`] is all that ever leaves the hook process.

use serde::{Deserialize, Serialize};
use std::io::Read;

pub const WIRE_VERSION: u8 = 1;
/// Upper bound for one encoded event. Anything larger is rejected.
pub const MAX_WIRE_BYTES: usize = 16 * 1024;
const MAX_ID: usize = 80;
const MAX_LABEL: usize = 80;
const MAX_BACKGROUND: usize = 64;

/// Which Claude Code front end a session belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Surface {
    Desktop,
    /// Terminal, IDE extension or SDK. Anything local that is not Desktop.
    Terminal,
    Unknown,
}

impl Surface {
    /// Values are documented for the `app.entrypoint` telemetry attribute.
    pub fn from_entrypoint(value: Option<&str>) -> Self {
        match value {
            Some(v) if v.starts_with("claude-desktop") => Surface::Desktop,
            Some(v) if !v.is_empty() => Surface::Terminal,
            _ => Surface::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    SessionStart,
    PromptSubmit,
    ToolBatch,
    NeedsInput,
    InputResolved,
    SubagentStart,
    SubagentStop,
    Stop,
    /// The usage limit was hit. Claude may continue by itself later.
    RateLimited,
    TurnFailed,
    Interrupt,
    IdlePrompt,
    SessionEnd,
    /// Self-test sent by diagnostics. Never touches session state.
    Ping,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookEvent {
    pub v: u8,
    pub kind: Kind,
    pub sid: String,
    pub agent: Option<String>,
    pub surface: Surface,
    pub pid: Option<u32>,
    /// Last component of the working directory, never the full path.
    pub project: Option<String>,
    /// `CLAUDE_CONFIG_DIR`, when the session uses a non-default one.
    pub config_dir: Option<String>,
    /// Task types still running, such as `shell` or `subagent`.
    /// `None` means the payload did not say.
    pub background: Option<Vec<String>>,
    pub crons: u32,
    /// Wall-clock milliseconds when the hook started. Used only for ordering.
    pub ts: u64,
}

impl HookEvent {
    pub fn new(kind: Kind, sid: &str) -> Self {
        HookEvent {
            v: WIRE_VERSION,
            kind,
            sid: sid.to_string(),
            agent: None,
            surface: Surface::Unknown,
            pid: None,
            project: None,
            config_dir: None,
            background: None,
            crons: 0,
            ts: 0,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Decodes and validates bytes from the pipe. Input is untrusted.
    pub fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_WIRE_BYTES {
            return Err("message too large");
        }
        let mut ev: HookEvent = serde_json::from_slice(bytes).map_err(|_| "malformed message")?;
        if ev.v != WIRE_VERSION {
            return Err("unsupported version");
        }
        if !valid_id(&ev.sid) {
            return Err("invalid session id");
        }
        if ev.agent.as_deref().is_some_and(|a| !valid_id(a)) {
            return Err("invalid agent id");
        }
        ev.project = ev.project.map(|p| clean_label(&p));
        if let Some(b) = &mut ev.background {
            b.truncate(MAX_BACKGROUND);
            for t in b.iter_mut() {
                *t = clean_label(t);
            }
        }
        Ok(ev)
    }
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@' | b':'))
}

/// Strips control characters and caps the length of text shown in the UI.
pub fn clean_label(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(MAX_LABEL).collect()
}

pub fn last_component(path: &str) -> Option<String> {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).map(clean_label)
}

/// The only fields read from a hook payload. Do not add content fields.
#[derive(Deserialize)]
struct HookInput {
    hook_event_name: String,
    session_id: String,
    agent_id: Option<String>,
    cwd: Option<String>,
    notification_type: Option<String>,
    error: Option<String>,
    background_tasks: Option<Vec<TaskInput>>,
    session_crons: Option<Vec<serde::de::IgnoredAny>>,
}

#[derive(Deserialize)]
struct TaskInput {
    #[serde(rename = "type", default)]
    kind: String,
}

/// Process-level facts the hook reads from its environment.
#[derive(Default)]
pub struct HookEnv {
    pub entrypoint: Option<String>,
    pub pid: Option<u32>,
    pub config_dir: Option<String>,
    pub ts: u64,
}

/// Reduces a Claude Code hook payload to an event. `Ok(None)` means the
/// payload is valid but carries nothing Awake needs.
pub fn from_hook(input: impl Read, env: HookEnv) -> Result<Option<HookEvent>, String> {
    let h: HookInput = serde_json::from_reader(input).map_err(|e| {
        // The serde message can quote input, so report only where it failed.
        format!("unreadable payload at line {} column {}", e.line(), e.column())
    })?;
    let kind = match h.hook_event_name.as_str() {
        "SessionStart" => Kind::SessionStart,
        "UserPromptSubmit" => Kind::PromptSubmit,
        "PostToolBatch" => Kind::ToolBatch,
        // Registered only for tools whose whole purpose is to ask the user.
        "PermissionRequest" | "PreToolUse" => Kind::NeedsInput,
        "SubagentStart" => Kind::SubagentStart,
        "SubagentStop" => Kind::SubagentStop,
        "Stop" => Kind::Stop,
        "StopFailure" if h.error.as_deref() == Some("rate_limit") => Kind::RateLimited,
        "StopFailure" => Kind::TurnFailed,
        "Interrupt" => Kind::Interrupt,
        "SessionEnd" => Kind::SessionEnd,
        "Notification" => match h.notification_type.as_deref() {
            Some("permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog") => Kind::NeedsInput,
            Some("elicitation_complete" | "elicitation_response") => Kind::InputResolved,
            Some("quota_auto_resume_fired") => Kind::PromptSubmit,
            Some("idle_prompt") => Kind::IdlePrompt,
            _ => return Ok(None),
        },
        "AwakePing" => Kind::Ping,
        _ => return Ok(None),
    };
    Ok(Some(HookEvent {
        v: WIRE_VERSION,
        kind,
        sid: h.session_id,
        agent: h.agent_id,
        surface: Surface::from_entrypoint(env.entrypoint.as_deref()),
        pid: env.pid,
        project: h.cwd.as_deref().and_then(last_component),
        config_dir: env.config_dir,
        background: h
            .background_tasks
            .map(|t| t.into_iter().take(MAX_BACKGROUND).map(|t| clean_label(&t.kind)).collect()),
        crons: h.session_crons.map_or(0, |c| c.len() as u32),
        ts: env.ts,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Option<HookEvent> {
        from_hook(s.as_bytes(), HookEnv::default()).unwrap()
    }

    #[test]
    fn content_never_reaches_the_wire() {
        let ev = parse(
            r#"{"session_id":"abc","hook_event_name":"Stop","cwd":"C:\\Users\\me\\secret\\proj",
            "transcript_path":"C:\\T","prompt":"SECRET","last_assistant_message":"SECRET",
            "background_tasks":[{"id":"1","type":"shell","status":"running","description":"SECRET","command":"SECRET"}],
            "session_crons":[{"id":"c","prompt":"SECRET"}]}"#,
        )
        .unwrap();
        let wire = String::from_utf8(ev.encode()).unwrap();
        assert!(!wire.contains("SECRET") && !wire.contains("secret") && !wire.contains("Users"));
        assert_eq!(ev.background, Some(vec!["shell".into()]));
        assert_eq!((ev.project.as_deref(), ev.crons), (Some("proj"), 1));
    }

    #[test]
    fn error_text_does_not_quote_the_payload() {
        let e = from_hook(&br#"{"session_id":SECRET"#[..], HookEnv::default()).unwrap_err();
        assert!(!e.contains("SECRET"));
    }

    #[test]
    fn notifications_map_by_type() {
        let n = |t: &str| {
            parse(&format!(
                r#"{{"session_id":"a","hook_event_name":"Notification","notification_type":"{t}"}}"#
            ))
            .map(|e| e.kind)
        };
        assert_eq!(n("permission_prompt"), Some(Kind::NeedsInput));
        assert_eq!(n("idle_prompt"), Some(Kind::IdlePrompt));
        assert_eq!(n("auth_success"), None);
    }

    #[test]
    fn surfaces() {
        assert_eq!(Surface::from_entrypoint(Some("claude-desktop")), Surface::Desktop);
        assert_eq!(Surface::from_entrypoint(Some("claude-desktop-3p")), Surface::Desktop);
        assert_eq!(Surface::from_entrypoint(Some("cli")), Surface::Terminal);
        assert_eq!(Surface::from_entrypoint(None), Surface::Unknown);
    }

    #[test]
    fn decode_rejects_hostile_input() {
        let good = HookEvent::new(Kind::Stop, "abc-1");
        assert_eq!(HookEvent::decode(&good.encode()).unwrap(), good);
        for bad in ["", "{}", "[]", "null", "\u{0}\u{0}"] {
            assert!(HookEvent::decode(bad.as_bytes()).is_err());
        }
        let mut e = good.clone();
        e.sid = "../../x".into();
        assert!(HookEvent::decode(&e.encode()).is_err());
        e.sid = "a".repeat(200);
        assert!(HookEvent::decode(&e.encode()).is_err());
        let mut e = good.clone();
        e.v = 9;
        assert!(HookEvent::decode(&e.encode()).is_err());
        let mut e = good;
        e.project = Some("a\nb\u{7}".into());
        assert_eq!(HookEvent::decode(&e.encode()).unwrap().project.unwrap(), "ab");
        assert!(HookEvent::decode(&vec![b' '; MAX_WIRE_BYTES + 1]).is_err());
    }
}
