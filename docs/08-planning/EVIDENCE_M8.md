# Evidence — M8 Complete Experience

Actual commands run and results. Statuses follow the requirement registry. The owner asked on 2026-12-04 to cut test time, so mutation checks were not run.

## Slice S1 — the owner's control surface, core and dashboard (REQ-UX-900)

**Core** (`crates/jarvis-core/src/control.rs`, six new IPC methods, `tests/control.rs`): `get.memory` (newest items or a search, with type, state and sources), `memory.forget`, `get.policy`, `set.policy`, `emergency.trip`, `emergency.resume`. `submit` now refuses while safe mode is on (`Core::admit`). The memory and governance libraries of M6 and M7 are called here for the first time by the daemon.

**Dashboard** (`apps/desktop/src/screens/ControlCenter.tsx`, reachable from the Core Interface by a "Control Center" button): the overall autonomy limit (L0 to L5, unset shows L0), the list of limits, running work with a Cancel button per task, memory search with provenance and a Delete button per item, a "Stop everything" button behind a confirmation dialog whose safe answer has focus first, and a safe-mode banner with "Leave safe mode". The desktop shell's command list gained `get.memory`, `memory.forget`, `get.policy`, `set.policy`, `emergency.trip`, `emergency.resume`: these are owner actions that now reach the core from the shell, in the same way approvals already do.

| Test ID | Evidence | Gap (why `partial`) |
|---|---|---|
| TEST-UX-900 | core, over the real socket: `test_ux_900_the_owner_can_inspect_memory_set_policy_and_stop_everything` (two memories listed with provenance, search finds one, delete removes it from list and search, an unknown id is refused; policy starts empty and not in safe mode, the owner sets L3 and sees it, an invalid level and an invalid layer are refused; a queued task is cancelled by the stop, a new task is refused, safe mode survives a restart, resume admits work again). UI, with a fake bridge (`src/__tests__/control.test.tsx`, 5 tests): memory listed with source, searched and deleted; limit changed; running task cancelled from the keyboard; stop only after confirmation with Escape meaning no, safe mode shown and left; no accessibility violations and markup from the core is shown as text | The two halves are not joined by a test: the UI was run against a fake bridge, not through the Tauri shell to a live daemon, and nobody has used the window. Nothing creates memories yet from conversation (no model), so the list is empty until something writes to it |

### Commands run
`cargo test -q -p jarvis-core --test control` (1 test passes); `cd apps/desktop && npx tsc --noEmit` (clean) and `npx vitest run` (10 files, 130 tests pass); `cargo clippy -q -p jarvis-core --all-targets -- -D warnings` (clean). The full `scripts/check.sh` is run once at the end.
