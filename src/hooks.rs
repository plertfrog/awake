//! Planning changes to Claude Code's `settings.json`.
//!
//! Pure text in, text out. Nothing here writes a file, so the exact result can
//! be shown for approval first. Awake only ever adds or removes its own
//! handlers, and every plan is checked to leave all other content equal.

use serde::Serialize;
use serde::de::{Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::fmt;

/// First argument of every hook command. It alone marks a handler as ours, so
/// a renamed or moved program is still recognised.
pub const HOOK_ARG: &str = "--awake-claude-hook";

/// `Interrupt` is the newest event Awake relies on.
pub const MIN_CLAUDE_VERSION: &str = "2.1.335";

/// Events and their matchers. Per-tool events are avoided on purpose: they
/// would start a process for every tool call.
pub const EVENTS: &[(&str, Option<&str>)] = &[
    ("SessionStart", None),
    ("UserPromptSubmit", None),
    ("PreToolUse", Some("AskUserQuestion|ExitPlanMode")),
    ("PermissionRequest", None),
    ("PostToolBatch", None),
    (
        "Notification",
        Some(
            "permission_prompt|idle_prompt|elicitation_dialog|elicitation_url_dialog|elicitation_complete|elicitation_response|quota_auto_resume_fired",
        ),
    ),
    ("SubagentStart", None),
    ("SubagentStop", None),
    ("Stop", None),
    ("StopFailure", None),
    ("Interrupt", None),
    ("SessionEnd", None),
];

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub new_text: String,
    /// One line per change, for the approval screen.
    pub changes: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub missing: Vec<String>,
    /// Ours, but different from what this version would write (moved exe).
    pub outdated: Vec<String>,
    pub installed: usize,
    /// `disableAllHooks` is on, so nothing would run.
    pub all_disabled: bool,
}

impl Status {
    pub fn healthy(&self) -> bool {
        self.missing.is_empty() && self.outdated.is_empty() && !self.all_disabled
    }
    pub fn absent(&self) -> bool {
        self.installed == 0 && self.outdated.is_empty()
    }
}

fn group(exe: &str, matcher: Option<&str>) -> Value {
    let mut g = Map::new();
    if let Some(m) = matcher {
        g.insert("matcher".into(), m.into());
    }
    // With `args`, Claude Code starts the program directly, without a shell.
    g.insert(
        "hooks".into(),
        json!([{ "type": "command", "command": exe, "args": [HOOK_ARG], "timeout": 5 }]),
    );
    Value::Object(g)
}

/// The block to paste for a manual installation.
pub fn snippet(exe: &str) -> String {
    let mut h = Map::new();
    for (ev, m) in EVENTS {
        h.insert((*ev).into(), json!([group(exe, *m)]));
    }
    to_text(&json!({ "hooks": h }), "  ")
}

fn is_ours(handler: &Value) -> bool {
    handler["args"][0].as_str() == Some(HOOK_ARG)
}

fn parse(text: &str) -> Result<Value, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    let mut de = serde_json::Deserializer::from_str(text);
    let err = |e: serde_json::Error| {
        format!(
            "The settings file is not plain JSON (line {}, column {}), so Awake will not edit it.",
            e.line(),
            e.column()
        )
    };
    de.deserialize_any(NoDuplicates).map_err(|e| {
        if e.is_data() {
            "The settings file contains a duplicate key, so Awake will not edit it.".to_string()
        } else {
            err(e)
        }
    })?;
    let v: Value = serde_json::from_str(text).map_err(err)?;
    if !v.is_object() {
        return Err("The settings file is not a JSON object, so Awake will not edit it.".into());
    }
    match &v["hooks"] {
        Value::Null => {}
        Value::Object(h) if h.values().all(Value::is_array) => {}
        _ => return Err("The \"hooks\" section has an unexpected shape. Awake will not edit it.".into()),
    }
    Ok(v)
}

