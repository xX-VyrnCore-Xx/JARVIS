# Memory engine

**Status:** Approved design baseline; delivery: 1/4 requirements implemented, 1 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M6.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-MEMORY-001 — Types

Working, short-term, episodic, semantic, procedural, personal, prospective, identity and knowledge memory. Logical categories share storage; working context may be ephemeral.

**Acceptance (TEST-MEMORY-001):** All nine types have schema, access and retention metadata.

### REQ-MEMORY-002 — Ingestion

Classify candidate memories by relevance, provenance, confidence, sensitivity and scope; deduplicate; reject secrets and unauthorized sources. Consolidate with source links and temporal validity; contradictory entries preserved as alternatives until resolved.

**Acceptance (TEST-MEMORY-002):** New preference supersedes old without silently deleting history.

### REQ-MEMORY-003 — Retrieval

Hybrid text/vector search, graph relations, temporal ranking and context budget. Isolated agent contexts with policy-scoped shared memory.

**Acceptance (TEST-MEMORY-003):** Cross-scope retrieval fails; deleted item cannot appear in results.

### REQ-MEMORY-004 — Control

Dashboard supports search, correction, export, deletion, provenance and retention policies. Cascade deletion to derived indexes and expire backups according to configured policy.

**Acceptance (TEST-MEMORY-004):** Delete a memory and verify source, index and cache handling; document backup expiry.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M6 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
