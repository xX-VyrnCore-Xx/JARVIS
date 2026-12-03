# Agents

**Status:** Approved design baseline; delivery: 1/3 requirements implemented, 1 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M5.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-AGENTS-001 — Domains

System, Coding, Research, Automation, Productivity, Infrastructure, Security, Data, Creative, Business, Finance, Device, Monitoring, Knowledge and Generalist agents are capability profiles, not mandatory separate processes.

**Acceptance (TEST-AGENTS-001):** Registry exposes all 15 profiles with explicit tools and scopes.

### REQ-AGENTS-002 — Factory

Create permanent, temporary or customized agents from validated versioned manifests with objective, allowed tools, budget, context scope and expiry. Hierarchical delegation and peer review use bounded depth and concurrency.

**Acceptance (TEST-AGENTS-002):** Child cannot inherit privileges beyond intersection of parent and policy.

### REQ-AGENTS-003 — Coordination

Shared evidence references, isolated private contexts, conflict resolution by core, deterministic resource limits and evaluation of task outcomes.

**Acceptance (TEST-AGENTS-003):** Conflicting proposed writes are serialized or rejected using revisions.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M5 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
