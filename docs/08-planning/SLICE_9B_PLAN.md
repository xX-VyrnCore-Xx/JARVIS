# Slice 9-2 plan: coloured frame around the acted-on window, tray state

Status: proposed, nothing implemented. Evidence can only come from the Windows CI job (no Windows here).

## Facts found in the code
- `jarvis-uia` (crate `jarvis-winui`) answers ONE request per run and exits, by design (ADR-039): a crash never takes the core down. A frame must stay visible for seconds, so it cannot be drawn inside that one-shot model.
- Window ids are `HWND` numbers as text; the core re-checks program and pid before every action.
- The tray is created in `apps/desktop/src-tauri/src/main.rs` (`TrayIconBuilder`) with one static icon and tooltip.

## Proposal
1. Frame (jarvis-winui, unsafe allowed, `undocumented_unsafe_blocks=deny`):
   - New request `Frame{window, ms}` handled by the same helper binary in a "stay" mode: draws four thin always-on-top, click-through (`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`) bars around the window rectangle, then exits by itself after `ms` (max 60 s) or when the core kills it.
   - Core `run_ui_act` starts it before waiting for the owner to be idle and stops it after the action; failing to draw never blocks or allows anything (the approval and checks are unchanged); it only adds a visible hint.
   - Never takes focus, never receives input. Colour from the mood tokens, not the only cue: also a thick border.
   - Test on Windows CI: start it on the test's own window, find the four bars by class name, assert they are topmost, click-through, and gone after the kill.
2. Tray state (shell): the front end already knows the mood; the shell gets a small command `tray_mood(mood)` that swaps icon and tooltip text (text is the accessible cue; colour alone is not enough). Unit-test the mood-to-tooltip mapping; the tray itself is proven only by the Windows CI compile.

## Needs owner approval (architecture: a second, longer-lived helper mode)
Is a click-through overlay window drawn by the helper acceptable, or would the owner prefer only the tray indicator?
