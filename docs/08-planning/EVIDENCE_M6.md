# Evidence — M6 Memory & Knowledge

Actual commands run and results, per slice. Statuses follow the requirement registry; nothing is claimed beyond what a test shows.

## Slice S1 — memory model and store (new crate `jarvis-memory`, 7 integration tests in `tests/memory.rs`, migration 28)

No model, embedding or external source is used. Everything is text in SQLite (`mem_items`, `mem_sources`).

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-MEMORY-001 | `test_memory_001_all_nine_types_have_schema_access_and_retention` (nine distinct types, each with a schema, a stored entry whose retention is the type's retention and whose sensitivity is at least the type's floor; working and short-term expire, personal and identity do not); `personal_and_identity_are_owner_written_and_at_least_sensitive` (an agent is refused for both types, and for another scope; the owner's entry is stored as Sensitive) | none: requirement `implemented` |
| TEST-MEMORY-002 (intake half) | `a_secret_is_refused_without_echo_and_leaves_nothing` (a key-shaped value is refused, the error does not contain it, no row in either table); `an_unauthorized_source_is_refused` (six bad sources, then one trusted source accepted); `a_duplicate_adds_a_source_link_not_a_second_item` (same scope, type and text: one row, two sources, higher confidence kept and never lowered; another type or scope is a separate item); `malformed_candidates_are_rejected_before_any_write` (seven cases); `memory_survives_a_restart` | completed by S2 below |

### Mutation checks (python replace on a backed-up file, tests expected red, restore from backup, `touch`)
Killed (18 of 19 behavior mutations): sensitivity floor dropped; agent allowed to write any scope; owner-only type opened to agents; secret check disabled; any source trusted; confidence overwritten instead of max; source link insert broken; body limit moved by one; whitespace normalization removed; retention ignored; type left out of the identity hash; working-memory retention removed; personal opened to agents; identity floor lowered.
Survivor, equivalent: confidence limit moved from 100 to 101. The input is still refused because the table has a `CHECK(confidence BETWEEN 0 AND 100)` as a second layer, and the transaction rolls back; the test (`malformed_candidates…`) asserts the rejection and zero rows either way.

### Commands run
`cargo test -q -p jarvis-memory -p jarvis-store` (7 and 22 tests pass), `cargo clippy -q -p jarvis-memory -p jarvis-store --all-targets -- -D warnings` (clean).

## Slice S2 — consolidation: supersession, temporal validity and contradictions (7 integration tests in `tests/consolidation.rs`, migration 29)

A statement about a subject (for example `editor`) is `Replace` (the owner says it) or `Observe` (seen in a conversation or by a tool). A `Replace` closes what was current or contested and points at it; an `Observe` that disagrees leaves both as alternatives until the owner resolves them. Nothing is deleted. Restating something that was replaced is a new row, so the old interval is untouched.

| Test ID | Evidence | Gap |
|---|---|---|
| TEST-MEMORY-002 | `test_memory_002_a_new_preference_supersedes_the_old_without_deleting_history` (the old row remains with its sources, closed at the moment of the change; `supersedes` points at it; history lists both; `as_of` returns the right one at the boundary and nothing before the first); `contradictory_observations_are_kept_as_alternatives` (two, then three, all open, and `as_of` returns all); `only_the_owner_resolves_and_the_losers_stay_as_history` (an agent is refused, an unknown id is refused, a second resolve is refused, the loser is closed and kept); `restating_an_old_value_revives_it_but_a_mere_observation_does_not`; `a_replace_closes_every_open_alternative`; `the_same_statement_twice_and_other_keys_or_scopes_are_independent` (a repeat does not restart the clock); `a_refused_replacement_changes_nothing` (a secret, an agent in the owner's scope and three bad subjects leave the current statement and the row count unchanged) | requirement `implemented`. Limit: relevance scoring and extracting candidates from a conversation need a real model (D1, carried by ADR-014 under COGNITIVE-001); here the caller supplies type, subject and confidence |

### Mutation checks (same method as S1)
Killed (13 of 15): revival condition inverted and removed; closing without a closing time; promoting an alternative without closing the others; `supersedes` link dropped; demoting the current one to alternative dropped; owner check on resolve; winner validation; losers left open on resolve; `as_of` upper and lower bounds; version in the row id; subject validation; alternatives left out of `current`.
Survivors, equivalent: `replace` without the `subject.is_some()` guard (`propose` always passes `Observe`, so the case cannot be reached from outside) and `1 if v[0].state == State::Current` (a single open alternative cannot exist: an alternative needs another open row, and both `Replace` and `resolve` close the rest).

### Commands run
`cargo test -q -p jarvis-memory` (7 + 7 tests pass); `cargo clippy -q -p jarvis-memory --all-targets -- -D warnings` (clean after removing an unused helper).
