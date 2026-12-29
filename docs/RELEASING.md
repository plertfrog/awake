# Releasing

1. Update `version` in `Cargo.toml` and run `cargo check` to update `Cargo.lock`.
2. If dependencies changed, update `THIRD-PARTY.txt`.
3. Commit, then push a tag such as `v0.2.0`.
4. The release workflow tests, builds x64 and ARM64, and creates a **draft** release with checksums. Public repositories also get a build provenance attestation.
5. Test the files, then publish the draft by hand.

For a local build, set `AWAKE_REPOSITORY` to `owner/name` first, or the update check stays off.

## Code signing

Nothing is signed yet. `package.ps1 -SignCommand '... $f'` signs the program, the setup program and the uninstaller.

| Option | Notes |
| --- | --- |
| Azure Artifact Signing (formerly Trusted Signing) | Paid monthly and works in CI. Eligibility depends on country and identity checks |
| SignPath Foundation | Free for accepted open source projects. The certificate names the foundation |
| Certificate from a certificate authority | Paid yearly. The key must live in hardware or a cloud service |
| Self-signed | No use to other people |

SmartScreen reputation still builds up over time after signing. Check current prices and terms before choosing.
