# Voice engine

**Status:** Approved design baseline; delivery: 0/3 requirements implemented, 3 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M4.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-VOICE-001 — Input

Local Whisper STT with optional native/cloud adapters, local wake-word detector, adjustable sensitivity, VAD, streaming, interruption and shortcut activation. Microphone permission and visible capture state.

**Acceptance (TEST-VOICE-001):** Wake word disabled means no background capture; interruption stops playback promptly.

### REQ-VOICE-002 — Output

Local neural TTS with native/cloud fallback; configurable distinct voice, rhythm, intonation and expressivity. No voice impersonation requirement.

**Acceptance (TEST-VOICE-002):** Offline supported voice path works; cloud fallback respects data policy.

### REQ-VOICE-003 — Session

Audio frames carry sequence/time, bounded buffers and cancellation; discard raw audio by default unless user opts in.

**Acceptance (TEST-VOICE-003):** Cancel session clears transient buffers and releases microphone.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M4 or later dependent slices. macOS now has an owner-approved offline Whisper.cpp push-to-talk path behind the recognizer and capture interfaces ([ADR-032](../09-decisions/ADR-032.md)). It remains partial: the real microphone permission flow, model accuracy, latency and device behavior still require a real-Mac run. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
