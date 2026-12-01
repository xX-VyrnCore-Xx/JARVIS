# Recovery

**Status:** Approved design baseline; delivery: 0/2 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M1.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-RECOVERY-001 — Incident

Detect anomalies, suspend suspect tasks, isolate workers, notify owner, preserve redacted audit evidence and enter safe mode.

**Acceptance (TEST-RECOVERY-001):** Injected repeated failures trigger quarantine and notification.

### REQ-RECOVERY-002 — Restore

Consistent SQLite backup via supported backup API, encrypted object backups, integrity manifest and tested restore. Checkpoint and compensate only known reversible operations; do not promise rollback of external effects.

**Acceptance (TEST-RECOVERY-002):** Restore fixture to clean profile and verify hashes, schema and task reconciliation.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M1 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
