//! A small rolling log, and redaction for exported reports.
//!
//! Callers log event kinds and shortened session ids only. Titles, folder
//! names and Claude content must never be passed in.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const MAX_BYTES: u64 = 256 * 1024;

pub struct Log {
    path: PathBuf,
    file: Option<File>,
    size: u64,
}

impl Log {
    pub fn open(path: PathBuf) -> Self {
        let mut log = Log { path, file: None, size: 0 };
        log.reopen();
        log
    }

    fn reopen(&mut self) {
        self.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        self.size = self.file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
    }

    /// Logging must never break the app, so failures are ignored.
    pub fn line(&mut self, stamp: &str, text: &str) {
        let line = format!("{stamp} {}\r\n", text.replace(['\r', '\n'], " "));
        if self.size + line.len() as u64 > MAX_BYTES {
            self.file = None;
            let _ = trim(&self.path);
            self.reopen();
        }
        if let Some(f) = &mut self.file
            && f.write_all(line.as_bytes()).is_ok()
        {
            self.size += line.len() as u64;
        }
    }

    pub fn clear(&mut self) {
        self.file = None;
        let _ = fs::write(&self.path, "");
        self.reopen();
    }

    pub fn read(&self) -> String {
        fs::read(&self.path).map_or(String::new(), |b| String::from_utf8_lossy(&b).into_owned())
    }
}

/// Drops the oldest half, cutting at a line boundary.
fn trim(path: &Path) -> io::Result<()> {
    let data = fs::read(path)?;
    let half = data.len() / 2;
    let start = data[half..].iter().position(|b| *b == b'\n').map_or(data.len(), |i| half + i + 1);
    fs::write(path, &data[start..])
}

/// Removes identifying text: the user name, file paths and session ids.
pub fn redact(text: &str, user: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        out += &redact_line(line);
    }
    if user.len() >= 2 { replace_ignore_case(&out, user, "<user>") } else { out }
}

fn redact_line(line: &str) -> String {
    let c: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let starts_word = i == 0 || !c[i - 1].is_alphanumeric();
        let drive = starts_word
            && c[i].is_ascii_alphabetic()
            && c.get(i + 1) == Some(&':')
            && matches!(c.get(i + 2), Some('\\' | '/'));
        let unc = c[i] == '\\' && c.get(i + 1) == Some(&'\\');
        if drive || unc {
            out += "<path>";
            // Paths contain spaces, so only quotes and line ends stop them.
            while i < c.len() && !matches!(c[i], '"' | '\r' | '\n' | '|' | '<' | '>') {
                i += 1;
            }
            continue;
        }
        if starts_word && c[i].is_ascii_hexdigit() {
            let n = c[i..].iter().take_while(|x| x.is_ascii_hexdigit() || **x == '-').count();
            let ends = c.get(i + n).is_none_or(|x| !x.is_alphanumeric());
            let digits = c[i..i + n].iter().any(char::is_ascii_digit);
            if n >= 8 && ends && digits && !is_date(&c[i..i + n]) {
                out += "<id>";
                i += n;
                continue;
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

fn is_date(c: &[char]) -> bool {
    c.len() == 10 && c[4] == '-' && c[7] == '-'
}

fn replace_ignore_case(text: &str, find: &str, with: &str) -> String {
    // ASCII case folding keeps byte offsets valid in the original text.
    let (hay, needle) = (text.to_ascii_lowercase(), find.to_ascii_lowercase());
    let (mut out, mut pos) = (String::with_capacity(text.len()), 0);
    while let Some(i) = hay[pos..].find(&needle) {
        out += &text[pos..pos + i];
        out += with;
        pos += i + needle.len();
    }
    out + &text[pos..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_under_the_limit_and_keeps_the_newest() {
        let p = std::env::temp_dir().join(format!("awake-log-{}.log", std::process::id()));
        let _ = fs::remove_file(&p);
        let mut l = Log::open(p.clone());
        for i in 0..12_000 {
            l.line("t", &format!("entry number {i} with\nnewline"));
        }
        assert!(fs::metadata(&p).unwrap().len() <= MAX_BYTES);
        let text = l.read();
        assert!(text.contains("entry number 11999 ") && !text.contains("entry number 5 "));
        assert!(text.starts_with("t entry") && text.lines().all(|x| x.ends_with("with newline")));
        l.clear();
        l.line("t", "after");
        assert_eq!(l.read(), "t after\r\n");
        drop(l);
        fs::remove_file(p).unwrap();
    }

    #[test]
    fn redaction() {
        let r = redact(
            "2026-12-28 21:10:36 exe C:\\Users\\Ann Smith\\x y\\awake.exe\r\nid a1b2c3d4 full a1b2c3d4-38a7-4421-86ed-0123456789ab user ANN \"\\\\srv\\share\\a\" done",
            "ann",
        );
        assert_eq!(r, "2026-12-28 21:10:36 exe <path>\r\nid <id> full <id> user <user> \"<path>\" done");
        assert_eq!(redact("deadbeef defaced working", "x"), "deadbeef defaced working");
    }
}
