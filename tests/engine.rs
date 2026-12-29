//! State-machine tests: races, duplicates, missed events, limits, power rules.

use awake::agents::{AgentInfo, Status};
use awake::config::Config;
use awake::engine::*;
use awake::event::{HookEvent, Kind, Surface};

const S: Ms = 1000;
const M: Ms = 60 * S;
const T0: Ms = 10_000 * S;

fn engine() -> Engine {
    Engine::new(Config::default())
}

fn ev(sid: &str, kind: Kind, ts: Ms) -> HookEvent {
    let mut e = HookEvent::new(kind, sid);
    e.surface = Surface::Desktop;
    e.ts = ts;
    e
}

fn send(e: &mut Engine, sid: &str, kind: Kind, t: Ms) {
    e.on_event(&ev(sid, kind, t), t);
    e.poll(t);
}

fn agent(sid: &str, status: Status) -> AgentInfo {
    AgentInfo { sid: sid.into(), pid: 7, status, name: Some("Title".into()), project: None }
}

fn answer(e: &mut Engine, list: Vec<AgentInfo>, asked: Ms, now: Ms) {
    e.on_query(vec![QueryResult { config_dir: None, sessions: Ok(list) }], asked, now);
    e.poll(now);
}

#[test]
fn late_tool_event_does_not_revive_a_finished_turn() {
    let mut e = engine();
    send(&mut e, "a", Kind::PromptSubmit, T0);
    send(&mut e, "a", Kind::Stop, T0 + 5 * S);
    for kind in [Kind::ToolBatch, Kind::NeedsInput] {
        e.on_event(&ev("a", kind, T0 + 4 * S), T0 + 6 * S);
        e.poll(T0 + 6 * S);
        assert!(matches!(e.phase(), Phase::Grace { .. }), "{kind:?}");
    }
}

#[test]
fn duplicated_events_change_nothing() {
    let mut e = engine();
    send(&mut e, "a", Kind::PromptSubmit, T0);
    let mut stop = ev("a", Kind::Stop, T0 + S);
    stop.background = Some(vec!["subagent".into(), "subagent".into()]);
    e.on_event(&stop, T0 + S);
    e.on_event(&stop, T0 + S);
    let mut sub = ev("a", Kind::SubagentStop, T0 + 2 * S);
    sub.agent = Some("x".into());
    for _ in 0..3 {
        e.on_event(&sub, T0 + 2 * S);
    }
    e.poll(T0 + 2 * S);
    assert_eq!(e.phase(), Phase::Active, "the second subagent still runs");
    sub.agent = Some("y".into());
    e.on_event(&sub, T0 + 3 * S);
    e.poll(T0 + 3 * S);
    assert!(matches!(e.phase(), Phase::Grace { .. }));
    // A late tool event from a stopped subagent must not bring it back.
    let mut late = ev("a", Kind::ToolBatch, T0 + 4 * S);
    late.agent = Some("y".into());
    e.on_event(&late, T0 + 4 * S);
    e.poll(T0 + 4 * S);
    assert!(matches!(e.phase(), Phase::Grace { .. }));
}

#[test]
fn compaction_and_ping_do_not_disturb_a_turn() {
    let mut e = engine();
    send(&mut e, "a", Kind::PromptSubmit, T0);
    send(&mut e, "a", Kind::SessionStart, T0 + S);
    send(&mut e, "p", Kind::Ping, T0 + S);
    assert_eq!(e.phase(), Phase::Active);
    assert_eq!(e.sessions().count(), 1);
}

#[test]
fn newer_event_beats_an_older_snapshot() {
    let mut e = engine();
    send(&mut e, "a", Kind::PromptSubmit, T0 + 5 * S);
    answer(&mut e, vec![agent("a", Status::Idle)], T0, T0 + 6 * S);
    assert_eq!(e.phase(), Phase::Active);
    answer(&mut e, vec![], T0, T0 + 7 * S);
    assert_eq!(e.phase(), Phase::Active, "absence from an old snapshot proves nothing");
    answer(&mut e, vec![], T0 + 8 * S, T0 + 9 * S);
    assert!(matches!(e.phase(), Phase::Grace { .. }));
}

#[test]
fn startup_recovers_verified_sessions_only() {
    let mut e = engine();
    e.request_query();
    assert_eq!(e.poll(T0), [Effect::Query]);
    assert!(!e.hold().system);
    answer(&mut e, vec![agent("a", Status::Busy), agent("b", Status::Idle)], T0, T0 + S);
    assert!(e.hold().system);
    assert_eq!(e.sessions().find(|s| s.id == "a").unwrap().label(), "Title");
}

