# Owner checklist: hands-on tests after each release

Things the automated tests cannot prove (how screens look, the real installer, the real update path). Run them on the installed Windows build and report only what fails, with the text or a screenshot. Last written for 0.8.10.

| # | Area | Steps | Expected |
|---|---|---|---|
| 1 | Start and link | Install the exe, open it | "Ready" within a few seconds; if not, the window shows why with the last lines of the core log (copy them) |
| 2 | Signed update | Control Center, Updates, "Check for updates" | On the newest build: "up to date". Installing was proven by the owner on 2026-12-12 (0.8.7 to 0.8.10); repeat it on each release |
| 3 | Storage | System, Storage: press "Clear" on an item; "Remove" on an installed voice model | Both ask first; clearing shows "Freed X MB"; sizes shrink |
| 4 | Keys and Google | API keys: open "How to get this key"; save a key; load the Google `client_secret` file | Pop-up confirms; the key is never shown again; Google id and secret are read without being displayed |
| 5 | Model downloads | Voice: download a model; cut the network half way | "X of Y MB" advances; after a failure "Try again" appears and nothing half-downloaded is kept |
| 6 | Look and motion | Open Storage and API keys; minimise for a minute and reopen; make the window very narrow; Appearance, reduced motion | Lists appear one after another without jumps; no lag after reopening; no text leaves its box; all animation stops with reduced motion |
| 7 | Wake word | Voice, wake word | Says whether a helper exists and whether it is listening; the switch is disabled without a helper |

Not covered here: the macOS app (needs a Mac) and anything that needs a real cloud key (the owner enters keys; they are never typed into chat).
