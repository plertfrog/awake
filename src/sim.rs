//! The testing simulator: scripted scenarios against a private [`Engine`] on a
//! virtual clock. It needs no Claude Code, touches no real session and never
//! affects real power state. The same scenarios run as automated tests.

use crate::agents::{AgentInfo, Status};
use crate::config::Config;
use crate::engine::{Effect, Engine, Ms, QueryResult};
use crate::event::{HookEvent, Kind, Surface};

#[derive(Clone, Copy)]
enum Step {
    /// Session, kind, subagent id ("" is the main conversation).
    Hook(&'static str, Kind, &'static str),
    /// Turn end, with the task types still running.
    Stop(&'static str, &'static [&'static str]),
    /// What Claude Code reports from now on when asked.
    Reality(&'static [(&'static str, Status)]),
    /// State queries fail from now on.
    QueryBroken,
    Crash(&'static str),
    Expect(bool),
}
use Step::*;

pub struct Scenario {
    pub name: &'static str,
    steps: &'static [(u32, Step)], // seconds since start
}

const M: u32 = 60;
const MAIN: &str = "";

/// Timings use the default settings: grace 2, waiting 20, stale 30, background 120.
pub const SCENARIOS: &[Scenario] = &[
    Scenario {
        name: "One thread works, finishes, grace period ends",
        steps: &[
            (0, Expect(false)),
            (1, Hook("a", Kind::PromptSubmit, MAIN)),
            (1, Expect(true)),
            (60, Stop("a", &[])),
            (60 + 119, Expect(true)),
            (60 + 121, Expect(false)),
        ],
    },
    Scenario {
        name: "Several threads finish at different times",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (5, Hook("b", Kind::PromptSubmit, MAIN)),
            (9, Hook("c", Kind::PromptSubmit, MAIN)),
            (60, Stop("a", &[])),
            (5 * M, Stop("c", &[])),
            (9 * M, Expect(true)),
            (10 * M, Stop("b", &[])),
            (11 * M, Expect(true)),
            (12 * M + 1, Expect(false)),
        ],
    },
    Scenario {
        name: "Orchestrator is idle while its threads still work",
        steps: &[
            (0, Hook("boss", Kind::PromptSubmit, MAIN)),
            (10, Hook("w1", Kind::PromptSubmit, MAIN)),
            (11, Hook("w2", Kind::PromptSubmit, MAIN)),
            (12, Stop("boss", &[])),
            (15 * M, Expect(true)),
            (16 * M, Stop("w1", &[])),
            (17 * M, Stop("w2", &[])),
            (17 * M + 30, Hook("boss", Kind::PromptSubmit, MAIN)),
            (25 * M, Expect(true)),
            (26 * M, Stop("boss", &[])),
            (28 * M + 1, Expect(false)),
        ],
    },
    Scenario {
        name: "Background shell outlives the turn",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (10, Stop("a", &["shell"])),
            (10, Reality(&[("a", Status::Idle)])),
            (100 * M, Expect(true)),
            (101 * M, Hook("a", Kind::PromptSubmit, MAIN)),
            (102 * M, Stop("a", &[])),
            (104 * M + 1, Expect(false)),
        ],
    },
    Scenario {
        name: "Forgotten dev server hits the background limit",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (10, Stop("a", &["shell"])),
            (10, Reality(&[("a", Status::Idle)])),
            (119 * M, Expect(true)),
            (121 * M, Expect(false)),
        ],
    },
    Scenario {
        name: "Subagents run on after the main turn",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (5, Hook("a", Kind::SubagentStart, "s1")),
            (6, Hook("a", Kind::SubagentStart, "s2")),
            (10, Stop("a", &["subagent", "subagent"])),
            (5 * M, Hook("a", Kind::SubagentStop, "s1")),
            (8 * M, Expect(true)),
            (9 * M, Hook("a", Kind::SubagentStop, "s2")),
            (11 * M + 1, Expect(false)),
        ],
    },
    Scenario {
        name: "New work during the grace period cancels it",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (60, Stop("a", &[])),
            (120, Hook("b", Kind::PromptSubmit, MAIN)),
            (10 * M, Expect(true)),
            (11 * M, Stop("b", &[])),
            (13 * M + 1, Expect(false)),
        ],
    },
    Scenario {
        name: "Waiting for approval times out, then you answer",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (10, Hook("a", Kind::NeedsInput, MAIN)),
            (10, Reality(&[("a", Status::Waiting)])),
            (20 * M, Expect(true)),
            (20 * M + 11, Expect(false)),
            (40 * M, Reality(&[("a", Status::Busy)])),
            (46 * M, Expect(true)),
        ],
    },
    Scenario {
        name: "Approved quickly, then one very long command",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (10, Hook("a", Kind::NeedsInput, MAIN)),
            (30, Reality(&[("a", Status::Busy)])),
            (3 * 60 * M, Expect(true)),
        ],
    },
    Scenario {
        name: "The finish event is missed",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (60, Reality(&[("a", Status::Idle)])),
            (29 * M, Expect(true)),
            (30 * M + 2, Expect(false)),
        ],
    },
    Scenario {
        name: "The finish event is missed and Claude cannot be asked",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (1, QueryBroken),
            (29 * M, Expect(true)),
            (30 * M + 2, Expect(false)),
        ],
    },
    Scenario {
        name: "The start event is missed but the last check finds it",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (60, Stop("a", &[])),
            (90, Reality(&[("a", Status::Idle), ("ghost", Status::Busy)])),
            (10 * M, Expect(true)),
        ],
    },
    Scenario {
        name: "Claude crashes in the middle of a turn",
        steps: &[
            (0, Hook("a", Kind::PromptSubmit, MAIN)),
            (5 * M, Crash("a")),
            (5 * M + 1, Reality(&[])),
            (6 * M, Expect(true)),
            (7 * M + 1, Expect(false)),
        ],
    },
];

