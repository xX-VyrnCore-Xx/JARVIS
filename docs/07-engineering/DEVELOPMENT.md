# Engineering workflow

**Status:** Approved design baseline; delivery: 2/2 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-DEVELOPMENT-001 — Repository

Monorepo with apps, crates, services, packages, native, protocols, plugins, connectors, skills, models, config, migrations, tests, evals, scripts, infra, docs and .github; create source directories progressively.

**Acceptance (TEST-DEVELOPMENT-001):** M0 workspace builds using documented commands.

### REQ-DEVELOPMENT-002 — Practices

Plan against requirements, small vertical slices, review architecture/security changes, format/lint/typecheck, tests and docs-as-code. Public temporarily; only synthetic fixtures, no personal data, secrets, logs or model weights.

**Acceptance (TEST-DEVELOPMENT-002):** Secret scan and doc link validation gate commits/releases.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
