# Awake

A small Windows 11 tray app that stops the PC from going to sleep, either because you said so or because [Claude Code](https://code.claude.com/docs) is still working.

- **Manual:** left-click the tray icon. Right-click for a time limit or to keep the display on too.
- **Automatic:** Awake holds the PC on while any local Claude Code session works, runs subagents or background tasks, or waits for your answer. When everything has finished, it lets the PC sleep again.

One 1 MB program with no runtime to install. It needs no administrator rights, sends no telemetry and uses no CPU while idle. Not affiliated with Anthropic, and not related to PowerToys Awake.

![The General page of the settings window](docs/settings-light.png)

## Install

Download from [Releases](https://github.com/plertfrog/awake/releases/latest) (`x64` for most PCs, `arm64` for Windows on ARM), then either:

- run the `setup.exe` file, which installs for your user only, or
- unzip the portable version anywhere and start `awake.exe`. It keeps its settings in `awake-data` beside the program.

The files are not code-signed, so Windows SmartScreen may warn about them. Compare the SHA-256 value with `SHA256SUMS.txt`.

## Connect Claude Code

Awake learns about sessions through Claude Code [hooks](https://code.claude.com/docs/en/hooks). It never adds them without your approval:

1. Leave **Connect Claude Code** ticked in the setup program, or open **Settings > Claude Code > Set up or repair** at any time.
2. Read the exact change. **Cancel** is the default button.
3. Choose **Make this change**. The old `settings.json` is backed up beside the original first.

**Remove** takes out only Awake's entries. **Copy for manual setup** gives you the block to paste yourself. You need Claude Code 2.1.335 or newer.

The Desktop app is on by default. Terminal and editor sessions are a separate switch.

### The Claude Desktop app has a similar setting

Claude Desktop can keep the computer awake while Claude works. If that is on, it holds the PC independently, so the PC can stay on longer than Awake asks. Awake adds terminal sessions, a limit on waiting for you, a failsafe, manual mode and a view of the reasons. To let Awake alone decide, turn the Desktop setting off. Awake never changes it.

## Time limits

| Limit | Default | Meaning |
| --- | --- | --- |
| Grace period | 2 min | Stay on after all work has finished |
| Waiting for you | 20 min | Give up after Claude asked something |
| No activity | 30 min | Check, then give up, if a working session goes silent |
| Background only | 120 min | Give up on a session that holds only through background tasks |

Limits only release the PC. They never stop Claude or its tasks.

## Build

You need [Rust](https://rustup.rs) 1.90 or newer with the Visual Studio C++ build tools, and [Inno Setup 6](https://jrsoftware.org/isdl.php) for the setup program.

```powershell
cargo test
cargo build --release
.\scripts\package.ps1              # x64, into dist\
.\scripts\package.ps1 -Arch arm64  # needs the ARM64 C++ build tools
```

## Documents

- [Limitations](docs/LIMITATIONS.md): read this first if something surprises you
- [Security and privacy](docs/SECURITY.md)
- [Architecture](docs/ARCHITECTURE.md) and [decisions](docs/DECISIONS.md)
- [What was tested](docs/TESTING.md)
- [Remote sessions, a design only](docs/REMOTE.md)
- [Releasing and code signing](docs/RELEASING.md)

## License

[Apache-2.0](LICENSE). Third-party notices are in [THIRD-PARTY.txt](THIRD-PARTY.txt).