/// Rewriting a file with duplicate keys would silently drop one of them.
struct NoDuplicates;
impl<'de> Visitor<'de> for NoDuplicates {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON without duplicate keys")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut seen = HashSet::new();
        while let Some(k) = map.next_key::<String>()? {
            // serde_json delivers arbitrary-precision numbers as a map with
            // one private key, which this accepts like any other.
            if !seen.insert(k) {
                return Err(serde::de::Error::custom("duplicate key"));
            }
            map.next_value_seed(NoDuplicates)?;
        }
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element_seed(NoDuplicates)?.is_some() {}
        Ok(())
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
}
impl<'de> serde::de::DeserializeSeed<'de> for NoDuplicates {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

/// Removes our handlers, and containers that held nothing else.
fn strip(root: &mut Value) -> Vec<String> {
    let mut removed = Vec::new();
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return removed;
    };
    let mut emptied = Vec::new();
    for (event, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else { continue };
        let before = groups.len();
        let mut hit = false;
        groups.retain_mut(|g| {
            let Some(handlers) = g.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let n = handlers.len();
            handlers.retain(|h| !is_ours(h));
            let ours = handlers.len() != n;
            hit |= ours;
            !(ours && handlers.is_empty())
        });
        if hit {
            removed.push(event.clone());
        }
        if groups.is_empty() && before > 0 {
            emptied.push(event.clone());
        }
    }
    for e in &emptied {
        hooks.shift_remove(e);
    }
    if hooks.is_empty() && !emptied.is_empty() {
        root.as_object_mut().unwrap().shift_remove("hooks");
    }
    removed
}

pub fn plan_install(current: Option<&str>, exe: &str) -> Result<Plan, String> {
    let text = current.unwrap_or("");
    let original = parse(text)?;
    let mut root = original.clone();
    let replaced = strip(&mut root);
    let clean = root.clone();

    let hooks = root
        .as_object_mut()
        .unwrap()
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("The \"hooks\" section has an unexpected shape.")?;
    let mut changes = Vec::new();
    for (event, matcher) in EVENTS {
        let list = hooks.entry(*event).or_insert_with(|| json!([]));
        let list = list.as_array_mut().ok_or("A hook event has an unexpected shape.")?;
        let others = list.len();
        list.push(group(exe, *matcher));
        let verb = if replaced.iter().any(|r| r == event) { "Update" } else { "Add" };
        changes.push(match others {
            0 => format!("{verb} hook: {event}"),
            n => format!("{verb} hook: {event} (keeps {n} existing)"),
        });
    }
    if root == original {
        return Ok(Plan { new_text: text.to_string(), changes: vec![] });
    }
    finish(text, root, clean, changes)
}

pub fn plan_remove(current: &str) -> Result<Plan, String> {
    let mut root = parse(current)?;
    let removed = strip(&mut root);
    if removed.is_empty() {
        return Ok(Plan { new_text: current.to_string(), changes: vec![] });
    }
    let changes = removed.iter().map(|e| format!("Remove hook: {e}")).collect();
    finish(current, root.clone(), root, changes)
}

/// Renders the result and proves that only Awake's own entries changed.
fn finish(old: &str, new: Value, clean: Value, changes: Vec<String>) -> Result<Plan, String> {
    let mut new_text = to_text(&new, detect_indent(old));
    if old.contains("\r\n") {
        new_text = new_text.replace('\n', "\r\n");
    }
    if !old.is_empty() && !old.ends_with('\n') {
        new_text.truncate(new_text.trim_end().len());
    }
    let mut check = parse(&new_text)?;
    strip(&mut check);
    if check != clean {
        return Err("Internal check failed: the edit would change other settings.".into());
    }
    Ok(Plan { new_text, changes })
}

fn detect_indent(text: &str) -> &str {
    text.lines()
        .find_map(|l| {
            let n = l.len() - l.trim_start_matches([' ', '\t']).len();
            (n > 0 && n < l.len()).then(|| &l[..n])
        })
        .unwrap_or("  ")
}

fn to_text(v: &Value, indent: &str) -> String {
    let mut out = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes());
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    v.serialize(&mut ser).expect("JSON values always serialize");
    out.push(b'\n');
    String::from_utf8(out).expect("serde_json writes UTF-8")
}