pub struct Outcome {
    pub name: &'static str,
    pub passed: bool,
    pub log: Vec<String>,
}

pub fn run_all() -> Vec<Outcome> {
    SCENARIOS.iter().map(run).collect()
}

pub fn run(sc: &Scenario) -> Outcome {
    let mut e = Engine::new(Config::default());
    // `None` means "answer whatever the engine already believes".
    let mut reality: Option<Vec<(&str, Status)>> = None;
    let mut broken = false;
    let (mut passed, mut log) = (true, Vec::new());
    let mut last = e.hold().system;
    let base: Ms = 1_000_000;

    let settle = |e: &mut Engine, now: Ms, reality: &Option<Vec<(&str, Status)>>, broken: bool| {
        for _ in 0..8 {
            let effects = e.poll(now);
            if !effects.contains(&Effect::Query) {
                break;
            }
            let sessions = if broken {
                Err("simulated failure".to_string())
            } else {
                Ok(match reality {
                    Some(r) => r.iter().map(|(id, s)| info(id, *s)).collect(),
                    None => e
                        .sessions()
                        .map(|s| {
                            use crate::engine::Activity::*;
                            info(
                                &s.id,
                                match s.activity() {
                                    Working => Status::Busy,
                                    Waiting => Status::Waiting,
                                    Idle => Status::Idle,
                                },
                            )
                        })
                        .collect(),
                })
            };
            e.on_query(vec![QueryResult { config_dir: None, sessions }], now, now);
        }
    };

    for (at, step) in sc.steps {
        let t = base + *at as Ms * 1000;
        while let Some(d) = e.next_deadline().filter(|d| *d < t) {
            settle(&mut e, d, &reality, broken);
            note(&mut log, &mut last, &e, d - base);
        }
        let text = match *step {
            Hook(sid, kind, agent) => {
                let mut ev = HookEvent::new(kind, sid);
                ev.surface = Surface::Desktop;
                ev.pid = Some(pid(sid));
                ev.agent = (!agent.is_empty()).then(|| agent.into());
                ev.ts = t;
                e.on_event(&ev, t);
                let who = if agent.is_empty() { String::new() } else { format!(" ({agent})") };
                format!("{sid}{who}: {kind:?}")
            }
            Stop(sid, bg) => {
                let mut ev = HookEvent::new(Kind::Stop, sid);
                ev.surface = Surface::Desktop;
                ev.pid = Some(pid(sid));
                ev.background = Some(bg.iter().map(|s| s.to_string()).collect());
                ev.ts = t;
                e.on_event(&ev, t);
                format!("{sid}: Stop, still running: {bg:?}")
            }
            Reality(r) => {
                reality = Some(r.to_vec());
                format!("Claude Code would now report {r:?}")
            }
            QueryBroken => {
                broken = true;
                "Claude Code stops answering".into()
            }
            Crash(sid) => {
                e.on_process_exit(pid(sid), t);
                format!("{sid}: process disappears")
            }
            Expect(want) => {
                settle(&mut e, t, &reality, broken);
                note(&mut log, &mut last, &e, t - base);
                let ok = e.hold().system == want;
                passed &= ok;
                let word = if want { "awake" } else { "released" };
                format!("expect {word}: {}", if ok { "ok" } else { "FAILED" })
            }
        };
        log.push(format!("{} {text}", stamp(t - base)));
        settle(&mut e, t, &reality, broken);
        note(&mut log, &mut last, &e, t - base);
    }
    Outcome { name: sc.name, passed, log }
}

fn note(log: &mut Vec<String>, last: &mut bool, e: &Engine, at: Ms) {
    let now = e.hold().system;
    if now != *last {
        *last = now;
        log.push(format!("{} => {}", stamp(at), if now { "AWAKE" } else { "RELEASED" }));
    }
}

fn pid(sid: &str) -> u32 {
    sid.bytes().fold(1000, |a, b| a * 31 % 65_521 + b as u32)
}

fn info(id: &str, status: Status) -> AgentInfo {
    AgentInfo { sid: id.into(), pid: pid(id), status, name: None, project: None }
}

fn stamp(ms: Ms) -> String {
    let s = ms / 1000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub fn report() -> String {
    let runs = run_all();
    let ok = runs.iter().filter(|r| r.passed).count();
    let mut out = format!("{ok} of {} scenarios passed\r\n", runs.len());
    for r in &runs {
        out += &format!("\r\n[{}] {}\r\n", if r.passed { "PASS" } else { "FAIL" }, r.name);
        for l in &r.log {
            out += &format!("    {l}\r\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_scenario_passes() {
        for r in super::run_all() {
            assert!(r.passed, "{}\n{}", r.name, r.log.join("\n"));
        }
    }
}
