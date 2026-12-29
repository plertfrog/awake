//! The decision core: should the PC stay awake, and why.
//!
//! Pure and single-threaded. Time comes in as milliseconds on a clock that
//! keeps counting during sleep, so every rule is testable with a fake clock.
//! The shell calls [`Engine::poll`] after each input and at
//! [`Engine::next_deadline`]; there is no periodic tick.
//!
//! Two sources feed it, and neither is enough alone (measured, see
//! docs/DECISIONS.md): hooks report background tasks but can be missed, while
//! `claude agents --json` always reflects reality but calls a session `idle`
//! while its background shell is still running.

use crate::agents::{AgentInfo, Status};
use crate::config::Config;
use crate::event::{HookEvent, Kind, Surface};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub type Ms = u64;
const MIN: Ms = 60_000;
/// How long to keep holding while a state query is running.
pub const VERIFY_MS: Ms = 20_000;
/// A timed-out prompt may be answered later without an event until the
/// approved tool ends, so look again at this pace.
pub const LAPSED_RECHECK_MS: Ms = 5 * MIN;
const MAX_SESSIONS: usize = 256;
const MAX_AGENTS: usize = 512;
/// Marks the main conversation in the set of waiting agents.
const MAIN: &str = "";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Working,
    Waiting,
    Idle,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub id: String,
    pub surface: Surface,
    pub pid: Option<u32>,
    pub name: Option<String>,
    pub project: Option<String>,
    pub config_dir: Option<String>,
    turn_active: bool,
    waits: BTreeSet<String>,
    agents: BTreeSet<String>,
    background: Vec<String>,
    crons: u32,
    last_event: Ms,
    /// Wall-clock stamp of the last turn end, to spot late events.
    ended_ts: u64,
    stopped_agents: VecDeque<String>,
    /// Holding was given up by a timeout. Any new event clears it.
    lapsed: bool,
    /// A query is deciding this session's fate. Give up at this time.
    checking: Option<Ms>,
}

impl Session {
    fn new(id: &str, now: Ms) -> Self {
        Session {
            id: id.into(),
            surface: Surface::Unknown,
            pid: None,
            name: None,
            project: None,
            config_dir: None,
            turn_active: false,
            waits: BTreeSet::new(),
            agents: BTreeSet::new(),
            background: Vec::new(),
            crons: 0,
            last_event: now,
            ended_ts: 0,
            stopped_agents: VecDeque::new(),
            lapsed: false,
            checking: None,
        }
    }

    pub fn activity(&self) -> Activity {
        let agent_working = self.agents.iter().any(|a| !self.waits.contains(a));
        if agent_working || self.has_background() {
            Activity::Working
        } else if !self.waits.is_empty() {
            Activity::Waiting
        } else if self.turn_active {
            Activity::Working
        } else {
            Activity::Idle
        }
    }

    fn has_background(&self) -> bool {
        !self.background.is_empty() || self.crons > 0
    }

    fn only_background(&self) -> bool {
        !self.turn_active && self.agents.is_empty() && self.has_background()
    }

    fn go_idle(&mut self) {
        self.turn_active = false;
        self.waits.clear();
        self.agents.clear();
        self.background.clear();
        self.crons = 0;
    }

    fn timeout(&self, c: &Config) -> Option<Ms> {
        let c = &c.claude;
        let minutes = match self.activity() {
            Activity::Idle => return None,
            Activity::Waiting => c.waiting_minutes,
            Activity::Working if self.only_background() => c.background_minutes,
            Activity::Working => c.stale_minutes,
        };
        Some(minutes as Ms * MIN)
    }

    /// Title, else folder, else shortened id.
    pub fn label(&self) -> String {
        self.name.clone().or_else(|| self.project.clone()).unwrap_or_else(|| short_id(&self.id))
    }

    pub fn detail(&self) -> String {
        let base = match self.activity() {
            Activity::Waiting => "waiting for you".to_string(),
            Activity::Idle => "idle".to_string(),
            Activity::Working if self.only_background() => match (self.background.len(), self.crons) {
                (0, _) => "waiting for a scheduled wake-up".into(),
                (1, _) => format!("background task running ({})", self.background[0]),
                (n, _) => format!("{n} background tasks running"),
            },
            Activity::Working => match self.agents.len() {
                0 => "working".into(),
                1 => "working, 1 subagent".into(),
                n => format!("working, {n} subagents"),
            },
        };
        if self.lapsed { format!("{base}, timed out") } else { base }
    }
}

