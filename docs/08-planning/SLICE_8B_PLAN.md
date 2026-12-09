# Slice 8b plan: acting on windows (ADR-039, Accepted)

Status: plan only, no code yet. The design is fixed by ADR-039; this file splits it into small test-first parts. Windows behaviour is proven only by the CI `windows` job and the owner's PC.

## Order of parts
| Part | Content | Proof |
|---|---|---|
| 8b-1 | Wire and policy in `jarvis-uiwire`: `Invoke`, `Type`, `Key` requests; `Ui` trait gets `invoke`, `type_text`, `key`; checks that never reach Windows: JARVIS-itself refusal (process id and window class), password/unclassified field refusal, key list (no Alt+F4), 2000-character text cap, destructive-word marking | Linux unit tests with a fake `Ui` |
| 8b-2 | Core: tools `ui.invoke`, `ui.type`, `ui.key` as `core.ui.*` approvals (program, window, control name and type, first 300 characters of text; single use, 15 minutes, hash-bound, re-checked before running); limit 20 actions per run and 300 ms between actions; audit keeps tool, program and outcome only; roles: Programmer, File/System, Game Developer only | Linux tests in `agent_ui.rs` style: no approval means no action; changed target means refused; limits; Finance, Cybersecurity, Researcher, Game Designer cannot call them |
| 8b-3 | `jarvis-winui` actions: UIA Invoke/Toggle/Select, Value pattern set, key sending for the fixed list only; helper gets the new requests | windows-gnu type check here; CI own-window test (button click, edit text, password refused) |
| 8b-4 | Owner comes first: pause while the owner used keyboard or mouse in the last 2 s (wait up to 30 s, then the step fails); global kill key Ctrl+Alt+Shift+Q; coloured frame and tray state drawn by JARVIS | Linux tests for the pause rule with a fake clock; kill key and frame only provable on Windows |
| 8b-5 | Interface: approval card shows program, window, control and text; Settings for extra denied programs and the kill key | vitest |

## Open points to settle in the code, not by guessing
- Which process id belongs to JARVIS (core, shell, helper): the shell and the core pass theirs to the policy at start.
- Whether the frame needs a new window class in the shell (Tauri) or a small overlay in the helper; decide at 8b-4 with a preview.

## Not in this slice
Screenshots, a vision model, mouse coordinates, drag and drop (ADR-039 "Not in this ADR").
