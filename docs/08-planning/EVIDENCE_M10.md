# Evidence — M10 Evolution & Spatial

Actual commands run and results. Mutation checks are not run (owner's request, 2026-12-04). M10 owns REQ-SPATIAL-900, not started. The first work recorded here is for requirements carried to M10 by ADR-018 (AI-GATEWAY-001/002, PRIVACY-001 behaviour), following the owner's decision D2 of 2026-12-04.

## Free-credit quotas and prompt-only cloud egress (AI-GATEWAY-001/002, owner decision D2)

Owner decision: the only cloud provider is NVIDIA NIM, on free credits only (no spending); token and cost monitoring is built here; only the current prompt may leave the Mac, never memory, knowledge, files or personal data. No key is stored and no call has been made: the production transport is still `DisabledTransport`.

- `crates/jarvis-gateway/src/credits.rs` (migration 37: `gw_free_quota`, `gw_free_ledger`): `FreeCredits` wraps the money budget. A provider with a quota row (requests and tokens per day or month) is governed by credits alone: nothing is reserved or charged against money. A provider with no quota is passed to the money budget unchanged, which refuses it by default, so an enabled but unconfigured cloud provider fails closed. The ledger holds counts only, never text, and `view()` gives used and remaining per provider and window for the dashboard.
- `Egress::prompt_only_cloud()` in `crates/jarvis-privacy/src/egress.rs`: to a cloud destination only the system prompt and the current message are sent, never earlier turns. The default policy is unchanged and local destinations keep their context.

| Test | Evidence |
|---|---|
| `free_credits_cap_requests_and_tokens_and_never_touch_the_money_budget` | no quota: money budget asked and refuses; with a quota: reservations carry no money; the token ceiling refuses a request that would pass it; releasing gives a share back; settling with smaller real usage frees the difference; with no reported usage the whole estimate is counted; the request ceiling refuses the fourth call with tokens left; the next day starts clean; a zero quota blocks everything; an unsettled reservation stops counting when its time is up; the money budget was never consulted for the governed provider |
| `prompt_only_cloud_sends_the_current_message_and_never_earlier_turns` | default policy still sends earlier turns; prompt-only sends none and records the size actually sent; local keeps its context; a restricted current message is still refused |

### Gaps (nothing here turns a requirement to `implemented`)
- (resolved below by ADR-019) no HTTPS client existed and cloud could not be enabled without a money limit.
- Nothing in the daemon calls the gateway for conversation yet, and neither the quota nor the prompt-only rule is wired to a running pipeline or shown in the dashboard.
- The credits left at NVIDIA are not read from NVIDIA: the quotas are what the owner sets, and the real free allowance may differ.

### Commands run
`cargo test -q -p jarvis-gateway --test credits -p jarvis-privacy --test egress_prompt_only` (2 tests pass); `cargo test -q -p jarvis-gateway -p jarvis-privacy -p jarvis-store -p jarvis-cognition` (133 pass, 0 fail); `cargo clippy -q -p jarvis-gateway -p jarvis-privacy --all-targets -- -D warnings` (clean).

## HTTPS transport and free-credits-only mode ([ADR-019](../09-decisions/ADR-019.md), owner choices A and flag, 2026-12-04)

- `crates/jarvis-gateway/src/https.rs`: `HttpsTransport` on `ureq` 3.5.2 (rustls, 24 new crates, locked in `Cargo.lock`). Never the default: the daemon keeps `DisabledTransport`. It refuses anything not `https` and not exactly an allowlisted authority, user information, redirects, proxies (the library's default of reading a proxy from the environment is switched off), methods other than GET and POST and responses over 1 MiB; it logs nothing.
- `ai.free_credits_only` in `crates/jarvis-config` and `config/default.toml` (default `false`): when `true`, cloud may be enabled and `budget.monthly_limit` must be exactly 0. Providers without a free quota stay blocked by the money budget at 0.

| Test | Evidence |
|---|---|
| `the_https_transport_refuses_what_is_not_allowed_and_goes_out_directly_when_allowed` | eleven URL shapes (http, another port, user information both ways, look-alike host, host only in the query, backslash, whitespace, ftp, empty) and a disallowed method are refused and the listener on loopback receives no connection; with `HTTPS_PROXY` and `ALL_PROXY` set to a dead address, an allowed request still reaches the listener directly (one connection) and fails only because the listener is not a TLS server |
| `free_credits_only_enables_cloud_without_a_money_limit_and_only_at_zero` | off by default; the flag allows cloud at a zero limit; a positive limit with the flag is refused; without the flag the old rule is unchanged |

### Gaps
- The success path against NVIDIA is untested: tests use loopback only and no key exists. A real call needs the owner's key in the Keychain and an owner run.
- Responses are read whole, so streaming is not used yet; nothing in the daemon wires the transport, the quota or the prompt-only rule into a conversation; the dashboard does not show credits.

### Commands run
`cargo test -q -p jarvis-gateway -p jarvis-config -p jarvis-check` (all pass after `adr-lock` recorded ADR-019); `cargo clippy -q -p jarvis-gateway -p jarvis-config --all-targets -- -D warnings` (clean).
