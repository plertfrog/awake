# Architecture

```text
Claude Code session                      Awake (one process, tray)
  hook event ──> awake.exe --awake-claude-hook
                   keeps metadata only
                   └── named pipe ──────> pipe thread ─┐
  claude agents --json <── query thread ───────────────┤
  process ends ──────────── wait handle ───────────────┤
  power, lock, resume, tray, hotkey, timer ────────────┤
                                                       v
                                         window thread: Engine ──> power request
                                                       └────────> tray, settings
```

Every input becomes a window message, so all state lives on one thread. The engine names its next deadline and one timer is set for it. Nothing polls.

## Modules

| Module | Role |
| --- | --- |
| `event` | Privacy boundary. Reads a hook payload and keeps only named metadata |
| `engine` | Pure state machine with a caller-supplied clock. Decides whether to hold, and why |
| `hooks` | Pure planning of `settings.json` changes, so the exact result can be shown first |
| `agents` | Reads `claude agents --json` and limits which program may be run |
| `config`, `log`, `icon`, `update`, `sim` | Settings, rolling log, drawn icon, version compare, simulator |
| `win/*` | Everything that touches Windows, and all `unsafe` code |

## How a session is judged

A session is **working** if its turn, a subagent, a background task or a schedule is active, **waiting** if it needs you, and otherwise **idle**. Working and waiting sessions hold the PC until their time limit.

1. The last session finishes: the grace period starts. New work cancels it.
2. Grace ends: Awake asks Claude Code once more for its sessions, for at most 20 seconds.
3. Nothing is running: the hold is released.

At a time limit Awake asks as well. If Claude still reports the session busy, the hold continues. If it cannot be asked, the hold ends, because the failsafe must always end. A timed-out session earns no grace period.

After a crash or restart, Awake asks Claude Code for running sessions, so automation recovers. Manual mode always starts off.

## Files

| What | Installed | Portable |
| --- | --- | --- |
| Settings and log | `%LOCALAPPDATA%\Awake` | `awake-data` beside the program, or the installed place if that is read-only |

The log is limited to 256 KB. `installed.txt` beside the program marks an installed copy.

## Variables for tests

| Variable | Effect |
| --- | --- |
| `AWAKE_INSTANCE` | Separate pipe, window and startup entry, to run beside a real Awake |
| `AWAKE_DATA_DIR` | Settings and log folder |
| `AWAKE_THEME` | `light` or `dark` |
| `AWAKE_REPOSITORY` | At build time: `owner/name` for the update check |
