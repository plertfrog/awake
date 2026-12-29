# Security and privacy

## What Awake sees

Claude Code hands each hook a payload that can include your prompt, tool data and Claude's reply. The hook process reads that stream and keeps only:

- event type, session id, subagent id
- the last part of the folder name
- types and number of background tasks, number of schedules
- Desktop or terminal, process id, configuration folder, time

Everything else is skipped while reading and is never stored, logged or sent. Awake never opens transcripts. Session titles come from `claude agents --json` and stay in memory. They can contain words from your prompt, because Claude Code makes them.

## What is stored

Settings, and a log of at most 256 KB with event types and shortened session ids. **Save report** replaces user names, paths and ids unless you choose otherwise. There is no telemetry.

## Network

One request, only when you press **Check for updates**: GitHub's latest-release address, over HTTPS. Awake never downloads or installs anything. Builds without a configured repository make no request at all.

## Protections

| Risk | Protection |
| --- | --- |
| Another user or computer sends fake events | The pipe admits only your account and rejects remote clients |
| Oversized or malformed events | 16 KB limit, strict validation, bounded session count |
| A hook disturbs Claude | No output, always exit code 0, 1.2 second limit |
| Awake damages Claude's settings | Preview, approval, backup, atomic replace, read-back, refusal when unsure |
| Settings change while you decide | Nothing is written |
| A fake `claude.exe` is run | Only known install locations are run, with fixed arguments |

Programs running as you can already control your session. Awake does not defend against them; the worst they gain here is keeping the PC on.

Backups named `settings.json.awake-backup-*` contain whatever your settings contain, including any secrets. They stay in the same folder and are not deleted automatically.

Organisation-managed Claude settings are read for diagnostics and never changed.

## Reporting a problem

Until the project has a public home, contact the maintainer directly. After publishing, enable GitHub's private vulnerability reporting.
