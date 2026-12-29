//! Reading `claude agents --json`, the documented way to query session state
//! from outside Claude Code. This part is pure; running it lives in `win`.

use crate::event::{clean_label, last_component};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Busy,
    Waiting,
    Idle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentInfo {
    pub sid: String,
    pub pid: u32,
    pub status: Status,
    pub name: Option<String>,
    pub project: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    pid: Option<u32>,
    session_id: Option<String>,
    status: Option<String>,
    state: Option<String>,
    name: Option<String>,
    cwd: Option<String>,
}

/// Entries without a live process are skipped: they run nothing on this PC.
pub fn parse(json: &[u8]) -> Result<Vec<AgentInfo>, String> {
    let raw: Vec<Raw> = serde_json::from_slice(json)
        .map_err(|e| format!("unexpected output at line {} column {}", e.line(), e.column()))?;
    Ok(raw
        .into_iter()
        .take(256)
        .filter_map(|r| {
            let status = match (r.status.as_deref()?, r.state.as_deref()) {
                ("waiting", _) => Status::Waiting,
                // A background session "between steps of work it drives itself".
                ("busy", _) | (_, Some("working")) => Status::Busy,
                ("idle", _) => Status::Idle,
                // Unknown future status: assume work rather than let the PC sleep.
                _ => Status::Busy,
            };
            Some(AgentInfo {
                sid: r.session_id?,
                pid: r.pid?,
                status,
                name: r.name.as_deref().map(clean_label).filter(|n| !n.is_empty()),
                project: r.cwd.as_deref().and_then(last_component),
            })
        })
        .collect())
}

/// True only for the Claude Code command-line binary.
///
/// The Desktop app's own program is also called `claude.exe`. Starting that
/// one with arguments would open the app, so unknown locations are refused.
pub fn is_cli_path(path: &str) -> bool {
    let p = path.replace('/', "\\").to_ascii_lowercase();
    p.ends_with("\\claude.exe")
        && !p.contains("\\windowsapps\\")
        && (p.contains("\\claude-code\\")
            || p.contains("\\.local\\bin\\")
            || p.contains("\\.local\\share\\claude\\versions\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_documented_shape() {
        let a = parse(
            br#"[{"pid":1,"kind":"interactive","startedAt":1,"sessionId":"a","status":"busy","name":"Fix","cwd":"C:\\x\\proj"},
            {"pid":2,"sessionId":"b","status":"waiting","waitingFor":"permission prompt"},
            {"pid":3,"sessionId":"c","status":"idle"},
            {"pid":4,"sessionId":"d","status":"idle","state":"working"},
            {"sessionId":"e","state":"working"},
            {"pid":6,"sessionId":"f","status":"brand-new"}]"#,
        )
        .unwrap();
        let s: Vec<_> = a.iter().map(|x| (x.sid.as_str(), x.status)).collect();
        use Status::*;
        assert_eq!(s, [("a", Busy), ("b", Waiting), ("c", Idle), ("d", Busy), ("f", Busy)]);
        assert_eq!(a[0].project.as_deref(), Some("proj"));
        assert!(parse(b"not json").is_err());
        assert!(parse(b"[]").unwrap().is_empty());
    }

    #[test]
    fn never_accepts_the_desktop_app_binary() {
        for no in [
            r"C:\Program Files\WindowsApps\Claude_20.0_x64__pzs8sxrjxfjjc\app\claude.exe",
            r"C:\Users\me\AppData\Local\AnthropicClaude\app-1.0\claude.exe",
            r"C:\x\claude-code\evil.exe",
            r"C:\Program Files\WindowsApps\x\claude-code\claude.exe",
            "claude.exe",
        ] {
            assert!(!is_cli_path(no), "{no}");
        }
        for yes in [
            r"C:\Users\me\AppData\Local\Claude-Data\c\claude-code\2.1.358\30b\claude.exe",
            r"C:\Users\me\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe",
            r"C:\Users\me\.local\bin\claude.exe",
        ] {
            assert!(is_cli_path(yes), "{yes}");
        }
    }
}