#[test]
fn subagent_waiting_blocks_only_when_nothing_else_runs() {
    let mut e = engine();
    send(&mut e, "a", Kind::PromptSubmit, T0);
    let with = |k, id: &str, t| {
        let mut x = ev("a", k, t);
        x.agent = Some(id.into());
        x
    };
    e.on_event(&with(Kind::SubagentStart, "s1", T0), T0);
    e.on_event(&with(Kind::SubagentStart, "s2", T0), T0);
    e.on_event(&with(Kind::NeedsInput, "s1", T0 + S), T0 + S);
    assert_eq!(e.sessions().next().unwrap().activity(), Activity::Working);
    e.on_event(&with(Kind::SubagentStop, "s2", T0 + 2 * S), T0 + 2 * S);
    assert_eq!(e.sessions().next().unwrap().activity(), Activity::Waiting);
    e.on_event(&with(Kind::ToolBatch, "s1", T0 + 3 * S), T0 + 3 * S);
    assert_eq!(e.sessions().next().unwrap().activity(), Activity::Working);
}

#[test]
fn cloud_tasks_do_not_hold_but_schedules_do() {
    let mut e = engine();
    let mut stop = ev("a", Kind::Stop, T0);
    stop.background = Some(vec!["cloud session".into()]);
    e.on_event(&stop, T0);
    e.poll(T0);
    assert!(!e.hold().system);
    stop.crons = 1;
    e.on_event(&stop, T0);
    e.poll(T0);
    assert!(e.hold().system);
}

#[test]
fn surfaces_are_filtered_independently() {
    let mut e = engine();
    let mut x = ev("t", Kind::PromptSubmit, T0);
    x.surface = Surface::Terminal;
    e.on_event(&x, T0);
    e.poll(T0);
    assert!(!e.hold().system, "terminal is off by default");
    e.config.claude.terminal = true;
    e.poll(T0);
    assert!(e.hold().system);
    e.config.claude.enabled = false;
    e.poll(T0);
    assert!(!e.hold().system);
}

#[test]
fn manual_and_automation_are_independent() {
    let mut e = engine();
    send(&mut e, "a", Kind::PromptSubmit, T0);
    e.set_manual(Some(15), T0);
    e.clear_manual();
    e.poll(T0);
    assert!(e.hold().system, "turning manual off leaves Claude on");
    e.set_manual(Some(15), T0);
    e.set_paused(true);
    e.poll(T0);
    assert!(e.hold().system, "pausing Claude leaves manual on");
    assert_eq!(e.next_deadline(), Some(T0 + 15 * M));
    assert!(e.hold().system);
    assert_eq!(e.poll(T0 + 15 * M), [Effect::ManualExpired]);
    assert!(!e.hold().system);
    e.set_manual(None, T0);
    e.poll(T0 + 1_000_000 * M);
    assert!(e.hold().system, "indefinite never expires");
}

#[test]
fn battery_lock_and_display_rules() {
    let mut e = engine();
    e.set_manual(None, T0);
    e.config.manual.display = true;
    assert_eq!(e.hold(), Hold { system: true, display: true });
    e.host.locked = true;
    assert_eq!(e.hold(), Hold { system: true, display: false });
    e.host = Host { on_ac: false, locked: false };
    e.config.display_on_battery = false;
    assert_eq!(e.hold(), Hold { system: true, display: false });
    e.config.manual.on_battery = false;
    assert_eq!(e.hold(), Hold::default());
    assert!(e.reasons(T0)[0].contains("battery"));
    e.host.on_ac = true;
    assert!(e.hold().system, "comes back on mains power");

    let mut e = engine();
    send(&mut e, "a", Kind::PromptSubmit, T0);
    e.host.locked = true;
    assert!(e.hold().system);
    e.config.claude.pause_when_locked = true;
    assert!(!e.hold().system);
}

#[test]
fn a_timeout_earns_no_grace_period() {
    let mut e = engine();
    send(&mut e, "a", Kind::NeedsInput, T0);
    let t = T0 + 20 * M;
    assert_eq!(e.poll(t), [Effect::Query]);
    answer(&mut e, vec![agent("a", Status::Waiting)], t, t + S);
    assert_eq!(e.phase(), Phase::Off);
}

#[test]
fn unanswered_query_cannot_hold_forever() {
    let mut e = engine();
    send(&mut e, "a", Kind::PromptSubmit, T0);
    let t = T0 + 30 * M;
    e.poll(t);
    assert!(e.hold().system);
    e.poll(t + VERIFY_MS);
    assert!(!e.hold().system);
}