pub fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Off,
    Active,
    Grace {
        until: Ms,
    },
    /// Grace is over. Holding until a state query confirms nothing runs.
    Verifying {
        until: Ms,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manual {
    pub until: Option<Ms>,
}

#[derive(Clone, Copy, Debug)]
pub struct Host {
    pub on_ac: bool,
    pub locked: bool,
}

/// Work the shell must do for the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Run `claude agents --json` and report through [`Engine::on_query`].
    Query,
    /// Report through [`Engine::on_process_exit`] when this process ends.
    Watch(u32),
    ManualExpired,
}

/// Result for one Claude configuration directory (`None` is the default one).
pub struct QueryResult {
    pub config_dir: Option<String>,
    pub sessions: Result<Vec<AgentInfo>, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Hold {
    pub system: bool,
    pub display: bool,
}

pub struct Engine {
    pub config: Config,
    pub host: Host,
    manual: Option<Manual>,
    paused: bool,
    sessions: BTreeMap<String, Session>,
    phase: Phase,
    /// When work last ended normally. Timeouts do not count, so a failsafe
    /// release never earns a grace period of its own.
    last_finish: Option<Ms>,
    query_pending: bool,
    next_lapsed_check: Option<Ms>,
    effects: Vec<Effect>,
}

impl Engine {
    pub fn new(config: Config) -> Self {
        Engine {
            config,
            host: Host { on_ac: true, locked: false },
            manual: None,
            paused: false,
            sessions: BTreeMap::new(),
            phase: Phase::Off,
            last_finish: None,
            query_pending: false,
            next_lapsed_check: None,
            effects: Vec::new(),
        }
    }

    // ---- manual -----------------------------------------------------------

    pub fn set_manual(&mut self, minutes: Option<u32>, now: Ms) {
        self.manual = Some(Manual { until: minutes.map(|m| now + m as Ms * MIN) });
    }
    pub fn clear_manual(&mut self) {
        self.manual = None;
    }
    pub fn manual(&self) -> Option<Manual> {
        self.manual
    }

    // ---- automation control -----------------------------------------------

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn sessions(&self) -> impl Iterator<Item = &Session> {
        self.sessions.values()
    }
    /// Is this session one of the reasons the PC is held awake?
    pub fn holds(&self, s: &Session) -> bool {
        self.automation_on() && self.counted(s) && !s.lapsed && s.activity() != Activity::Idle
    }
    fn automation_on(&self) -> bool {
        self.config.claude.enabled && !self.paused
    }
    fn counted(&self, s: &Session) -> bool {
        let c = &self.config.claude;
        match s.surface {
            Surface::Desktop => c.desktop,
            Surface::Terminal => c.terminal,
            Surface::Unknown => c.desktop || c.terminal,
        }
    }

    /// Asks for a fresh look at reality, for example at startup or resume.
    pub fn request_query(&mut self) {
        if !self.query_pending {
            self.query_pending = true;
            self.effects.push(Effect::Query);
        }
    }

    // ---- inputs -----------------------------------------------------------

