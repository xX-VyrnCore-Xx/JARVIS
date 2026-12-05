# Connections and keys (Control Center)

Everything here is entered from the Control Center, sections "API keys" and "Connections to apps". Keys go to the macOS Keychain (service `dev.jarvis.keys`) and nowhere else: not the database, the configuration, events, logs or any reply. The window can save or remove a key and can see only whether a slot holds one; no method returns a key.

## What is connected today

| Connection | State | What it can do |
|---|---|---|
| NVIDIA NIM (cloud answers) | Connected, off until configured; see [CLOUD_AI.md](CLOUD_AI.md) | Answer the current message, free credits only |
| GitHub | Connected, read only | Whose key it is; your 20 most recently updated repositories |
| Gmail | Connected, read only (needs the Google client below) | Unread count; sender and subject of the 10 newest inbox messages. Never the text of a message |
| Google Calendar | Connected, read only (same client) | Title and start of the next 10 events |
| Google Drive, Slack, Notion, Linear | A safe place for the key only | Nothing reads these keys yet |

JARVIS cannot send, change or delete anything in any of these. Results are shown as text, are never stored and are never given to an agent.

## Gmail and Calendar: one-time setup (you do this)

1. In your own Google Cloud project enable the Gmail API and the Google Calendar API, then create an OAuth client of type "Desktop app".
2. In "API keys" save its client id (slot "Google client id") and its client secret (slot "Google client secret").
3. In "Connections to apps" press "Sign in" for Gmail or Calendar. Your browser opens on Google's page; approve the read access. JARVIS listens for the answer on `127.0.0.1` on one random port, for at most five minutes, and closes it after one valid answer. The long-lived token goes to the Keychain slot of that service.
4. "Disconnect" removes that token. To revoke the access at Google too, remove JARVIS from your Google account's third-party access page.

Only the read scopes `gmail.readonly` and `calendar.readonly` are ever requested. Only `accounts.google.com`, `oauth2.googleapis.com`, `gmail.googleapis.com` and `www.googleapis.com` are contacted, over https, with no redirect and no proxy. While the core is in safe mode no request is made.

## Devices and agents

Adding a paired device and creating an agent are requested from the Control Center and only the owner's approval (Approvals, single use, 15 minutes, bound to what was shown) makes them exist. A device may only be given `notify` and `sync` for at most 30 days and receives nothing yet (sync is not connected). An agent comes from one of the 15 fixed profiles, lasts at most 24 hours (at most 16 live at once) and holds permissions only: it runs nothing. Revoking a device and retiring an agent need no approval.

## Learning from outcomes

In "Learning" you can allow "Learn from the outcome of tasks". From that moment JARVIS keeps, for each finished task or tool call, only when it ended, a short label (the tool's name, or who started the task and its priority) and how it ended. Never text, files, paths or results. It stays on this Mac, is deleted after 90 days (at most 10 000 rows), is never sent anywhere and is not used to train anything. Withdrawing the permission stops it at once; "Delete what was collected" removes everything. Nothing that happened before you allowed it is read.

## Not verified yet

The Keychain, a real GitHub token, a real Google account and the real browser opener have not been exercised; tests use recorded fixtures and a stand-in browser. See [EVIDENCE_M10.md](../08-planning/EVIDENCE_M10.md).