#[test]
fn zero_grace_still_verifies() {
    let mut e = engine();
    e.config.claude.grace_minutes = 0;
    send(&mut e, "a", Kind::PromptSubmit, T0);
    e.on_event(&ev("a", Kind::Stop, T0 + S), T0 + S);
    assert_eq!(e.poll(T0 + S), [Effect::Query]);
    assert!(e.hold().system);
    answer(&mut e, vec![], T0 + S, T0 + 2 * S);
    assert!(!e.hold().system);
}

#[test]
fn long_sleep_does_not_leave_a_stale_hold() {
    let mut e = engine();
    e.set_manual(Some(60), T0);
    send(&mut e, "a", Kind::PromptSubmit, T0);
    let wake = T0 + 9 * 60 * M;
    let fx = e.poll(wake);
    assert!(fx.contains(&Effect::ManualExpired) && fx.contains(&Effect::Query));
    answer(&mut e, vec![], wake, wake + S);
    e.poll(wake + 3 * M);
    e.poll(wake + 3 * M + VERIFY_MS);
    assert!(!e.hold().system);
}

#[test]
fn resuming_in_a_new_process_resets_the_old_turn() {
    let mut e = engine();
    let mut x = ev("a", Kind::PromptSubmit, T0);
    x.pid = Some(1);
    e.on_event(&x, T0);
    assert_eq!(e.poll(T0), [Effect::Watch(1)]);
    let mut y = ev("a", Kind::SessionStart, T0 + S);
    y.pid = Some(2);
    e.on_event(&y, T0 + S);
    assert_eq!(e.poll(T0 + S), [Effect::Watch(2)]);
    e.on_process_exit(1, T0 + 2 * S);
    assert_eq!(e.sessions().count(), 1, "the old process no longer owns it");
    assert!(matches!(e.phase(), Phase::Grace { .. }));
}

#[test]
fn memory_is_bounded_and_active_sessions_survive() {
    let mut e = engine();
    send(&mut e, "keep", Kind::PromptSubmit, T0);
    for i in 0..5000 {
        send(&mut e, &format!("s{i}"), Kind::SessionStart, T0 + i);
    }
    assert!(e.sessions().count() <= 256);
    assert!(e.sessions().any(|s| s.id == "keep"));
}

/// Random event storms. Whatever happens: deadlines always move forward, and
/// once Claude goes quiet the hold ends within the longest failsafe.
#[test]
fn random_storms_always_settle() {
    const KINDS: [Kind; 13] = [
        Kind::SessionStart,
        Kind::PromptSubmit,
        Kind::ToolBatch,
        Kind::NeedsInput,
        Kind::InputResolved,
        Kind::SubagentStart,
        Kind::SubagentStop,
        Kind::Stop,
        Kind::RateLimited,
        Kind::TurnFailed,
        Kind::Interrupt,
        Kind::IdlePrompt,
        Kind::SessionEnd,
    ];
    for seed in 1..=300u64 {
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut rnd = |n: u64| {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r % n
        };
        let (mut e, mut now) = (engine(), T0);
        for _ in 0..400 {
            now += rnd(90) * S;
            let mut x = ev(&format!("s{}", rnd(5)), KINDS[rnd(13) as usize], now - rnd(4) * S);
            x.pid = Some(rnd(6) as u32 + 1);
            if rnd(2) == 0 {
                x.agent = Some(format!("g{}", rnd(4)));
            }
            if rnd(3) == 0 {
                x.background = Some(vec!["shell".into(); rnd(3) as usize]);
            }
            match rnd(12) {
                0 => e.on_process_exit(rnd(6) as u32 + 1, now),
                1 => answer(&mut e, vec![agent("s1", Status::Busy)], now - rnd(9) * S, now),
                2 => e.host = Host { on_ac: rnd(2) == 0, locked: rnd(2) == 0 },
                _ => e.on_event(&x, now),
            }
            e.poll(now);
            if let Some(d) = e.next_deadline() {
                assert!(d > now, "seed {seed}: deadline {d} is not after {now}");
            }
        }
        e.host = Host { on_ac: true, locked: false };
        let quiet = now;
        let mut steps = 0;
        while e.hold().system {
            let d = e.next_deadline().unwrap_or_else(|| panic!("seed {seed}: held without a deadline"));
            assert!(d > now && d - quiet < 125 * M, "seed {seed}");
            now = d;
            if e.poll(now).contains(&Effect::Query) {
                answer(&mut e, vec![], now, now);
            }
            steps += 1;
            assert!(steps < 100, "seed {seed}: too many wake-ups");
        }
    }
}