pub fn status(current: Option<&str>, exe: &str) -> Result<Status, String> {
    let root = parse(current.unwrap_or(""))?;
    let mut st = Status { all_disabled: root["disableAllHooks"] == Value::Bool(true), ..Default::default() };
    for (event, matcher) in EVENTS {
        let want = group(exe, *matcher);
        let ours: Vec<&Value> = root["hooks"][*event]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|g| g["hooks"].as_array().is_some_and(|h| h.iter().any(is_ours)))
            .collect();
        match ours[..] {
            [] => st.missing.push((*event).into()),
            [one] if *one == want => st.installed += 1,
            _ => st.outdated.push((*event).into()),
        }
    }
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXE: &str = r"C:\Apps\Awake\awake.exe";
    const USER: &str = r#"{
    "model": "opus",
    "big": 12345678901234567890123,
    "ratio": 1.50,
    "hooks": {
        "Stop": [
            { "hooks": [ { "type": "command", "command": "beep.exe", "args": [] } ] }
        ],
        "Setup": []
    },
    "zeta": { "b": 1, "a": 2 }
}"#;

    #[test]
    fn install_then_remove_restores_everything() {
        let p = plan_install(Some(USER), EXE).unwrap();
        assert_eq!(p.changes.len(), EVENTS.len());
        assert!(p.changes.iter().any(|c| c.contains("Stop (keeps 1 existing)")));
        assert!(status(Some(&p.new_text), EXE).unwrap().healthy());
        assert!(p.new_text.contains("12345678901234567890123") && p.new_text.contains("1.50"));
        let r = plan_remove(&p.new_text).unwrap();
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        assert_eq!(v(&r.new_text), v(USER));
        let order: Vec<_> = v(&r.new_text).as_object().unwrap().keys().cloned().collect();
        assert_eq!(order, ["model", "big", "ratio", "hooks", "zeta"]);
    }

    #[test]
    fn install_is_idempotent_and_repairs_a_moved_exe() {
        let p = plan_install(None, r"D:\old\awake.exe").unwrap();
        let st = status(Some(&p.new_text), EXE).unwrap();
        assert_eq!((st.installed, st.outdated.len()), (0, EVENTS.len()));
        let q = plan_install(Some(&p.new_text), EXE).unwrap();
        assert!(status(Some(&q.new_text), EXE).unwrap().healthy());
        assert_eq!(q.new_text.matches(HOOK_ARG).count(), EVENTS.len());
        assert!(plan_install(Some(&q.new_text), EXE).unwrap().changes.is_empty());
    }

    #[test]
    fn missing_empty_and_bom_files() {
        for t in [None, Some(""), Some("  \n"), Some("\u{feff}{}")] {
            let p = plan_install(t, EXE).unwrap();
            let r = plan_remove(&p.new_text).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&r.new_text).unwrap(), json!({}));
        }
    }

    #[test]
    fn refuses_what_it_cannot_edit_safely() {
        for bad in [
            "{ // comment\n }",
            r#"{"a":1,"a":2}"#,
            r#"{"x":{"a":1,"a":2}}"#,
            "[]",
            r#"{"hooks":[]}"#,
            r#"{"hooks":{"Stop":{}}}"#,
            "{",
        ] {
            assert!(plan_install(Some(bad), EXE).is_err(), "{bad}");
        }
    }

    #[test]
    fn keeps_formatting_conventions() {
        let p = plan_install(Some("{\r\n\t\"a\": 1\r\n}"), EXE).unwrap();
        assert!(p.new_text.contains("\r\n\t\"hooks\"") && !p.new_text.ends_with('\n'));
        assert!(!p.new_text.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn only_our_handlers_are_ours() {
        let shared = format!(
            r#"{{"hooks":{{"Stop":[{{"hooks":[
            {{"type":"command","command":"renamed.exe","args":["{HOOK_ARG}"]}},
            {{"type":"command","command":"awake.exe","args":["other"]}},
            {{"type":"command","command":"x.exe","args":[]}}]}}]}}}}"#
        );
        let r = plan_remove(&shared).unwrap();
        let v: Value = serde_json::from_str(&r.new_text).unwrap();
        assert_eq!(v["hooks"]["Stop"][0]["hooks"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn detects_disabled_hooks_and_partial_installs() {
        let st = status(Some(r#"{"disableAllHooks":true}"#), EXE).unwrap();
        assert!(st.all_disabled && st.absent() && !st.healthy());
        let mut v: Value = serde_json::from_str(&plan_install(None, EXE).unwrap().new_text).unwrap();
        v["hooks"].as_object_mut().unwrap().remove("Interrupt");
        assert_eq!(status(Some(&v.to_string()), EXE).unwrap().missing, ["Interrupt"]);
    }
}
