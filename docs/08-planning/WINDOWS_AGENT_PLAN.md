# Windows-first operating agent: plan

Owner decision of 2026-12-09, see [ADR-034](../09-decisions/ADR-034.md) (accepted 2026-12-09). Small slices, each with tests and evidence, each its own pull request, each asking the owner before anything that changes safety, cost or exposure. Nothing below is built yet unless marked.

| # | Slice | Result | Needs owner approval |
|---|---|---|---|
| 0 | Publish the interface work already done (0.4.22: Appearance page, command palette, code copy, Models panel) | Interface features, shared | No (merge) |
| 1 | **(in review, 0.4.23)** Move the gate to Windows | `ci` runs on Windows (+ a Linux job for portable tests); release attaches the Windows installer; macOS job builds the interface only, unsigned, gates nothing; `auto-tag` unchanged | Yes: release gate |
| 2 | **(2a in review: files)** Archive and remove macOS | Branch `archive/macos-0.4.21` (created 2026-12-09 from `main` at the v0.4.21 release); `native/`, macOS scripts, `release.yml`, macOS-only code removed from `main`; docs and `PARITY.md` rewritten for one platform; CODEOWNERS updated | Yes: destructive change |
| 3 | Files and folders tool | Read, search, create, move inside owner-allowed folders; writes ask; audited | ADR-035 accepted (with Recycle Bin delete) |
| 4 | Isolation step C (AppContainer) | Network and file confinement for the worker | Yes: `unsafe` in `jarvis-winsandbox` was approved in ADR-031. Code and tests written; proof is the Windows CI run |
| 5 | Programs and commands | PowerShell and apps run in the isolated worker; risky commands ask | Yes: safety design. ADR-036 accepted |
| 6 | Sub-agent framework | Profiles and a coordinator on `jarvis-agents`: Programmer, Files and System, Researcher, Planner, Finance (analysis only), Game Developer, Game Designer, Cybersecurity (defensive only) | Yes: ADR-037 accepted (coordinator may start sub-agents). 6a engine, 6b cloud+page, 6c roles, 6d coordinator written; Windows proof by CI |
| 7 | Browser | A separate browser profile with no saved passwords; confirmation before sending forms, logging in or buying | Yes: safety design |
| 8 | Screen, mouse and keyboard | Visible indicator, global kill key, nothing typed into password fields, screenshots local unless separately consented | Yes: safety design and egress |
| 9 | New interface | Fluent with HUD touches: materials, transitions, animated core; reduced motion respected | Preview first |
| 10 | Core improvements | Memory, planning and tool selection quality, evaluations in `evals/` | Per change |
| 11 | macOS client returns (ADR-040, proposed) | Native SwiftUI client plus the complete core on macOS, after the Windows slices are done and checked; proof is a macOS CI job; slice 2b (macOS cleanup) is suspended | Yes: ADR-040 needs the owner's approval of its open points |

Slices 9 can run alongside 3 to 8. A Mac build of the interface alone is kept for looking (slice 1).

## What is not decided
- Code signing for the Windows installer.
- A vision model for the screen (cost and privacy).
- Whether the coordinator may start sub-agents without asking, or each start asks.
