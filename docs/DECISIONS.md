# Decisions

Findings marked *measured* come from Claude Code 2.1.358 on Windows 11, driven against a local stand-in for the API in December 2026.

## 1. Hooks plus `claude agents --json`

Neither source is enough alone.

- *Measured:* the listing says `idle` while a background shell still runs. Only the `Stop` hook lists background tasks.
- *Measured:* a killed session sends no `SessionEnd`. A process handle and the listing notice it.
- *Measured:* `SubagentStop` still lists the subagent that is stopping, so that list is ignored there.

Rejected: reading transcripts (private), watching CPU or windows (guesswork), and HTTP hooks (`SessionStart` does not support them, and they need an open port).

`PostToolBatch` is used instead of per-tool hooks, which would start a process for every tool call.

## 2. One hook set, filtered by surface

Desktop and terminal read the same `settings.json`. The hook reports which one it runs in, and Awake ignores the kind you switched off.

## 3. A background limit of 120 minutes

This was not in the brief. A forgotten dev server counts as a background task and would otherwise hold the PC forever.

## 4. Rust with the Win32 API directly

`windows-sys` only declares functions. A UI framework would cost tens of megabytes of memory and many dependencies for a tray icon and four pages. Native controls also bring keyboard use and screen reader support. The price is more `unsafe` code, kept in `src/win`.

The one undocumented call makes tray menus dark (`uxtheme` ordinals 135 and 136). If it is missing, menus stay light.

## 5. `PowerCreateRequest`

Chosen over `SetThreadExecutionState`, which belongs to a thread. A request belongs to a handle, shows its reason in `powercfg /requests`, and disappears with the process.

## 6. A named pipe

It has no network exposure, an access list for one user, and message boundaries. Window messages between threads carry no pointers, so a forged message is harmless.

## 7. Smaller choices

- Pause ends when Awake restarts, so it cannot be forgotten.
- The display may turn off while Windows is locked.
- A usage-limit stop counts as waiting for you.
- Tasks that Claude Code runs in the cloud do not hold this PC.
- A comment, duplicate key or odd shape in `settings.json` makes Awake refuse to edit it and offer the manual block.

## 8. Apache-2.0

| License | Result |
| --- | --- |
| MIT | Simplest, but silent on patents and trademarks |
| **Apache-2.0** | Permissive, with a patent grant, contribution terms and no trademark grant |
| GPL-3.0 | Would keep forks open, but limits reuse without a clear benefit here |

## 9. The name

"Awake" is also a PowerToys utility and at least one other Rust project. It is fine for private use. Choose a more distinct name before publishing widely.