    pub fn on_event(&mut self, ev: &HookEvent, now: Ms) {
        if ev.kind == Kind::Ping {
            return;
        }
        if ev.kind == Kind::SessionEnd {
            if self.sessions.contains_key(&ev.sid) {
                self.remove(&ev.sid.clone(), now);
            }
            return;
        }
        if !self.sessions.contains_key(&ev.sid) {
            self.make_room();
        }
        let s = self.sessions.entry(ev.sid.clone()).or_insert_with(|| Session::new(&ev.sid, now));
        // Hooks are separate processes, so one can arrive after the turn that
        // it belongs to has already ended. It must not revive the session.
        let late = ev.ts != 0 && ev.ts < s.ended_ts;
        let before = s.activity();
        if let Some(pid) = ev.pid
            && s.pid != Some(pid)
        {
            if s.pid.is_some() {
                s.go_idle(); // Resumed in another process.
            }
            s.pid = Some(pid);
            self.effects.push(Effect::Watch(pid));
        }
        if ev.surface != Surface::Unknown {
            s.surface = ev.surface;
        }
        if ev.project.is_some() {
            s.project.clone_from(&ev.project);
        }
        s.config_dir.clone_from(&ev.config_dir);
        s.last_event = now;
        s.lapsed = false;
        s.checking = None;
        let who = ev.agent.as_deref().unwrap_or(MAIN);
        let is_main = who == MAIN;
        let stopped = s.stopped_agents.iter().any(|a| a == who);

        match ev.kind {
            // Also fires mid-turn after compaction, so it never means idle.
            Kind::SessionStart | Kind::Ping | Kind::SessionEnd => {}
            Kind::PromptSubmit => {
                s.turn_active = true;
                s.waits.remove(MAIN);
            }
            Kind::ToolBatch | Kind::InputResolved => {
                if is_main {
                    if !late {
                        s.turn_active = true;
                        s.waits.remove(MAIN);
                    }
                } else if !stopped {
                    s.waits.remove(who);
                    add_agent(s, who);
                }
            }
            Kind::NeedsInput => {
                if is_main {
                    if !late {
                        s.turn_active = true;
                        s.waits.insert(MAIN.into());
                    }
                } else if !stopped {
                    add_agent(s, who);
                    if s.agents.contains(who) {
                        s.waits.insert(who.into());
                    }
                }
            }
            Kind::SubagentStart => {
                if !is_main {
                    s.stopped_agents.retain(|a| a != who);
                    add_agent(s, who);
                }
            }
            Kind::SubagentStop => {
                // Its own task list still contains the agent that is stopping
                // (measured), so the list is not used here.
                if !is_main && !stopped {
                    s.agents.remove(who);
                    s.waits.remove(who);
                    if !s.turn_active
                        && let Some(i) = s.background.iter().position(|b| b == "subagent")
                    {
                        s.background.remove(i);
                    }
                    s.stopped_agents.push_back(who.into());
                    if s.stopped_agents.len() > 32 {
                        s.stopped_agents.pop_front();
                    }
                }
            }
            Kind::Stop => {
                if !late {
                    s.go_idle();
                    s.ended_ts = ev.ts;
                    s.crons = ev.crons;
                    s.background = ev.background.clone().unwrap_or_default();
                    // Runs in Anthropic's cloud. It does not need this PC.
                    s.background.retain(|b| b != "cloud session");
                }
            }
            Kind::TurnFailed | Kind::Interrupt | Kind::IdlePrompt | Kind::RateLimited => {
                if !late {
                    // Background shells survive these; keep what Stop reported.
                    s.turn_active = false;
                    s.waits.clear();
                    s.agents.clear();
                    s.ended_ts = ev.ts;
                    if ev.kind == Kind::RateLimited {
                        s.waits.insert(MAIN.into());
                    }
                }
            }
        }
        if before != Activity::Idle && s.activity() == Activity::Idle {
            self.last_finish = Some(now);
        }
    }

    pub fn on_process_exit(&mut self, pid: u32, now: Ms) {
        let gone: Vec<String> =
            self.sessions.values().filter(|s| s.pid == Some(pid)).map(|s| s.id.clone()).collect();
        for id in gone {
            self.remove(&id, now);
        }
    }

    /// Applies a query that was started at `asked_at`.
    pub fn on_query(&mut self, results: Vec<QueryResult>, asked_at: Ms, now: Ms) {
        self.query_pending = false;
        for r in results {
            let list = match r.sessions {
                Ok(l) => l,
                Err(_) => {
                    // Unknown is not idle, but the failsafe must still end.
                    for s in self.sessions.values_mut().filter(|s| s.config_dir == r.config_dir) {
                        if s.checking.take().is_some() {
                            s.lapsed = true;
                        }
                    }
                    continue;
                }
            };
            for a in &list {
                self.apply_agent(a, &r.config_dir, asked_at, now);
            }
            let absent: Vec<String> = self
                .sessions
                .values()
                .filter(|s| {
                    s.config_dir == r.config_dir
                        && s.last_event < asked_at
                        && !list.iter().any(|a| a.sid == s.id)
                })
                .map(|s| s.id.clone())
                .collect();
            for id in absent {
                self.remove(&id, now);
            }
        }
        if let Phase::Verifying { .. } = self.phase {
            self.phase = Phase::Off;
        }
    }

