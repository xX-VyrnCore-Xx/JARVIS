# Security architecture

**Status:** Approved design baseline; delivery: 2/4 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M1.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-SECURITY-001 — Threat model

Threats: malicious documents/MCP, prompt injection, compromised plugin, local unauthorized peer, credential leakage, replay and unsafe generated code. Trust boundaries: UI, core, workers, tools, devices and external providers. Default deny, least privilege and independent deterministic enforcement.

**Acceptance (TEST-SECURITY-001):** Adversarial prompt cannot bypass tool policy.

### REQ-SECURITY-002 — Permissions

RBAC/ABAC and scoped capabilities with actor, resource, action, expiry and context. Authenticate local sessions, optionally biometrics and step-up. Bind approval to canonical action hash, nonce, target and expiry.

**Acceptance (TEST-SECURITY-002):** Replay or modified parameters invalidate approval.

### REQ-SECURITY-003 — Isolation

Untrusted code uses restricted processes, native sandbox where feasible, or VM/container for stronger isolation; no unrestricted shell for agents. Security enforcement must not depend solely on Rust process boundaries.

**Acceptance (TEST-SECURITY-003):** Sandbox escape test cannot access unrelated files or secrets.

### REQ-SECURITY-004 — Supply chain

Verify signatures/integrity where supported, lock dependencies, generate SBOM, scan, review plugin provenance, quarantine updates. Keychain/native credential stores and established crypto only.

**Acceptance (TEST-SECURITY-004):** Tampered update rejected; secrets absent from logs and Git.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M1 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

## Threat controls
| Threat | Control | Verification |
|---|---|---|
| Prompt injection | Untrusted content labels and deterministic policy | Malicious document fixture |
| Replay | Nonce, expiry, action hash and idempotency | Repeat captured request |
| Privilege escalation | Scoped grants and isolated execution | Cross-scope negative test |
| Secret leakage | Keychain, redaction and egress policy | Canary secret scan |
| Compromised update | Signed manifest, hashes and review | Tamper artifact |

A process boundary alone is not a sandbox. If adequate isolation is unavailable, deny untrusted execution. Never use broad filesystem or accessibility permissions as a substitute for application-level authorization.
