# Platform abstraction

**Status:** Approved design baseline; delivery: 0/3 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M9.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-PLATFORMS-001 — Adapters

macOS primary: Swift/AppKit, Accessibility, ScreenCaptureKit, native Keychain, launchd. Windows later with native adapters; iOS/iPadOS and Android Tauri Mobile with Swift/Kotlin. No parity promise for background execution or screen control.

**Acceptance (TEST-PLATFORMS-001):** Capability negotiation hides unsupported operation and reports reason.

### REQ-PLATFORMS-002 — Spatial

Prepare interaction contracts; evaluate RealityKit and OpenXR later, no immediate immersive implementation.

**Acceptance (TEST-PLATFORMS-002):** Spatial client prototype can consume versioned state without changing core.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M9 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

### REQ-SPATIAL-900 — Spatial and evolution
Validate spatial protocol compatibility, evaluate RealityKit/OpenXR and controlled extension lifecycle; actual immersive implementation requires approved scope and device access.

**Acceptance (TEST-SPATIAL-900):** Document capability spike and demonstrate mock spatial client consuming core events.