    fn apply_agent(&mut self, a: &AgentInfo, dir: &Option<String>, asked_at: Ms, now: Ms) {
        if !self.sessions.contains_key(&a.sid) {
            self.make_room();
        }
        let s = self.sessions.entry(a.sid.clone()).or_insert_with(|| {
            let mut s = Session::new(&a.sid, 0);
            s.config_dir.clone_from(dir);
            s
        });
        if a.name.is_some() {
            s.name.clone_from(&a.name);
        }
        if s.project.is_none() {
            s.project.clone_from(&a.project);
        }
        if s.pid != Some(a.pid) {
            s.pid = Some(a.pid);
            self.effects.push(Effect::Watch(a.pid));
        }
        if s.last_event >= asked_at && s.last_event != 0 {
            return; // An event newer than the snapshot wins.
        }
        let before = s.activity();
        let expired = s.checking.take().is_some();
        match a.status {
            Status::Busy => {
                s.waits.clear();
                s.turn_active = true;
                s.last_event = now;
                s.lapsed = false;
            }
            Status::Waiting => {
                if before == Activity::Waiting {
                    s.lapsed |= expired;
                } else if !s.has_background() || expired {
                    s.go_idle();
                    s.turn_active = true;
                    s.waits.insert(MAIN.into());
                    s.last_event = now;
                    s.lapsed = false;
                }
            }
            Status::Idle => {
                s.turn_active = false;
                s.waits.clear();
                s.agents.clear();
                // `idle` says nothing about background shells.
                s.lapsed = s.has_background() && (s.lapsed || expired);
                if s.last_event == 0 {
                    s.last_event = now;
                }
                if before != Activity::Idle && !expired && s.activity() == Activity::Idle {
                    self.last_finish = Some(now);
                }
            }
        }
    }

    fn remove(&mut self, id: &str, now: Ms) {
        if let Some(s) = self.sessions.remove(id)
            && s.activity() != Activity::Idle
            && !s.lapsed
        {
            self.last_finish = Some(now);
        }
    }

    /// Bounds memory. Prefers to forget sessions that hold nothing.
    fn make_room(&mut self) {
        if self.sessions.len() < MAX_SESSIONS {
            return;
        }
        let victim = self
            .sessions
            .values()
            .min_by_key(|s| (s.activity() != Activity::Idle && !s.lapsed, s.last_event))
            .map(|s| s.id.clone());
        if let Some(id) = victim {
            self.sessions.remove(&id);
        }
    }

    // ---- time -------------------------------------------------------------

    /// Applies every deadline that has passed and returns work for the shell.
    pub fn poll(&mut self, now: Ms) -> Vec<Effect> {
        if let Some(Manual { until: Some(t) }) = self.manual
            && now >= t
        {
            self.manual = None;
            self.effects.push(Effect::ManualExpired);
        }

        let mut need_query = false;
        if self.automation_on() {
            for s in self.sessions.values_mut() {
                if s.lapsed {
                    continue;
                }
                let Some(t) = s.timeout(&self.config) else {
                    s.checking = None;
                    continue;
                };
                match s.checking {
                    Some(limit) if now >= limit => {
                        s.checking = None;
                        s.lapsed = true;
                    }
                    Some(_) => {}
                    None if now >= s.last_event.saturating_add(t) => {
                        s.checking = Some(now + VERIFY_MS);
                        need_query = true;
                    }
                    None => {}
                }
            }
        }

        let demand = self.sessions.values().any(|s| self.holds(s));
        let grace = self.config.claude.grace_minutes as Ms * MIN;
        self.phase = if !self.automation_on() {
            self.last_finish = None;
            Phase::Off
        } else if demand {
            Phase::Active
        } else {
            match self.phase {
                Phase::Active => match self.last_finish {
                    Some(f) if f + grace > now => Phase::Grace { until: f + grace },
                    Some(f) if f == now => self.start_verify(now, &mut need_query),
                    _ => Phase::Off,
                },
                Phase::Grace { until } if now >= until => self.start_verify(now, &mut need_query),
                Phase::Verifying { until } if now >= until => Phase::Off,
                p => p,
            }
        };

        // Slow watch on prompts that timed out; see LAPSED_RECHECK_MS.
        let lapsed_wait = self.automation_on()
            && self
                .sessions
                .values()
                .any(|s| s.lapsed && self.counted(s) && s.activity() == Activity::Waiting);
        self.next_lapsed_check = match (lapsed_wait, self.next_lapsed_check) {
            (false, _) => None,
            (true, Some(t)) if now < t => Some(t),
            (true, Some(_)) => {
                need_query = true;
                Some(now + LAPSED_RECHECK_MS)
            }
            (true, None) => Some(now + LAPSED_RECHECK_MS),
        };

        if need_query {
            self.request_query();
        }
        std::mem::take(&mut self.effects)
    }

