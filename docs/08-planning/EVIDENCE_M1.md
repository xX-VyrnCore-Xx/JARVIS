# M1 evidence log

Slice S1 (transport and request contract), 2026-12-01, same environment as [M0 evidence](EVIDENCE.md). Tests run with `cargo test -p jarvis-ipc` and as part of `scripts/check.sh`.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-COMMUNICATION-001 | `jarvis-ipc`: `test_communication_001_unauthenticated_and_incompatible_peers_rejected` (wrong token → PERMISSION_DENIED; incompatible major → INVALID_ARGUMENT; handshake skipped → handler never invoked), `test_communication_001_authenticated_peer_round_trip`, `test_communication_001_private_permissions` (dir 0700, token and socket 0600), `oversize_frame_is_rejected` | Peer-uid verification, Tokio integration, Windows pipe, REST/WebSocket for external clients not done |
| TEST-COMMUNICATION-003 | `test_communication_003_validate_rejects_bad_contract` (unknown major, expired deadline, missing deadline/request_id, effect without idempotency_key, spoofed actor_id), `test_communication_003_wire_format_matches_golden` (bytes in `protocols/envelope.v1.golden.hex` computed independently of the Rust code), responses carry status, retryable and trace_id | Streams with cancellation and sequence cursors not done; idempotency keys are required but not yet deduplicated (needs persistence, S2) |

Design notes: the actor is bound to the authenticated session and a different `actor_id` in the body is rejected; transport uses blocking std I/O in this slice (local choice, replaced when the Tokio core lands in S4); the contract is declared in `protocols/envelope.v1.proto` and mirrored with `prost` derive structs (no `protoc` needed).
