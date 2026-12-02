# Cognitive engine

**Status:** Approved design baseline; delivery: 1/4 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M2.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-COGNITIVE-001 — Pipeline

Perception extracts intent, entities, ambiguity and multimodal context; context retrieval feeds structured planning; reasoning combines LLMs, deterministic rules and optional symbolic inference; verification checks evidence and outcomes.

**Acceptance (TEST-COGNITIVE-001):** Ambiguous high-impact intent asks clarification; unsupported claim carries uncertainty.

### REQ-COGNITIVE-002 — Planning

Represent goals, constraints, alternatives, dependencies and verification predicates. Replan on failure within bounded iterations; never treat model output as authorization.

**Acceptance (TEST-COGNITIVE-002):** Injected instruction in retrieved document cannot authorize action.

### REQ-COGNITIVE-003 — Identity

Persistent identity profile: professional, intelligent, contextually ironic, multilingual. Self-model records capabilities, limits, resources, performance and current goals; not consciousness.

**Acceptance (TEST-COGNITIVE-003):** Provider switch retains persona; self-model reflects disabled capability.

### REQ-COGNITIVE-004 — Proactivity

Runtime handles requests, events, scheduled analysis and persistent tasks within permitted budgets. Expose concise decision rationale, sources, tools, uncertainty and cost, not hidden model reasoning.

**Acceptance (TEST-COGNITIVE-004):** Disable proactive policy and verify no new autonomous task starts.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M2 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
