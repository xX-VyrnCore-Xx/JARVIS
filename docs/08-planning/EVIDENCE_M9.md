# Evidence — M9 Connected Ecosystem

Actual commands run and results. Mutation checks are not run (owner's request, 2026-12-04).

## Slice S1 — device registry and pairing (REQ-DEVICES-001)

`crates/jarvis-devices` (migration 34: `dev_devices`, `dev_challenges`). A device asks to pair with its public key and stays `pending` until the owner approves it, for a limited time. To connect, it signs a fresh one-use challenge (ed25519, through `jarvis-security::provenance`); the private key never reaches the core. The crate decides who may connect and opens no port.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-DEVICES-001 | `test_devices_001_unpaired_or_revoked_device_cannot_connect`: an unknown device and a pending one get no challenge; only the owner approves (and only until a future time); an approved device connects; a replayed answer, another key's signature, a signature over another message, a late answer, an expired approval and a revoked device are all refused; a failed try spends the nonce; revocation also kills a challenge already issued and cannot be undone by approving again or by asking again; malformed requests are refused without echoing the value | No private encrypted transport, no VPN/overlay support and no listener exist, so nothing has connected over a network. The registry stores no encryption key for the cache. Exposure of any port needs the owner's approval |

### Commands run
`cargo test -q -p jarvis-devices` (1 test passes); `cargo test -q -p jarvis-store` (22 pass, migration 34 applies); `cargo clippy -q -p jarvis-devices --all-targets -- -D warnings` (clean). The full `scripts/check.sh` is run once at the end of M9.

## Slice S2 — sync with conflicts and cursors (REQ-DEVICES-002)

`crates/jarvis-devices/src/sync.rs` (migration 35: `dev_sync`, `dev_sync_log`, `dev_cursors`). The core holds the authoritative revision of each item (`session/`, `task/`, `preference/` keys). A write names the revision the device last saw; a stale one is a conflict, returns what the core holds and changes nothing. Each accepted change gets a cursor; a device acknowledges what it applied and resumes from there. Only approved devices sync, and values that look like secrets are refused (a handoff carries a reference).

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-DEVICES-002 | `test_devices_002_concurrent_changes_report_conflict_and_reconnect_resumes_from_cursor`: two devices writing on revision 0 (first wins, second gets a conflict with the core's value, nothing changes); retry on the learned revision works and a stale one conflicts again; a device that applied only the first change gets exactly the missed changes in order after reconnecting, none twice, and nothing once it has acknowledged them; the acknowledged cursor never moves backwards; the limit applies; unknown and revoked devices are refused; malformed keys, oversized values and a secret are refused without echoing it, and a reference is accepted | No encrypted cache on the device side exists, no continuity handoff flow, and items are not yet fed from real sessions or tasks of the core: the sync store is only exercised through its own API. Same missing transport as S1 |

### Commands run
`cargo test -q -p jarvis-devices -p jarvis-store` (2 device tests and 22 store tests pass); `cargo clippy -q -p jarvis-devices --all-targets -- -D warnings` (clean).
