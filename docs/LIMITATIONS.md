# Limitations

## Windows

- Awake prevents automatic sleep only. Choosing Sleep, closing the lid or pressing the power button still works, and so does a critical battery.
- On Modern Standby PCs running on battery, Windows ends such requests about 5 minutes after the sleep timeout. No app can prevent that.
- Company policy can override keep-awake requests.

## Claude Code

- Cloud sessions, including Claude Code Projects by default, do not run on this PC and do not hold it.
- Sessions inside WSL or over SSH run on another system. Their hooks do not reach Awake.
- A session that started before the hooks were installed, or before Awake, is found by asking Claude Code. Until its first event Awake cannot tell Desktop from terminal, so it counts either way.
- Claude Code gives no event at the moment you approve a prompt. Awake learns of it when the tool finishes. If a waiting session timed out, that can take up to 5 minutes.
- Hooks turned off by `disableAllHooks`, by policy, or in a session started with other settings leave only the slower query.
- If Claude Desktop's own keep-awake setting is on, it holds the PC independently of Awake.
- The hooks contain the program's path. After moving a portable copy, use **Set up or repair**. After deleting it without **Remove**, Claude Code reports a failing hook on each event but keeps working.
- Extra configuration folders are used if they are listed in settings.

## Installation

- Files are not signed yet, so SmartScreen may warn.
- A silent install never adds the Claude hooks, because nobody could approve the change. The setup program offers them only if the Claude Code settings folder exists.
- A silent uninstall removes Awake's Claude hooks without asking, with a backup, because they would fail without the program. A normal uninstall asks.
- The interface is in English.
