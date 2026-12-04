# Knowledge engine

**Status:** Approved design baseline; delivery: 2/2 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M6.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-KNOWLEDGE-001 — Acquisition

Ingest authorized folders and external sources incrementally; hash, parse, chunk, classify, index and retain source provenance and timestamps. Treat content as untrusted.

**Acceptance (TEST-KNOWLEDGE-001):** Modified file reindexes only affected chunks; removed file disappears from retrieval.

### REQ-KNOWLEDGE-002 — Graph

Typed entities, predicates, temporal validity, confidence and source IDs; ontology versioning and conflict review. RAG returns cited chunks and bounded context.

**Acceptance (TEST-KNOWLEDGE-002):** Answer cites source IDs; contradictory sources are surfaced rather than invented resolution.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M6 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
