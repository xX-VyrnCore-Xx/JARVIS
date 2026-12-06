# Checklist — hands-on session on a real Mac (owner)

Purpose: the requirements that no test can close without a person at a real device. Run the steps, note what you saw, and tell the assistant the result; it records the evidence in `EVIDENCE_M*.md`. Nothing here is run by CI. Never paste a password, key or token anywhere in this file or in a reply.

Prepare once: `JARVIS_PACKAGE_ALL=1 scripts/build.sh` builds the app bundle (see [BUILD.md](../07-engineering/BUILD.md)). The desktop shell starts the bundled core by itself.

| # | Requirement | What to do | What to write down |
|---|---|---|---|
| 1 | SYSTEM-CORE-001 (D8) | `scripts/launchd-smoke.sh` (installs a throw-away agent, kills it, expects launchd to restart it with a new pid, removes everything) | the last lines it prints, and whether it ended with success |
| 2 | UX-001, UX-002 | Open the app. Create a project, send a message, open the Control Center, search memory, change the autonomy limit, press "Stop everything" and then "Leave safe mode" | anything slow, broken or confusing, with the screen it happened on |
| 3 | UX-003 | Use the app with the keyboard only (Tab, Shift+Tab, Enter, Escape). Then turn on VoiceOver (Cmd+F5) and go through the same screens | any control you could not reach, or that VoiceOver read wrongly or not at all |
| 4 | AVATAR-002 | With the avatar visible, leave the app open for a minute while it is busy and while it is idle | whether the motion is smooth; your Mac model |
| 5 | VOICE-001/003, AMBIENT-ASSISTANT-001 (D13) | Grant the microphone permission only when macOS asks; try the push-to-talk shortcut (Control+Option) | whether a permission prompt appeared, and whether the shortcut did anything |
| 6 | AMBIENT-ASSISTANT-002 (D13) | Only if you want to: grant screen recording when asked, and confirm the app shows that it is capturing | whether the indicator was visible; deny it if unsure |
| 7 | RECOVERY-001 | Quit the core from Activity Monitor (jarvisd) while the app is open | whether a notification banner appeared and whether the core came back |
| 8 | DESIGN-SYSTEM-001 (D7, complete) | Owner approved the current navy/cyan visual identity on 2026-12-06; no further review needed | D7 is recorded in [EVIDENCE_M3.md](EVIDENCE_M3.md); DESIGN-SYSTEM-002 still needs the keyboard and VoiceOver run in step 3 |
| 9 | COGNITIVE-003 (D4) | Read `config/identity.toml` | approve the wording, or the edits you want |

Skip any row you do not want to do; a skipped row stays `partial` and is carried forward.
