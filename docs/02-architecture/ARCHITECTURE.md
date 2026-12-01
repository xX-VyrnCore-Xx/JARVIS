# System architecture

**Status:** Approved design baseline; delivery: 0/3 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M1.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-ARCHITECTURE-001 — Topology

Hybrid modular Rust core with supervised native Python and Swift processes; optional containers. Single host first, deployable boundaries for later distribution. UI is not required for core operation.

**Acceptance (TEST-ARCHITECTURE-001):** Terminate UI; a permitted background task completes; terminate worker; core remains available.

### REQ-ARCHITECTURE-002 — Boundaries

Core owns authoritative state, scheduling, policy and execution authorization. Cognitive workers propose actions; gateways perform external I/O; persistence is accessed through repositories. Enforce least privilege outside model context.

**Acceptance (TEST-ARCHITECTURE-002):** Worker cannot execute a privileged tool by bypassing the core authorization interface.

### REQ-ARCHITECTURE-003 — Extension

Versioned plugin SDK, capability registry and dynamic discovery. Extensions are inactive until validated and approved.

**Acceptance (TEST-ARCHITECTURE-003):** Reject incompatible plugin manifest and preserve existing runtime.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M1 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

## Logical topology
```mermaid
flowchart TD
  UI[Tauri UI] --> Core[Rust Core]
  Core --> Policy[Deterministic policy]
  Core --> Cog[Python cognitive worker]
  Cog --> Core
  Core --> Data[(SQLite and local objects)]
  Policy --> Exec[Restricted execution gateway]
  Exec --> Native[Native adapters]
  Exec --> Cloud[Provider and connector gateways]
  Emergency[Independent emergency controller] --> Exec
```
Core is the authoritative control plane; no external model or worker receives ambient credentials. The policy decision and effect dispatch must be bound to the same canonical parameters. The emergency controller must operate if the cognitive runtime is unavailable.