    fn start_verify(&self, now: Ms, need_query: &mut bool) -> Phase {
        *need_query = true;
        Phase::Verifying { until: now + VERIFY_MS }
    }

    /// When [`Engine::poll`] must run next, or `None` if only inputs matter.
    pub fn next_deadline(&self) -> Option<Ms> {
        let manual = self.manual.and_then(|m| m.until);
        let phase = match self.phase {
            Phase::Grace { until } | Phase::Verifying { until } => Some(until),
            _ => None,
        };
        let sessions = self
            .automation_on()
            .then(|| {
                self.sessions
                    .values()
                    .filter(|s| !s.lapsed)
                    .filter_map(|s| {
                        let t = s.timeout(&self.config)?;
                        Some(s.checking.unwrap_or(s.last_event.saturating_add(t)))
                    })
                    .min()
            })
            .flatten();
        [manual, phase, sessions, self.next_lapsed_check].into_iter().flatten().min()
    }

    // ---- outputs ----------------------------------------------------------

    fn manual_effective(&self) -> bool {
        self.manual.is_some() && (self.host.on_ac || self.config.manual.on_battery)
    }

    fn claude_effective(&self) -> bool {
        let c = &self.config.claude;
        self.phase != Phase::Off
            && (self.host.on_ac || c.on_battery)
            && !(self.host.locked && c.pause_when_locked)
    }

    pub fn hold(&self) -> Hold {
        let (m, c) = (self.manual_effective(), self.claude_effective());
        let display = (m && self.config.manual.display) || (c && self.config.claude.display);
        Hold {
            system: m || c,
            // Nothing useful is on screen while locked, so let it turn off.
            display: display && !self.host.locked && (self.host.on_ac || self.config.display_on_battery),
        }
    }

    /// One plain sentence per reason, for the tooltip and the dashboard.
    pub fn reasons(&self, now: Ms) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(m) = self.manual {
            out.push(match (self.manual_effective(), m.until) {
                (false, _) => "Manual: suspended on battery".into(),
                (_, None) => "Manual: on until you turn it off".into(),
                (_, Some(t)) => format!("Manual: {} left", format_left(t.saturating_sub(now))),
            });
        }
        if self.phase != Phase::Off {
            let n = self.sessions.values().filter(|s| self.holds(s)).count();
            out.push(match self.phase {
                _ if !self.claude_effective() && self.host.locked => "Claude: suspended while locked".into(),
                _ if !self.claude_effective() => "Claude: suspended on battery".into(),
                Phase::Grace { until } => {
                    format!("Claude: finished, releasing in {}", format_left(until.saturating_sub(now)))
                }
                Phase::Verifying { .. } => "Claude: finished, checking once more".into(),
                _ if n == 1 => "Claude: 1 thread active".into(),
                _ => format!("Claude: {n} threads active"),
            });
        }
        out
    }
}

fn add_agent(s: &mut Session, id: &str) {
    if s.agents.len() < MAX_AGENTS {
        s.agents.insert(id.into());
    }
}

pub fn format_left(ms: Ms) -> String {
    let s = ms.div_ceil(1000);
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s:02} s"),
        (h, m, _) => format!("{h} h {m:02} min"),
    }
}
