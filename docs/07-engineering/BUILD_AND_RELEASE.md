# Build and release

**Status:** Approved design baseline; delivery: 3/3 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-BUILD-RELEASE-001 — Build

Reproducible local pipelines with optional GitHub Actions; macOS .app and DMG; signing/notarization when credentials available. Windows/mobile packaging at M9.

**Acceptance (TEST-BUILD-RELEASE-001):** Clean checkout produces testable artifact; unsigned builds clearly identified.

### REQ-BUILD-RELEASE-002 — Update

Verify signed manifest and artifact hashes, compatibility, migrations and rollback/restore strategy; stage updates and require owner approval for significant changes.

**Acceptance (TEST-BUILD-RELEASE-002):** Tampered artifact rejected and previous version remains usable.

### REQ-BUILD-RELEASE-003 — Public hygiene

Public GitHub temporarily for Actions, later private; public history/forks cannot be recalled. Never place secrets or real user data in repo or CI artifacts.

**Acceptance (TEST-BUILD-RELEASE-003):** Scan history and release contents before publication.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
