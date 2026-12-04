# Evidence — M6 Memory & Knowledge

Actual commands run and results, per slice. Statuses follow the requirement registry; nothing is claimed beyond what a test shows.

## Slice S1 — memory model and store (new crate `jarvis-memory`, 7 integration tests in `tests/memory.rs`, migration 28)

No model, embedding or external source is used. Everything is text in SQLite (`mem_items`, `mem_sources`).

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-MEMORY-001 | `test_memory_001_all_nine_types_have_schema_access_and_retention` (nine distinct types, each with a schema, a stored entry whose retention is the type's retention and whose sensitivity is at least the type's floor; working and short-term expire, personal and identity do not); `personal_and_identity_are_owner_written_and_at_least_sensitive` (an agent is refused for both types, and for another scope; the owner's entry is stored as Sensitive) | none: requirement `implemented` |
| TEST-MEMORY-002 (intake half) | `a_secret_is_refused_without_echo_and_leaves_nothing` (a key-shaped value is refused, the error does not contain it, no row in either table); `an_unauthorized_source_is_refused` (six bad sources, then one trusted source accepted); `a_duplicate_adds_a_source_link_not_a_second_item` (same scope, type and text: one row, two sources, higher confidence kept and never lowered; another type or scope is a separate item); `malformed_candidates_are_rejected_before_any_write` (seven cases); `memory_survives_a_restart` | `partial`: supersession of an old preference, temporal validity in use and contradictions kept as alternatives are slice S2 |

### Mutation checks (python replace on a backed-up file, tests expected red, restore from backup, `touch`)
Killed (18 of 19 behavior mutations): sensitivity floor dropped; agent allowed to write any scope; owner-only type opened to agents; secret check disabled; any source trusted; confidence overwritten instead of max; source link insert broken; body limit moved by one; whitespace normalization removed; retention ignored; type left out of the identity hash; working-memory retention removed; personal opened to agents; identity floor lowered.
Survivor, equivalent: confidence limit moved from 100 to 101. The input is still refused because the table has a `CHECK(confidence BETWEEN 0 AND 100)` as a second layer, and the transaction rolls back; the test (`malformed_candidates…`) asserts the rejection and zero rows either way.

### Commands run
`cargo test -q -p jarvis-memory -p jarvis-store` (7 and 22 tests pass), `cargo clippy -q -p jarvis-memory -p jarvis-store --all-targets -- -D warnings` (clean).
