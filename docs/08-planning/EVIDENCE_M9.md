# Evidence — M9 Connected Ecosystem

Actual commands run and results. Mutation checks are not run (owner's request, 2026-12-04).

## Slice S1 — device registry and pairing (REQ-DEVICES-001)

`crates/jarvis-devices` (migration 34: `dev_devices`, `dev_challenges`). A device asks to pair with its public key and stays `pending` until the owner approves it, for a limited time. To connect, it signs a fresh one-use challenge (ed25519, through `jarvis-security::provenance`); the private key never reaches the core. The crate decides who may connect and opens no port.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-DEVICES-001 | `test_devices_001_unpaired_or_revoked_device_cannot_connect`: an unknown device and a pending one get no challenge; only the owner approves (and only until a future time); an approved device connects; a replayed answer, another key's signature, a signature over another message, a late answer, an expired approval and a revoked device are all refused; a failed try spends the nonce; revocation also kills a challenge already issued and cannot be undone by approving again or by asking again; malformed requests are refused without echoing the value | No private encrypted transport, no VPN/overlay support and no listener exist, so nothing has connected over a network. The registry stores no encryption key for the cache. Exposure of any port needs the owner's approval |

### Commands run
`cargo test -q -p jarvis-devices` (1 test passes); `cargo test -q -p jarvis-store` (22 pass, migration 34 applies); `cargo clippy -q -p jarvis-devices --all-targets -- -D warnings` (clean). The full `scripts/check.sh` is run once at the end of M9.
