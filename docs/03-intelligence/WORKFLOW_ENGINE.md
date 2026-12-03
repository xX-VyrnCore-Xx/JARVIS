# Workflow and tasks

**Status:** Approved design baseline; delivery: 1/3 requirements implemented, 1 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M5.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-WORKFLOW-001 — Execution

Persistent DAG scheduler with dependency edges, conditional branches, parallel execution, priorities, deadlines, retry policies, cancellation and checkpoints. Reject cycles.

**Acceptance (TEST-WORKFLOW-001):** DAG executes dependencies in order and rejects cyclic graph.

### REQ-WORKFLOW-002 — Effects

Use idempotency keys and durable intent/result records; retry only safe operations; compensation is explicit and not guaranteed for irreversible effects.

**Acceptance (TEST-WORKFLOW-002):** Simulated network loss after dispatch enters reconciliation rather than blind retry.

### REQ-WORKFLOW-003 — Long tasks

Suspend/resume at safe boundaries; persist progress and notify on completion or approval; recovery revalidates permissions and resources.

**Acceptance (TEST-WORKFLOW-003):** Restart during task and resume from last committed checkpoint.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M5 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

## Task state machine
```mermaid
stateDiagram-v2
 [*] --> QUEUED
 QUEUED --> RUNNING
 RUNNING --> WAITING_APPROVAL
 WAITING_APPROVAL --> RUNNING
 WAITING_APPROVAL --> CANCELLED
 RUNNING --> PAUSED
 PAUSED --> QUEUED
 RUNNING --> RECONCILING
 RECONCILING --> FAILED
 RECONCILING --> QUEUED
 RUNNING --> SUCCEEDED
 RUNNING --> FAILED
 RUNNING --> CANCELLED
```
Cancellation is cooperative and must not imply reversal of an already committed effect. Use compare-and-swap on task revision. Store attempt count, next eligible time, lease expiry and checkpoint schema version.
