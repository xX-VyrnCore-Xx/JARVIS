# Communication and contracts

**Status:** Approved design baseline; delivery: 3/3 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M1.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-COMMUNICATION-001 — Transport

Use authenticated local IPC (Unix socket on macOS, named pipe candidate on Windows), typed APIs/gRPC where useful, Protocol Buffers for cross-process contracts. REST/OpenAPI and Server-Sent Events for authorized external clients (owner decision D9, 2026-12-02: SSE instead of WebSocket; the description is [local-api.openapi.json](local-api.openapi.json)).

**Acceptance (TEST-COMMUNICATION-001):** Reject unauthenticated IPC peer and incompatible major version.

### REQ-COMMUNICATION-002 — Events

Internal event bus with durable SQLite outbox, at-least-once delivery, per-aggregate sequence, consumer deduplication and bounded retry; optional NATS adapter later.

**Acceptance (TEST-COMMUNICATION-002):** Replay duplicate event; consumer effect occurs once.

### REQ-COMMUNICATION-003 — Contract

Every request has request_id, schema_version, actor_id, deadline and idempotency_key for effects. Responses include status, error code, retryable and trace_id; streams support cancellation and sequence cursors.

**Acceptance (TEST-COMMUNICATION-003):** Contract tests reject unknown major versions and expired deadlines.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M1 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

## Proposed v1 wire contract
These endpoint names are a baseline proposal; the request/response envelope and error codes are now pinned by contract tests (`protocols/envelope.v1.proto`, `protocols/envelope.v1.golden.hex`, `protocols/error-codes.v1.txt`); the resource-style REST paths below remain proposals; the local HTTP API that exists today is RPC-style (`POST /v1/call`, `GET /v1/events`) and is described in [local-api.openapi.json](local-api.openapi.json). Breaking changes require a new major version.

| Method | Path | Purpose | Scope |
|---|---|---|---|
| POST | /v1/tasks | Create goal | task:create |
| GET | /v1/tasks/{id} | Read status | task:read |
| POST | /v1/tasks/{id}/cancel | Request cancellation | task:cancel |
| POST | /v1/approvals/{id}/decision | Approve exact action | approval:decide |
| GET | /v1/events | Server-Sent Events stream (implemented, see the OpenAPI description) | event:read |
| GET | /v1/capabilities | Enumerate capabilities | capability:read |

Example request (synthetic):
```json
{"schema_version":1,"request_id":"req-demo","idempotency_key":"demo-1","goal":"List files in approved fixture","deadline":"2030-01-01T12:00:00Z"}
```
Actor identity comes from authenticated transport, never an untrusted body field. Response:
```json
{"task_id":"task-demo","state":"QUEUED","revision":1,"trace_id":"trace-demo"}
```
Error envelope: `{ "code": "PERMISSION_DENIED", "retryable": false, "trace_id": "trace-demo", "message": "Scope not granted" }`. Map invalid arguments to 400, unauthenticated to 401, denied to 403, missing resource to 404, revision conflict to 409, exhausted quota to 429 and unavailable service to 503. Do not retry 403. Event envelope includes event_id, aggregate_id, sequence, type, schema_version, occurred_at and redacted payload. Resume with last acknowledged cursor; resync snapshot if cursor expired.
```mermaid
sequenceDiagram
 participant U as UI
 participant C as Core
 participant P as Policy
 participant E as Executor
 U->>C: Create task
 C->>P: Evaluate canonical action
 P-->>C: Approval required or allowed
 C-->>U: Approval request if required
 U->>C: Bound approval
 C->>E: Scoped execution grant
 E-->>C: Verified result or uncertain outcome
 C-->>U: Durable status event
```
