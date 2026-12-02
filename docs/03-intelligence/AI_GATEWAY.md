# AI gateway

**Status:** Approved design baseline; delivery: 0/4 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M2.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-AI-GATEWAY-001 — Providers

Adapters for NVIDIA NIM, Anthropic, OpenAI, Google, Mistral, Groq, OpenRouter and compatible providers. MLX on Apple Silicon and llama.cpp portable runtime. Registry tracks modalities, tools, context, price, latency, health and evaluation scores.

**Acceptance (TEST-AI-GATEWAY-001):** Mock each adapter; select compatible provider and fail over on outage.

### REQ-AI-GATEWAY-002 — Routing

Filter by privacy, capabilities, availability and budget before scoring quality, cost and latency; user override cannot bypass policy. Timeouts, circuit breakers, bounded retry and safe fallback.

**Acceptance (TEST-AI-GATEWAY-002):** Sensitive context stays local; exhausted provider is excluded.

### REQ-AI-GATEWAY-003 — Budget

Reserve estimated cost atomically before dispatch; reconcile actual usage; enforce period/provider/model/agent/task budgets and concurrency. Unknown prices require explicit configured cap or block.

**Acceptance (TEST-AI-GATEWAY-003):** Concurrent requests cannot exceed configured reservation cap.

### REQ-AI-GATEWAY-004 — Lifecycle

Load local model on demand, quantization selected by measured quality and memory; unload idle models and respect OS memory pressure. Embeddings local and versioned.

**Acceptance (TEST-AI-GATEWAY-004):** Memory pressure prevents second model load and preserves responsiveness.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M2 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.

## Adapter contract
`discover() -> Capability[]`, `estimate(request) -> Reservation`, `generate(request, cancellation) -> Stream<Chunk>`, `health() -> Health`. Normalize usage into input/output tokens and monetary units with currency and price timestamp; reconcile provider-reported usage. Do not assume every provider supports identical tools or modalities. Model selection must log eligible candidates and rejection reasons. Pricing and availability must be verified when configured, not hardcoded here.
