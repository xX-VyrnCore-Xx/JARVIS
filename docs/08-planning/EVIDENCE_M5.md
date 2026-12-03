# Evidence — M5 Operational Intelligence

Actual commands run and results, per slice. Statuses follow the requirement registry; nothing is claimed beyond what a test shows.

## Slice S1 — tool registry and catalog (new crate `jarvis-tools`: 5 unit tests in `schema` and `manifest`, 10 integration tests in `tests/registry.rs`)

No external tool is called: the only real tool is `fs.list` (names in one directory, read-only); every other catalog entry is declared `planned` and is refused at dispatch.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-TOOLS-SKILLS-001 | `test_tools_skills_001_all_twenty_categories_have_an_entry_and_a_status` (each of the 20 categories has exactly one entry, ids are unique, and only `fs.list` is marked implemented); `the_catalog_registers_and_a_planned_tool_is_refused_not_run` (a planned tool is refused with CAPABILITY_UNAVAILABLE, an unknown one with INVALID_ARGUMENT); `a_status_and_an_executor_must_agree` | none: requirement `implemented` |
| TEST-TOOLS-SKILLS-002 | `test_tools_skills_002_bad_input_is_rejected_before_the_executor_runs` (missing, mistyped and extra fields, `..`, a relative path, a missing path, a path outside the roots, a symlink out of a root, an oversize path: nine rejections, the executor reached zero times, then one good call reaches it once); `authorization_is_independent_and_a_denied_call_never_reaches_the_executor` (grant outside the scope, another actor, an expired grant); `test_tools_skills_002_a_malicious_result_is_untrusted_data_and_cannot_authorize` (the result is returned unchanged but `Untrusted`, and a call derived from it is refused for approval even with a grant); `a_result_that_breaks_its_schema_or_is_too_big_is_rejected`; `a_slow_or_failing_tool_ends_with_a_typed_error` (deadline, and the executor's own message is never echoed); schema and manifest unit tests (open or unsupported schemas refused, errors never echo the offending value) | `partial`: only native tools exist; MCP, API, plugin and adapter execution, the OS sandbox around a tool's execution and audit records are later slices; the path check resolves symlinks at dispatch time and cannot close a race after it (stated in the code) |

Mutation checks (not committed, each restored; 10 run, 1 equivalent): input validation removed, root check removed, canonicalization removed, output provenance copied from the call, approval-needed treated as allowed, output size cap removed, timeout stretched 100x, unexpected fields allowed, unsupported schema keywords allowed. One survivor, equivalent: removing the redundant status filter before dispatch changes nothing because `register` already refuses a planned tool that carries code (`a_status_and_an_executor_must_agree` covers that guard).

Commands: `cargo test -q -p jarvis-tools` (15 passed), `cargo clippy -q -p jarvis-tools --all-targets -- -D warnings` clean.

## Slice S2 — durable tasks and DAG (migration 20; new crate `jarvis-workflow`: `tests/workflow.rs` 8 tests)

No external system is touched: steps are closures that the tests supply, and the database is a temporary file.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-WORKFLOW-001 | `test_workflow_001_dependencies_run_in_order_and_results_flow_down` (a diamond graph runs in dependency order and each step sees its dependencies' results); `test_workflow_001_a_cycle_or_a_bad_graph_is_rejected_and_nothing_is_stored` (a two-step cycle, a self-loop, a three-step cycle, an unknown dependency, duplicate or empty names, no steps, 201 steps, zero attempts and a condition on a non-dependency are all refused with INVALID_ARGUMENT and no run is stored); `priorities_decide_the_order_and_independent_steps_can_run_in_parallel` (priority order, and three steps proven to be inside the runner at the same time by a barrier); `a_branch_runs_only_when_its_condition_holds_and_skips_what_depends_on_it`; `retries_back_off_then_give_up_and_fail_the_run` (backoff 30 s doubling to a 300 s cap, not retried before its time, failed run after the last attempt, nothing after a failed step starts); `an_expired_deadline_stops_the_run_with_a_typed_error` (DEADLINE_EXCEEDED, no step started) | none: requirement `implemented` |
| TEST-WORKFLOW-003 | `test_workflow_003_a_restart_resumes_from_the_last_committed_checkpoint` (the runner panics inside step `b` after `a` was committed; a new store handle shows `a` SUCCEEDED and `b` RUNNING; `recover` puts `b` back; the resumed run executes `b` and `c` and never `a` again); `pause_resume_and_cancel_are_cooperative_and_use_the_revision` (a paused run starts nothing; of two writers holding the same revision the second loses; cancelling during a step lets that step finish and starts nothing after it) | `partial`: no notification on completion or approval, recovery does not yet revalidate permissions and resources, no lease or checkpoint schema migration beyond the column, not wired into the core's IPC or the interface; an interrupted step is re-run (at-least-once), which is why effects need the idempotency keys of S3 |

Mutation checks (not committed, each restored; 13): cycle check off, dependencies not required, retry time ignored, deadline ignored, cancel flag ignored, priority order removed, recovery not resetting running steps, revision check off, skipped dependencies not propagated, retry limit off, paused run still scheduled, condition ignored, completion not detected. Two survivors were found and fixed: the priority test used names already in alphabetical order, and one mutation pattern did not match until rewritten.

Also in this change: the voice tests (`collect` in `crates/jarvis-core/tests/voice.rs`) waited a fixed 2 to 10 seconds for real-time paced audio and failed on a loaded CI runner (run 47151930779: two tests, `Final` and `Wake` not seen in time); under `CI` the wait is now six times longer. It bounds how long a test waits and does not change what must arrive.

Commands: `cargo test -q -p jarvis-workflow` (8 passed), `cargo clippy -q -p jarvis-workflow --all-targets -- -D warnings` clean.
