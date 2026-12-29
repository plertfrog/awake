//! User preferences. Runtime state (timers, sessions, pause) is never saved.

use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

pub const SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub onboarded: bool,
    pub autostart: bool,
    pub display_on_battery: bool,
    pub hotkey_enabled: bool,
    pub hotkey: String,
    pub manual: Manual,
    pub claude: Claude,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manual {
    pub display: bool,
    pub on_battery: bool,
    /// Menu presets, in minutes.
    pub presets: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Claude {
    pub enabled: bool,
    pub desktop: bool,
    pub terminal: bool,
    pub display: bool,
    pub on_battery: bool,
    pub pause_when_locked: bool,
    pub grace_minutes: u32,
    pub waiting_minutes: u32,
    pub stale_minutes: u32,
    /// How long a session may hold only through background tasks or schedules
    /// without any new event. Stops a forgotten dev server from holding forever.
    pub background_minutes: u32,
    /// Hooks were set up through Awake, so their absence is a fault.
    pub hooks_expected: bool,
    /// Extra Claude configuration directories besides the default one.
    pub config_dirs: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: SCHEMA,
            onboarded: false,
            autostart: true,
            display_on_battery: true,
            hotkey_enabled: false,
            hotkey: "Ctrl+Alt+A".into(),
            manual: Manual::default(),
            claude: Claude::default(),
        }
    }
}

impl Default for Manual {
    fn default() -> Self {
        Manual { display: false, on_battery: true, presets: vec![15, 30, 60, 120] }
    }
}

impl Default for Claude {
    fn default() -> Self {
        Claude {
            enabled: true,
            desktop: true,
            terminal: false,
            display: false,
            on_battery: true,
            pause_when_locked: false,
            grace_minutes: 2,
            waiting_minutes: 20,
            stale_minutes: 30,
            background_minutes: 120,
            hooks_expected: false,
            config_dirs: Vec::new(),
        }
    }
}

pub const MAX_MINUTES: u32 = 7 * 24 * 60;

impl Config {
    /// Brings hand-edited or older files back into range.
    pub fn normalize(&mut self) {
        self.version = SCHEMA;
        let p = &mut self.manual.presets;
        p.retain(|m| (1..=MAX_MINUTES).contains(m));
        p.sort_unstable();
        p.dedup();
        p.truncate(12);
        let c = &mut self.claude;
        c.grace_minutes = c.grace_minutes.min(120);
        c.waiting_minutes = c.waiting_minutes.clamp(1, 1440);
        c.stale_minutes = c.stale_minutes.clamp(5, 1440);
        c.background_minutes = c.background_minutes.clamp(5, 2880);
        c.config_dirs.retain(|d| Path::new(d).is_absolute());
        c.config_dirs.truncate(8);
        if parse_hotkey(&self.hotkey).is_none() {
            self.hotkey = Config::default().hotkey;
        }
    }
}

pub enum Loaded {
    Ok(Config),
    Missing,
    /// The file was unusable. It was moved aside and defaults apply.
    Reset(String),
}

pub fn load(path: &Path) -> Loaded {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Loaded::Missing,
        Err(e) => return Loaded::Reset(e.to_string()),
    };
    match serde_json::from_str::<Config>(text.trim_start_matches('\u{feff}')) {
        Ok(mut c) => {
            c.normalize();
            Loaded::Ok(c)
        }
        Err(e) => {
            let _ = fs::rename(path, path.with_extension("bad.json"));
            Loaded::Reset(format!("line {} column {}", e.line(), e.column()))
        }
    }
}

pub fn save(path: &Path, c: &Config) -> io::Result<()> {
    let text = serde_json::to_string_pretty(c).map_err(io::Error::other)?;
    write_atomic(path, text.as_bytes())
}

/// Writes to a sibling file, flushes it, then renames over the target, so a
/// crash or power loss leaves either the old file or the new one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use io::Write;
    let dir = path.parent().ok_or_else(|| io::Error::other("no parent folder"))?;
    fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Parses "Ctrl+Alt+A" into (modifier bits, virtual key). The bits are
