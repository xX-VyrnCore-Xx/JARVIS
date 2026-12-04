# Connected devices

**Status:** Approved design baseline; delivery: 0/3 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M9.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-DEVICES-001 — Pairing

Device Registry tracks identity, key, capabilities, owner approval, expiry and revocation. Private encrypted connection with strong authentication; VPN/overlay support, no public port by default.

**Acceptance (TEST-DEVICES-001):** Unpaired or revoked device cannot connect.

### REQ-DEVICES-002 — Sync

Core authoritative; sync session/task/preference revisions with conflict detection, cursor-based events and encrypted minimal cache. Continuity handoff transfers references not secrets.

**Acceptance (TEST-DEVICES-002):** Concurrent changes report conflict; reconnect resumes from cursor.

### REQ-DEVICES-003 — Delegation

Authorized device agents execute local capabilities, with core-issued bounded grants and signed results. Offline degraded mode offers cache and available local functions; reconnect reconciles before effects.

**Acceptance (TEST-DEVICES-003):** Offline client cannot dispatch core-only operation and clearly reports unavailable host.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M9 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
