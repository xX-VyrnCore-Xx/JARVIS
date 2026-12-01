# Privacy and data gateway

**Status:** Approved design baseline; delivery: 0/2 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M1.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-PRIVACY-001 — Classification

Classify public, internal, confidential, restricted; deny restricted cloud transfer by default. Minimize context, redact sensitive fields, apply provider-specific policy and record transfer metadata without payload secrets.

**Acceptance (TEST-PRIVACY-001):** Secret canary never appears in cloud request or logs.

### REQ-PRIVACY-002 — User control

Explicit permissions for mic, screen, folders and connectors; revoke access, export/delete data and configure retention. Encrypt sensitive data using vetted libraries and native key storage; WAL alone is not encryption.

**Acceptance (TEST-PRIVACY-002):** Revoked connector cannot fetch; encrypted backup restores only with authorized key.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M1 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
