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

## Slice S3 — delegation and offline rules (REQ-DEVICES-003)

`crates/jarvis-devices/src/delegation.rs` (migration 36: `dev_grants`, `dev_results`). The owner hands an approved device a grant for one capability the device offers: a short scope, at most 24 hours, at most 100 uses. The device returns results signed with its own key; each spends a use and is judged by the grant's time when it was produced, so work done offline is reconciled on reconnect, but never for a device revoked in the meantime. `route` decides what a device may do right now: local capabilities run with or without the core; a core-only operation without the core is refused with the reason and is never queued.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-DEVICES-003 | `test_devices_003_offline_client_cannot_dispatch_core_only_operation_and_says_why`: offline, a local capability routes locally and a core-only operation is refused with `CAPABILITY_UNAVAILABLE` and a message that the host is unreachable and nothing was queued; grants are refused for non-owners, unknown devices, capabilities the device lacks, bad time or use limits, and a secret in the scope; results are accepted only with the device's own signature over the exact output, for its own grant, with no secret, within the grant's time, and until the uses run out (`RESOURCE_EXHAUSTED`); a result made during a grant but delivered after it ended is accepted, one made outside it is not, and a revoked device's late result is refused | No device agent runs anything: results are produced by the test. The offline cache does not exist, nor the reconciliation of core state (only of grant results), nor a real notion of "host unreachable" (the caller passes it in). The grants are not wired to the daemon's IPC or to the task runner. Same missing transport as S1 |

### Commands run
`cargo test -q -p jarvis-devices -p jarvis-store` (3 device tests and 22 store tests pass); `cargo clippy -q -p jarvis-devices --all-targets -- -D warnings` (clean).

## Slice S4 — capability negotiation (REQ-PLATFORMS-001)

`crates/jarvis-devices/src/platform.rs`. Six operations that need a native adapter (screen capture, accessibility, background run, keychain, notifications, microphone) are judged on two tests: the platform supports it by design (macOS fully; Windows later; no promise of background execution or screen control on iOS and Android, as the specification says) and the adapter is present in the build. An operation failing either is left out of `offered()` and refused by `check()` with `CAPABILITY_UNAVAILABLE` and a reason naming the platform or the missing adapter; an unknown operation is `INVALID_ARGUMENT`.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-PLATFORMS-001 | `test_platforms_001_capability_negotiation_hides_unsupported_operation_and_reports_reason`: macOS with all adapters offers all six; removing one adapter hides exactly that operation and names it; iOS and Android hide screen, accessibility and background even with every adapter, with the platform and "no promise" in the reason; Windows with no adapters offers nothing and says the adapters are not installed; an exhaustive check over every platform and every one of the 64 adapter sets confirms that what is offered is exactly what checks out and every hidden operation has a reason naming it | The table is code, not read from the real adapters: no adapter is detected at run time, and the daemon and the interface do not call the negotiation yet. Only macOS has any adapter at all, and none of these were measured on a Windows, iOS or Android device |

### Commands run
`cargo test -q -p jarvis-devices` (4 tests pass); `cargo clippy -q -p jarvis-devices --all-targets -- -D warnings` (clean).

## Slice S5 — versioned state for a spatial client (REQ-PLATFORMS-002)

`crates/jarvis-devices/src/spatial.rs`. The core publishes the synced items as one document with a schema version (1, and 2 which only adds `kind` and `generated_at`), readable by an approved device that offers `spatial.view`. `MockClient` is the prototype: it takes only documents and change records (it has no access to the store), builds a scene of anchors, ignores fields it does not know, refuses a schema it does not know and keeps the scene it had when a document is refused, and follows the change feed without letting an old revision replace a newer one.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-PLATFORMS-002 | `test_platforms_002_a_spatial_client_consumes_versioned_state_without_changing_the_core`: every device-related table is fingerprinted before and after exporting both versions and is identical; the client builds the same scene from version 1 and version 2; schema 3, a missing schema, garbage and an item without a revision are refused and the earlier scene survives; after two more writes the client, fed only the change feed (also delivered twice and with an old record), ends with the same scene and cursor as a fresh read; the core refuses an unpublished schema, an unknown or revoked device and one that does not offer `spatial.view` | The client is a mock inside the test crate: there is no RealityKit or OpenXR client, no real rendering, and no transport. The state covers only the synced items (sessions, tasks and preferences written through the sync store), not live core events. REQ-SPATIAL-900 (the spike and its document) belongs to M10 |

### Commands run
`cargo test -q -p jarvis-devices` (5 tests pass); `cargo clippy -q -p jarvis-devices --all-targets -- -D warnings` (clean).

## Closure

Full regression: `scripts/check.sh` ran once after S5 and ended with exit 0 (all Rust, TypeScript and documentation checks). The five M9 requirements stay `partial`; [ADR-018](../09-decisions/ADR-018.md) (Proposed, waiting for the owner) carries them and the thirty-one earlier ones to M10. A hands-on checklist for what needs a real device is in [CHECKLIST_REAL_DEVICE.md](CHECKLIST_REAL_DEVICE.md).
