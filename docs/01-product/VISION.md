# Product vision

**Status:** Approved design baseline; delivery: 2/2 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-VISION-001 — Identity

A private single-owner digital companion combines assistant, device control, specialist agents and an evolving persistent identity. Build from scratch; no legacy code. Proprietary orchestration may use established libraries.

**Acceptance (TEST-VISION-001):** Switch providers without changing identity or losing session context.

### REQ-VISION-002 — Goals

Support daily assistance, productivity, development, infrastructure and proactive supervised goals. Experimental evolution is permitted only through reviewed changes.

**Acceptance (TEST-VISION-002):** Demonstrate a conversation and a supervised task without provider-specific identity.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
