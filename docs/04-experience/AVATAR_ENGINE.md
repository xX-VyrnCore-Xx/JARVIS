# Avatar engine

**Status:** Approved design baseline; delivery: 1/2 requirements implemented, 1 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M3.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-AVATAR-001 — Rendering

Three.js and React Three Fiber with custom shaders and configurable holographic 3D avatar. State machine idle/listening/thinking/speaking/working/error; visual states driven by typed core events.

**Acceptance (TEST-AVATAR-001):** Simulated events trigger correct state; missing GPU capability uses static fallback.

### REQ-AVATAR-002 — Performance

Procedural animation, voice amplitude/phoneme sync where available, contextual expression, adaptive quality and frame rate. Pause rendering when hidden; reduced motion mode.

**Acceptance (TEST-AVATAR-002):** Memory/thermal pressure reduces rendering quality without interrupting voice.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M3 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
