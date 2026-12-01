# M1 evidence log

Slice S1 (transport and request contract), 2026-12-01, same environment as [M0 evidence](EVIDENCE.md). Tests run with `cargo test -p jarvis-ipc` and as part of `scripts/check.sh`.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-COMMUNICATION-001 | `jarvis-ipc`: `test_communication_001_unauthenticated_and_incompatible_peers_rejected` (wrong token → PERMISSION_DENIED; incompatible major → INVALID_ARGUMENT; handshake skipped → handler never invoked), `test_communication_001_authenticated_peer_round_trip`, `test_communication_001_private_permissions` (dir 0700, token and socket 0600), `oversize_frame_is_rejected` | Peer-uid verification, Tokio integration, Windows pipe, REST/WebSocket for external clients not done |
| TEST-COMMUNICATION-003 | `test_communication_003_validate_rejects_bad_contract` (unknown major, expired deadline, missing deadline/request_id, effect without idempotency_key, spoofed actor_id), `test_communication_003_wire_format_matches_golden` (bytes in `protocols/envelope.v1.golden.hex` computed independently of the Rust code), responses carry status, retryable and trace_id | Streams with cancellation and sequence cursors not done; idempotency keys are required but not yet deduplicated (needs persistence, S2) |

Design notes: the actor is bound to the authenticated session and a different `actor_id` in the body is rejected; transport uses blocking std I/O in this slice (local choice, replaced when the Tokio core lands in S4); the contract is declared in `protocols/envelope.v1.proto` and mirrored with `prost` derive structs (no `protoc` needed).

## Slice S2 — persistence (`cargo test -p jarvis-store`, 13 tests, run 3× without flakes)

| Test ID | Evidence | Gap (why not `implemented`) |
|---|---|---|
| TEST-DATA-001 | `test_data_001_pragmas_wal_fk_busy_timeout` (WAL, foreign_keys=1, busy_timeout=5000), `test_data_001_foreign_keys_enforced_and_failed_write_rolls_back`, `test_data_001_concurrent_readers_and_writer` (2 writers x 100 commits, 4 readers, no lock errors, counts never decrease, final 200), `test_data_001_crash_recovery_preserves_committed_records` (child process SIGKILLed after >=150 acknowledged commits; reopen recovers, every acknowledged row present, integrity_check and foreign_key_check clean), `test_data_001_databases_logs_and_weights_are_forbidden` (gate rejects tracked .db/.log/.gguf/keys; `.gitignore` extended) | Objects are stored plaintext in the database; encrypted/protected object storage is slice S7. Crash test kills the process, not the OS/power |
| TEST-DATA-002 | `test_data_002_schema_matches_spec` (all spec tables present, `schema_migrations` at latest), `test_data_002_migration_on_copied_fixture_preserves_references_and_rolls_back` (v1 fixture with sessions, tasks, memories, edges migrated on a copy to v2: counts and FK/integrity intact, new unique idempotency index enforced, rolled back to v1, original untouched), `test_data_002_failed_migration_is_atomic`, `test_data_002_newer_database_is_refused`, `test_data_002_restore_from_backup` (VACUUM INTO snapshot, damage live data, restore, verify) | none beyond the S2 schema; later migrations are added as needed |
| TEST-DATA-003 | `test_data_003_delete_source_purges_index` (deleted source leaves zero index rows), `test_data_003_rebuild_is_deterministic_and_repairs_damage` (digest identical after rebuild and after deliberate damage) | The derived index is a term index; the embedded vector index library is a pending benchmark decision (REQ-TECH-STACK-002); graph is typed edge tables only, no traversal API yet |

Design notes: single writer = one connection behind a mutex using BEGIN IMMEDIATE; readers are separate read-only connections. Timestamps are UTC Unix ms; ids are UUIDv4 from the OS entropy source. Migration 2 adds `tasks.idempotency_key` with a per-session unique index for request deduplication in a later slice. Storage errors are mapped to typed errors without leaking SQL or paths.

## Slice S3 — events (`cargo test -p jarvis-store`, 21 tests; migration 3 adds outbox retry state, `consumed` dedup table, event kind/created_at)

| Test ID | Evidence | Gap |
|---|---|---|
| TEST-COMMUNICATION-002 | `test_communication_002_replayed_duplicate_event_has_effect_once` (event replayed twice plus a direct duplicate delivery: consumer effect and its table row occur once), `..._crash_between_effect_and_ack_is_absorbed` (effect committed, outbox never acked, redelivered after "restart", effect still once), `..._sequences_are_contiguous_per_aggregate_under_concurrency` (4 threads, aggregate sequence exactly 1..100, no orphan events without outbox row), `..._publish_is_atomic_with_caller_state` (failed state change leaves no event), `..._failure_rolls_back_effect_and_retries_with_backoff` (100 ms, 200 ms doubling, injected clock), `..._retry_is_bounded_and_dead_letters_block_only_their_aggregate` (exactly max_attempts tries, dead letter kept, other aggregates flow, revive restores order), `..._partial_failure_does_not_reapply_to_successful_consumer` | Exactly-once holds for effects inside the database transaction; external effects must be idempotent using the event id. Delivery is pull-based `dispatch`; no background relay loop or NATS adapter yet (S4 runtime) |

Mutation check (not committed): disabling the dedup lookup made 3 tests fail; disabling per-aggregate blocking made the ordering test fail; both restored. Error details from consumers are dropped, not stored (redaction).
