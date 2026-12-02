# Design system

**Status:** Approved design baseline; delivery: 0/2 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M3.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-DESIGN-SYSTEM-001 — Visual identity

Proprietary minimal professional futuristic design using dark surfaces, blue/cyan accents, configurable themes and CSS design tokens. React/TypeScript accessible primitives.

**Acceptance (TEST-DESIGN-SYSTEM-001):** Theme changes preserve contrast and layout; no default sidebar on core screen.

### REQ-DESIGN-SYSTEM-002 — Accessibility

Keyboard navigation, screen reader labels, captions, contrast, reduced motion, text scaling and voice alternatives.

**Acceptance (TEST-DESIGN-SYSTEM-002):** Automated accessibility checks plus manual keyboard and screen reader smoke test.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M3 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
