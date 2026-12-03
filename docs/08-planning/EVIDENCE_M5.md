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