/// `RegisterHotKey`'s: Alt 1, Ctrl 2, Shift 4, Win 8.
pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    let (mut mods, mut key) = (0, None);
    for part in s.split('+') {
        let p = part.trim().to_ascii_uppercase();
        match p.as_str() {
            "ALT" => mods |= 1,
            "CTRL" => mods |= 2,
            "SHIFT" => mods |= 4,
            "WIN" => mods |= 8,
            _ if key.is_some() => return None,
            _ => {
                let b = p.as_bytes();
                key = Some(if b.len() == 1 && b[0].is_ascii_alphanumeric() {
                    b[0] as u32
                } else {
                    let n: u32 = p.strip_prefix('F')?.parse().ok()?;
                    (1..=24).contains(&n).then_some(0x6F + n)?
                });
            }
        }
    }
    // Shift alone would swallow ordinary typing.
    (mods & !4 != 0).then_some((mods, key?))
}

/// "90" or "1h 30m" or "1:30" to minutes.
pub fn parse_duration(s: &str) -> Option<u32> {
    let s = s.trim().to_ascii_lowercase();
    let total = if let Some((h, m)) = s.split_once(':') {
        let m: u32 = m.trim().parse().ok().filter(|m| *m < 60)?;
        h.trim().parse::<u32>().ok()?.checked_mul(60)?.checked_add(m)?
    } else {
        let (mut total, mut num, mut unit) = (0u32, String::new(), false);
        for c in s.chars() {
            match c {
                '0'..='9' => num.push(c),
                'h' | 'm' => {
                    let n: u32 = std::mem::take(&mut num).parse().ok()?;
                    total = total.checked_add(n.checked_mul(if c == 'h' { 60 } else { 1 })?)?;
                    unit = true;
                }
                ' ' => {}
                _ => return None,
            }
        }
        match (num.is_empty(), unit) {
            (true, true) => total,
            (false, false) => num.parse().ok()?,
            _ => return None,
        }
    };
    (1..=MAX_MINUTES).contains(&total).then_some(total)
}

pub fn format_minutes(m: u32) -> String {
    let unit = |n: u32, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    match (m / 60, m % 60) {
        (0, m) => unit(m, "minute"),
        (h, 0) => unit(h, "hour"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_brief() {
        let c = Config::default();
        assert_eq!(c.manual.presets, [15, 30, 60, 120]);
        assert!(c.claude.desktop && !c.claude.terminal && !c.claude.display && !c.hotkey_enabled);
        let t = &c.claude;
        assert_eq!((t.grace_minutes, t.waiting_minutes, t.stale_minutes), (2, 20, 30));
    }

    #[test]
    fn partial_old_and_future_files_load() {
        let mut c: Config =
            serde_json::from_str(r#"{"version":99,"new_field":1,"claude":{"stale_minutes":0}}"#).unwrap();
        c.normalize();
        assert_eq!((c.version, c.claude.stale_minutes, c.claude.waiting_minutes), (SCHEMA, 5, 20));
    }

    #[test]
    fn save_load_and_corruption() {
        let dir = std::env::temp_dir().join(format!("awake-cfg-{}", std::process::id()));
        let path = dir.join("config.json");
        assert!(matches!(load(&path), Loaded::Missing));
        let c = Config { hotkey: "Ctrl+Shift+F9".into(), ..Default::default() };
        save(&path, &c).unwrap();
        save(&path, &c).unwrap();
        assert!(matches!(load(&path), Loaded::Ok(x) if x == c));
        fs::write(&path, "{ nope").unwrap();
        assert!(matches!(load(&path), Loaded::Reset(_)));
        assert!(path.with_extension("bad.json").exists());
        assert!(matches!(load(&path), Loaded::Missing));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hotkeys() {
        assert_eq!(parse_hotkey("Ctrl+Alt+A"), Some((3, 0x41)));
        assert_eq!(parse_hotkey("win + F1"), Some((8, 0x70)));
        for bad in ["A", "Shift+A", "Ctrl", "Ctrl+A+B", "Ctrl+F25", "", "Ctrl+é"] {
            assert_eq!(parse_hotkey(bad), None, "{bad}");
        }
    }

    #[test]
    fn durations() {
        for (s, m) in [("90", 90), ("1h 30m", 90), ("1:30", 90), ("45m", 45), ("2H", 120)] {
            assert_eq!(parse_duration(s), Some(m), "{s}");
        }
        for bad in ["", "0", "abc", "1h30", "-5", "1:75", "99999999999", "h", "999999"] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
        assert_eq!(format_minutes(60), "1 hour");
        assert_eq!(format_minutes(95), "1 h 35 min");
    }
}
