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
- No real HTTPS client exists, and none can be added without the owner approving a new third-party dependency. Until then no cloud call can be made, free or not.
- `config` validation still requires a positive `budget.monthly_limit` to enable cloud. A free-credit-only setup needs a decision on how to enable cloud without a money limit, or a deliberately tiny one.
- Nothing in the daemon calls the gateway for conversation yet, and neither the quota nor the prompt-only rule is wired to a running pipeline or shown in the dashboard.
- The credits left at NVIDIA are not read from NVIDIA: the quotas are what the owner sets, and the real free allowance may differ.

### Commands run
`cargo test -q -p jarvis-gateway --test credits -p jarvis-privacy --test egress_prompt_only` (2 tests pass); `cargo test -q -p jarvis-gateway -p jarvis-privacy -p jarvis-store -p jarvis-cognition` (133 pass, 0 fail); `cargo clippy -q -p jarvis-gateway -p jarvis-privacy --all-targets -- -D warnings` (clean).
