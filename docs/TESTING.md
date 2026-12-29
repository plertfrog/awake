# What was tested

State of 0.1.0 and the changes since, December 2026. One PC: Windows 11 Pro build 26300, x64, S3 sleep, 125 % scaling. Claude Code 2.1.358.

## Automated

| Command | Covers |
| --- | --- |
| `cargo test --lib` (25 tests) | Payload filtering, settings, hook planning, log limit, redaction, version compare, simulator scenarios |
| `cargo test --test engine` (17) | State machine on a virtual clock: many sessions, subagents, timers, late and lost events, battery, lock, 300 random event storms |
| `cargo test --test windows` (10) | Pipe, 60 hooks at once, broken clients, 8 MB and never-ending hook input, power requests, settings install, backup, removal, race, read-only file |

`cargo clippy` reports nothing. The 19 packages in `Cargo.lock` had no known vulnerability in the OSV database.

The simulator in **Diagnostics** runs 13 scenarios without Claude Code. `awake.exe --simulate report.txt` does the same.

## By hand, on real Windows

Claude Code was the real program, with a throwaway configuration folder and a local stand-in for the API. No account was used.

| Checked | Result |
| --- | --- |
| Turn, background shell, subagent, permission wait, resume, end | Followed correctly, also while Claude Code's own list said `idle` |
| Automatic hold, grace period, release | Seen in the execution state that Windows reports |
| Claude Code killed in mid-turn | Session dropped |
| Manual hold with display | Seen in the Windows execution state |
| Awake killed while holding | Windows released the hold; after restart manual was off and running sessions were found again |
| Second start | No second process |
| Shortcut already taken by another program | Reported in Settings |
| Approval window into a throwaway settings file | Backup made, hooks delivered events |
| Setup: install, upgrade while running, silent uninstall while running | Files, Start menu entry, startup entry and hooks removed; settings kept |
| Connect Claude Code in the setup program, with a throwaway settings folder | Approve: backup made, existing hook kept, 12 hooks added. Cancel, silent install and a broken settings file: file unchanged. Upgrade: not asked again. No settings folder: not offered |
| Release 0.1.0: workflow, checksums, attestations, update check | Checksums and attestations valid; the x64 program found the release |
| Settings pages in dark and light mode, tray menu | Looked right at 125 % |

## Measured

| | |
| --- | --- |
| Program size | 1.05 MB |
| Idle processor time | 0 ms in 46 s |
| Private working set | 1.5 MB |
| One hook, start to end | 9.4 ms median, 11.9 ms worst of 100 |

## Not tested

- That the PC really stays awake past its sleep timeout, and sleeps afterwards. Only the state Windows reports was checked.
- Real battery operation, a real lock and unlock, sleep and resume, and Modern Standby. The rules are unit-tested; the Windows notifications were not triggered.
- Hooks fired by a session inside the real Desktop app. The tests set the variable that marks a Desktop session. The state query was checked against a real Desktop session.
- The app and setup program on an ARM64 PC. GitHub's ARM64 runner passes all automated tests and CI builds the packages, but nobody has used them there.
- The interactive uninstall questions.
- High contrast, screen readers, other scaling factors, several monitors, and an Explorer restart.
- A real autostart after signing in, and running for days.
