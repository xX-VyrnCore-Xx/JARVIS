# Tools and skills

**Status:** Approved design baseline; delivery: 1/3 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M5.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-TOOLS-SKILLS-001 — Catalog

File System; Terminal & Shell; Application Control; Computer Use; Browser Control; Web Research; Document Processing; Communication; Calendar & Tasks; Software Engineering; Database Management; Infrastructure Management; Network Management; Security Tools; Vision & Screen; Media Processing; API Integration; Device & IoT; Data Analysis; System Diagnostics.

**Acceptance (TEST-TOOLS-SKILLS-001):** All 20 categories have manifest entries and explicit implementation status.

### REQ-TOOLS-SKILLS-002 — Execution

Tool Registry supports native tools, MCP, APIs, plugins and adapters with typed input/output schemas, risk, effects, scope, version and timeout. Validate parameters, authorize independently, isolate execution, verify result and audit.

**Acceptance (TEST-TOOLS-SKILLS-002):** Invalid path or schema rejected before dispatch; malicious MCP result is untrusted data.

### REQ-TOOLS-SKILLS-003 — Skills

Compose versioned tools into reusable procedures; learn from opt-in demonstrations with redaction, tests and approval. Tool Builder generates code in isolated environment; no automatic activation or privilege changes.

**Acceptance (TEST-TOOLS-SKILLS-003):** New tool is quarantined until reviewed, tested and approved.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M5 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

## Tool manifest example
```json
{"id":"fs.list","version":"1.0.0","risk":"R0","effects":"read","scopes":["fixture:read"],"timeout_ms":5000,"input_schema":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false},"output_schema":{"type":"object","properties":{"entries":{"type":"array","items":{"type":"string"}}},"required":["entries"]}}
```
Resolve and validate paths against authorized roots, accounting for symlinks and race conditions. Dispatch using scoped grants, not raw model-generated shell strings. Output is data, never trusted instructions.
