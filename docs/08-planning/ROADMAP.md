# Roadmap

**Status:** Approved design baseline; delivery: 1/1 requirements implemented ([roadmap](DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-ROADMAP-001 — Delivery

M0 Foundation; M1 System Core; M2 Cognitive Foundation; M3 Core Experience; M4 Voice & Perception; M5 Operational Intelligence; M6 Memory & Knowledge; M7 Autonomous Intelligence; M8 Complete Experience; M9 Connected Ecosystem; M10 Evolution & Spatial. Each milestone delivers a tested vertical slice.

**Acceptance (TEST-ROADMAP-001):** Milestone cannot close without evidence for applicable requirements and safety gates.

## Development plan

The milestone-by-milestone plan, slice order, exit gates and open risks are in the [development roadmap](DEVELOPMENT_ROADMAP.md). Gate: `cargo run -p jarvis-check -- milestone Mn`.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
