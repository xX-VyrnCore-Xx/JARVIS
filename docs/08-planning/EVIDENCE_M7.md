# Evidence — M7 Autonomous Intelligence

Actual commands run and results. Statuses follow the requirement registry; nothing is claimed beyond what a test shows. The owner asked on 2026-12-04 to cut test time, so mutation checks were **not** run for M7; the tests were written first and pass, but they have not been shown to catch seeded faults.

## Governance (new crate `jarvis-governance`, 4 tests in `tests/governance.rs`, migration 32)

| Test ID | Evidence | Gap |
|---|---|---|
| TEST-AUTONOMY-001 | `test_autonomy_001_an_l5_agent_cannot_override_an_l2_tool_restriction` (effective level is the lowest of global, agent, tool and context; an L5 agent under an L2 tool still needs approval for a low-risk action; an agent cannot raise its own ceiling; each level L0 to L5 gives the expected decision; an unset ceiling is L0) | none for the library; the daemon does not call it yet (carried) |
| TEST-AUTONOMY-002 | `test_autonomy_002_an_unapproved_external_send_or_destructive_action_never_dispatches` (an external send and a destructive irreversible action are R3 or above and the dispatcher closure runs zero times without approval; an approval for another action, from an agent or without the preview does not count; the owner's exact approval lets it run; a critical action needs step-up as well; risk grows with sensitivity, irreversibility and impact; L3 and L4 differ on moderate risk) | no real tool is wired to it yet |
| TEST-AUTONOMY-003 | `test_autonomy_003_the_kill_switch_works_with_a_hung_worker_and_revokes_credentials` (safe mode is saved before any worker is touched; a worker whose `stop` blocks for 30 s is given up on within the deadline and reported; the other stops; credentials are revoked where possible and the ones that could not be are listed; admission stays closed across a restart; only the owner resumes; an agent cannot trip it); `the_audit_log_is_chained_and_any_edit_is_detected` (hash chain verified end to end; an edited row is reported at its sequence number) | the audit chain detects edits but a writer with database access could rewrite the whole chain; an external anchor is not built. The controller is a library; running it as a separate process is not built |

## Learning (new crate `jarvis-learning`, 3 tests in `tests/learning.rs`, migration 33)

Strategies are deterministic in-process functions (prompt, retrieval or routing kinds only; nothing can name a privilege or a security control). No model is trained: `fine_tune` returns CAPABILITY_UNAVAILABLE.

| Test ID | Evidence | Gap |
|---|---|---|
| TEST-LEARNING-001 | `test_learning_001_a_regression_prevents_promotion_of_a_candidate` (a candidate that scores higher overall but breaks 2 cases the active version passed cannot be recorded as tested, approved or activated; a candidate with no regression goes through) | opt-in collection from real outcomes is not wired; datasets are supplied by the caller |
| TEST-LEARNING-002 | `test_learning_002_an_evaluation_reproduces_from_the_dataset_hash_and_configuration` (nothing is collected without consent and a secret-looking case is refused; the same content is the same dataset version, changed content a new one; train, validation and test are disjoint, complete and stable; an evaluation is recomputed from the stored dataset hash, split and baseline with identical numbers; a different configuration or dataset gives a different evaluation id; fine-tuning is unavailable) | the configuration is hashed and stored, but the strategies here do not read it, so reproduction depends on the registered strategy being the same code |
| TEST-LEARNING-003 | `test_learning_003_an_unapproved_candidate_cannot_become_active_and_a_change_can_be_rolled_back` (untested cannot be approved, unapproved cannot be active, the proposer and non-owners cannot approve, activation keeps the previous version, rollback restores it and only the owner can, a second rollback with nothing earlier is refused; a demonstration is observed only with explicit, revocable permission) | the "sandbox test" is the recorded evaluation; there is no OS sandbox around a strategy because strategies are in-process functions; recording an actual demonstration is not built |

### Commands run
`cargo test -q -p jarvis-governance -p jarvis-learning` (4 + 3 pass); `cargo clippy -q -p jarvis-governance -p jarvis-learning --all-targets -- -D warnings` (clean; one crate-level allow for `needless_question_mark` and one `too_many_arguments` on `evaluate`).
