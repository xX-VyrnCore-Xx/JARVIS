# Data architecture

**Status:** Approved design baseline; delivery: 2/3 requirements implemented, 1 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M1.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-DATA-001 — Persistence

SQLite WAL with foreign keys, busy timeout, transactional migrations and single coordinated writer. Store documents as encrypted or protected local objects with hashes and metadata. No database or logs in Git.

**Acceptance (TEST-DATA-001):** Concurrent read/write and crash recovery preserve committed records.

### REQ-DATA-002 — Schema

Initial tables: sessions(id, owner, created_at), tasks(id, state, revision, deadline), events(id, aggregate_id, seq, payload), outbox(event_id, delivered_at), approvals(id, action_hash, expires_at), memories(id, type, provenance, valid_from, valid_to), edges(src,dst,predicate). Use UUIDs, UTC timestamps and explicit schema versions.

**Acceptance (TEST-DATA-002):** Migration on copied fixture preserves references; rollback or restore path tested.

### REQ-DATA-003 — Indexes

Embedded vector index is rebuildable from source objects; graph represented as typed node/edge tables; optional Qdrant or dedicated graph backend later.

**Acceptance (TEST-DATA-003):** Delete source and ensure derived indexes are purged; rebuild index deterministically.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M1 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
