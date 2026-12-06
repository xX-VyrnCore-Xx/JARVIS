# JARVIS

A private, autonomous digital companion for one owner, built from scratch. It runs on your own Mac, keeps what it learns on that Mac, and acts only inside the limits you set.

**Current release: [v0.4.9](https://github.com/xX-VyrnCore-Xx/JARVIS/releases/tag/v0.4.9) for macOS on Apple silicon.** Its release manifest is signed with the project key, but it is not notarized by Apple, so macOS asks you to allow it. A Windows x64 installer is also attached as an unsigned preview; see the [Windows build status](docs/06-platforms/WINDOWS.md).

## What it does today
| Area | State |
|---|---|
| Core and daemon | Runs tasks, recovers after a crash, parks an ambiguous task until you decide |
| Control Center | One window for autonomy limits, running work, memory, knowledge, tools, workflows, agents, learning, devices, cloud AI, API keys, connections and the emergency stop |
| Approvals | Adding a device or creating an agent only happens after you approve it |
| Connections | Read-only GitHub, Gmail and Google Calendar; keys live in the macOS Keychain ([details](docs/07-engineering/CONNECTIONS.md)) |
| Learning | Only if you allow it: how tasks end, never their content; kept 90 days; deletable |
| Avatar | A 2D and a 3D animated core that follows the assistant's state |
| Voice, screen, language model | Built and tested as parts; no real model, microphone or screen run yet |

Everything marked "built" in the [requirements registry](docs/08-planning/REQUIREMENTS.csv) has test evidence in the [evidence logs](docs/08-planning/EVIDENCE_M10.md); anything not yet run on a real device or service is called out there.

## Status
Milestones M0 to M9 are delivered; M10 (connecting the engines to the daemon, spatial client) is in progress. Thirty-six requirements that need real devices, a local model or your decisions are carried to M10 by [ADR-018](docs/09-decisions/ADR-018.md). See the [development roadmap](docs/08-planning/DEVELOPMENT_ROADMAP.md).

## Start here
1. Read [CLAUDE.md](CLAUDE.md) (rules for the development agent).
2. Read the [documentation index](docs/INDEX.md), [vision](docs/01-product/VISION.md), [architecture](docs/02-architecture/ARCHITECTURE.md) and [security](docs/05-security/SECURITY.md).
3. Follow the [roadmap](docs/08-planning/ROADMAP.md), [backlog](docs/08-planning/BACKLOG.md) and [requirements registry](docs/08-planning/REQUIREMENTS.csv).
4. Build and check with the [build instructions](docs/07-engineering/BUILD.md).

## Technology
macOS first. Rust and Tokio core, Python cognition, Tauri and React interface. The public repository is temporary: never commit personal data or credentials. No open-source license is granted by this baseline; the owner must choose distribution terms before publishing.
