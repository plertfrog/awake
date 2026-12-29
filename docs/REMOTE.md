# Remote sessions: design only

Nothing here is built. Awake opens no network port and contacts no server for this.

**Goal.** Let a Claude Code session on another computer (SSH, WSL, a dev box) hold this PC on, for example because the connection would drop.

**Shape.** The remote hook sends the same small `HookEvent`. The engine already treats events as untrusted input, so only the transport is new.

1. **SSH forwarding (preferred).** The user's own SSH connection forwards a local socket to Awake. SSH supplies encryption and authentication, and no port is opened.
2. **Direct connection.** A TLS listener on a chosen address, paired once with a code, with a key for each device.

**Rules for either.** Off by default. No cloud relay. Each device can be revoked. Events carry a counter against replay, an age limit and a rate limit. Remote sessions always expire, because no process handle exists. They show a separate surface and switch, and folder names are left out unless allowed.

**Still to decide.** How to notice a dead remote session quickly, and whether WSL should use a small Linux helper or call the Windows program directly.
