# Integration framework

**Status:** Approved design baseline; delivery: 1/3 requirements implemented, 2 partial ([roadmap](../08-planning/DEVELOPMENT_ROADMAP.md)). **Primary milestone:** M5.

## Responsibilities and boundaries

This specification owns the requirements below. Other components consume them through versioned contracts; they must not duplicate authoritative state. See [architecture](../02-architecture/ARCHITECTURE.md), [security](../05-security/SECURITY.md) and [roadmap](../08-planning/ROADMAP.md).

## Normative requirements

### REQ-INTEGRATIONS-001 — Catalog

AI Providers, Operating Systems, Web Browsers, Email & Messaging, Calendar & Productivity, Cloud Storage, Developer Platforms, Infrastructure, Databases, Office & Documents, Smart Home & IoT, Media Services, Business Services, Finance Services and External APIs.

**Acceptance (TEST-INTEGRATIONS-001):** All 15 domains registered with status and capability declarations.

### REQ-INTEGRATIONS-002 — Connectors

Versioned SDK, OAuth scoped tokens/API keys in native credential store, refresh/revoke, health check, rate limit, circuit breaker and fallback. Prefer official APIs then accessibility then authorized Computer Use.

**Acceptance (TEST-INTEGRATIONS-002):** Revocation stops access; 429 honors retry policy.

### REQ-INTEGRATIONS-003 — Gateways

Browser extension plus isolated automation; infrastructure inventory and authorized SSH/API; IoT discovery restricted to approved networks; Developer Gateway REST/OpenAPI, WebSocket, webhooks with scoped authentication.

**Acceptance (TEST-INTEGRATIONS-003):** External content cannot trigger unauthorized action; webhook replay rejected.

## Operational contract

Inputs must be validated at the trust boundary. Return typed errors with a trace identifier, and preserve cancellation and deadline semantics. Persist state changes transactionally when applicable; never report success before the result is verified. For effectful requests, use the common action envelope and authorization contract in [communication](../02-architecture/COMMUNICATION.md).

## Failure and recovery

Reject invalid input (`INVALID_ARGUMENT`), unavailable capability (`CAPABILITY_UNAVAILABLE`), denied policy (`PERMISSION_DENIED`), expired deadline (`DEADLINE_EXCEEDED`) and exhausted budget (`RESOURCE_EXHAUSTED`). Retry transient failures only when safe; ambiguous external effects require reconciliation. Redact sensitive details from logs.

## Delivery and verification

Implement during M5 or later dependent slices. Record test evidence in the requirement registry; no implementation or benchmark is claimed by this document.
