# Technology stack

**Status:** Approved design baseline; delivery: 2/2 requirements implemented ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M0.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-TECH-STACK-001 — Stack

Rust/Tokio, Python AI libraries, Swift/Kotlin native, Tauri 2, React/TypeScript, CSS tokens, Three.js/R3F. MLX/llama.cpp, Whisper, local neural TTS, local embeddings and wake word. SQLite WAL, embedded vector index, logical graph, internal durable events, optional NATS/Qdrant.

**Acceptance (TEST-TECH-STACK-001):** M0 build smoke test validates toolchain on macOS arm64.

### REQ-TECH-STACK-002 — Dependency policy

Cargo, uv, pnpm, Xcode/Gradle; lock versions after compatibility spike. No mandatory Kubernetes, Kafka, Redis or external graph database. Exact libraries for TTS, embeddings, vector index and wake word remain benchmark decisions.

**Acceptance (TEST-TECH-STACK-002):** Lockfiles and reproducible build instructions exist before M1.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M0 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
