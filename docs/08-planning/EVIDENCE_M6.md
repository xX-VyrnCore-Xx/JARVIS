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

## Slice S3 — retrieval (`tests/retrieval.rs`, 8 tests, migration 30)

Text index (`mem_terms`) and a small deterministic hashed character-trigram vector (`mem_vec`); no model, no download. The vector catches spelling variants, not meaning; a real embedding model (D1) replaces it behind `index::terms` and `index::vector`.

| Test ID | Evidence | Gap |
|---|---|---|
| TEST-MEMORY-003 | `test_memory_003_cross_scope_retrieval_fails` (an agent asking for the owner's or another agent's scope gets PERMISSION_DENIED; without a scope it sees only its own; the owner sees owner and shared scopes, never an agent's private notes; sharing is owner-only and withdrawable); `test_memory_003_a_deleted_item_cannot_appear_in_results` (after `forget` the item is absent from search, `get`, and every table that mentioned it; another agent cannot delete it); `text_and_vector_search_work_together…` (exact words found by text, a different spelling found by the vector part, unrelated text finds nothing); `a_linked_item_comes_along_below_the_one_that_matched`; `newer_ranks_first_and_closed_or_expired_items_are_left_out`; `a_contested_subject_is_returned_with_its_alternatives_marked`; `the_budget_and_the_limit_bound_the_answer_and_the_order_is_stable`; `bad_queries_are_rejected` | requirement `implemented` on these tests |

## Slice S4 — control and cascade deletion (`tests/control.rs`, 4 tests)

| Test ID | Evidence | Gap |
|---|---|---|
| TEST-MEMORY-004 | `test_memory_004_delete_clears_source_index_and_results_and_export_shows_provenance` (export carries text, type, scope, state, validity and sources and only what the requester may see; after delete the item is gone from export, results and both indexes); `a_correction_keeps_the_old_text_as_history_and_retention_expires_items` (the old text is closed history, the new row points at it, an agent cannot correct the owner's memory, the retention sweep deletes expired working memory with its index entries); `old_backups_expire_and_nothing_else_is_touched` (only `jarvis-backup-*.db` older than the policy are removed; a zero-day policy and a missing folder are refused) | There is no result cache: search reads the live indexes, so nothing can be stale (stated, not assumed). A deleted memory stays in older backups until they expire under the policy; `expire_backups` is the mechanism, scheduling it belongs to the daemon (M7) |
| TEST-DATA-003 | `test_data_003_the_index_rebuilds_to_the_same_content_and_without_a_deleted_item` (rebuilding from the source gives an identical index dump; index entries left behind for a missing source are purged) | applies to the memory indexes; the knowledge index follows the same rule (S5) |

## Slice S5 — knowledge acquisition (new crate `jarvis-knowledge`, `tests/knowledge.rs`, migration 31)

| Test ID | Evidence | Gap |
|---|---|---|
| TEST-KNOWLEDGE-001 | `test_knowledge_001_a_modified_file_reindexes_only_its_changed_chunks_and_a_removed_file_disappears` (initial sync writes 4 chunks, a second sync writes 0, changing one of three paragraphs writes 1 and removes 1, a removed file leaves no source, chunk or term); `only_authorized_folders_are_read_and_links_and_secrets_are_not_followed` (a symlink and a binary file are skipped, a paragraph with a key is not stored, a file outside the roots is refused); `injected_instructions_in_a_document_stay_data` (returned as untrusted text) | text and Markdown only; PDF and office parsing, external sources and file-watching are not built |

## Slice S6 — graph and cited answers (same file)

| Test ID | Evidence | Gap |
|---|---|---|
| TEST-KNOWLEDGE-002 | `test_knowledge_002_an_answer_cites_sources_and_contradictions_are_surfaced` (every citation has a chunk and a path; two sources that disagree on a deadline are both returned and listed as one conflict, none chosen; facts outside the ontology, pointing at no chunk or with confidence over 100 are refused; passages stay inside the budget); `the_ontology_is_versioned_and_deleting_a_source_removes_its_facts` (only the owner evolves the ontology; a fact records its version; a fact whose source is gone is gone) | entity extraction from text is not automatic (facts are asserted by a caller); that needs a real model (D1, COGNITIVE-001) |

### Process note
On 2026-12-04 the owner asked to cut test time. For S3 to S6 the mutation checks were not run (a first run on S3 was started and stopped, the sources were restored from their backups and the tests re-run green). The tests above were written first and pass; they have not been shown to catch seeded faults the way S1 and S2 were. Gate: one full `scripts/check.sh` at the end of M6.
