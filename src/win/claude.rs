//! Reading and, after approval, changing Claude Code's user settings file.

use super::{exe_path, last_error, timestamp, wide};
use crate::hooks::{self, Plan};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

/// `CLAUDE_CONFIG_DIR` when set for this user, else `%USERPROFILE%\.claude`.
pub fn default_dir() -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(d) => d.into(),
        None => PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".claude"),
    }
}

/// The default directory and any extra ones the user listed.
pub fn all_dirs(extra: &[String]) -> Vec<PathBuf> {
    let mut v = vec![default_dir()];
    for d in extra.iter().map(PathBuf::from) {
        if !v.contains(&d) {
            v.push(d);
        }
    }
    v
}

pub fn settings_file(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

pub fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(b) => String::from_utf8(b).map(Some).map_err(|_| "The settings file is not UTF-8 text.".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("The settings file could not be read: {e}")),
    }
}

pub fn exe_text() -> String {
    exe_path().display().to_string()
}

pub fn status(dir: &Path) -> Result<hooks::Status, String> {
    hooks::status(read(&settings_file(dir))?.as_deref(), &exe_text())
}

/// A change that was computed but not made. `before` is what the user saw.
pub struct Pending {
    pub path: PathBuf,
    pub before: Option<String>,
    pub plan: Plan,
}

pub fn prepare(dir: &Path, install: bool) -> Result<Pending, String> {
    let path = settings_file(dir);
    // Follow a link to the real file instead of replacing the link.
    let path = strip_verbatim(fs::canonicalize(&path).unwrap_or(path));
    let before = read(&path)?;
    let plan = if install {
        hooks::plan_install(before.as_deref(), &exe_text())?
    } else {
        hooks::plan_remove(before.as_deref().unwrap_or(""))?
    };
    Ok(Pending { path, before, plan })
}

fn strip_verbatim(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) if !s.starts_with("UNC\\") => PathBuf::from(s),
        _ => p,
    }
}

/// Backs up, writes, and checks the result. Returns the backup path.
///
/// The backup stays beside the original because the file can contain secrets
/// and that folder already has the right protection.
pub fn commit(p: &Pending) -> Result<Option<PathBuf>, String> {
    if read(&p.path)? != p.before {
        return Err(
            "The settings file changed while you were deciding. Nothing was written. Please try again."
                .into(),
        );
    }
    let fail = |e: io::Error| format!("Nothing was changed: {e}");
    let dir = p.path.parent().ok_or("The settings folder is missing.")?;
    if !dir.is_dir() {
        return Err("The Claude Code settings folder does not exist. Start Claude Code once first.".into());
    }
    let backup = match &p.before {
        None => None,
        Some(old) => {
            let stamp = timestamp().replace([' ', ':', '-'], "");
            let mut n = 0;
            let b = loop {
                let b = dir.join(format!("settings.json.awake-backup-{stamp}-{n}"));
                if !b.exists() {
                    break b;
                }
                n += 1;
            };
            fs::write(&b, old).map_err(fail)?;
            if fs::read(&b).map_err(fail)? != old.as_bytes() {
                return Err("Nothing was changed: the backup could not be verified.".into());
            }
            Some(b)
        }
    };
    let tmp = dir.join(format!("settings.json.awake-tmp{}", std::process::id()));
    write_synced(&tmp, p.plan.new_text.as_bytes()).map_err(fail)?;
    if let Err(e) = replace(&p.path, &tmp, p.before.is_some()) {
        let _ = fs::remove_file(&tmp);
        return Err(fail(e));
    }
    if read(&p.path)?.as_deref() != Some(&p.plan.new_text) {
        return Err(format!(
            "The file was written but reads back differently. Your backup: {}",
            backup.map_or("none".into(), |b| b.display().to_string())
        ));
    }
    Ok(backup)
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use io::Write;
    let mut f = fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// `ReplaceFileW` swaps the content but keeps the file's permissions.
fn replace(target: &Path, with: &Path, exists: bool) -> io::Result<()> {
    if !exists {
        return fs::rename(with, target);
    }
    let (t, w) = (wide(&target.display().to_string()), wide(&with.display().to_string()));
    match unsafe { ReplaceFileW(t.as_ptr(), w.as_ptr(), null(), 0, null_mut(), null_mut()) } {
        0 => Err(last_error()),
        _ => Ok(()),
    }
}

/// Organisation policy that would stop user hooks, if any is visible.
pub fn managed_block() -> Option<&'static str> {
    let dir = PathBuf::from(std::env::var_os("ProgramFiles")?).join("ClaudeCode");
    let v: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("managed-settings.json")).ok()?).ok()?;
    if v["allowManagedHooksOnly"] == true {
        Some("Your organisation allows only its own hooks (allowManagedHooksOnly).")
    } else if v["disableAllHooks"] == true {
        Some("Your organisation has turned hooks off (disableAllHooks).")
    } else {
        None
    }
}
