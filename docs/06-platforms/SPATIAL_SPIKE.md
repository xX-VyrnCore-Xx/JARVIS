# Spatial capability spike (REQ-SPATIAL-900)

Status: written 2026-12-05. This is a desk study plus a mock client. **No headset, Vision Pro, simulator or XR runtime was used.** The statements about RealityKit and OpenXR come from public documentation as known when this was written and must be rechecked against current Apple and Khronos documentation before any decision rests on them.

## What a spatial client needs from the core

| Need | What exists today | Gap |
|---|---|---|
| Read the synced state | Versioned state document, schema 1 and 2, read by an approved device that offers `spatial.view` (`jarvis-devices::spatial::export_state`; M9) | No transport to a real device |
| Follow what is happening | The core's event stream (`events.subscribe`): frames `{"cursor", "events":[{gseq, aggregate, seq, kind, payload, at}]}`, every event once, in order, resumable from a cursor | The stream is on a local socket only |
| Know who is allowed | Device pairing and revocation, now through the owner's approval; capabilities limited to `notify` and `sync` | `spatial.view` is not yet one of the capabilities a device can be given from the Control Center |
| Never change the core | The client only reads; tests fingerprint the device tables and the event log before and after | Real clients must be held to the same rule |
| Not see private content | The mock client never reads an event's `payload` | A real client needs the same rule enforced by the core, not only by the client's good behaviour |

## Protocol compatibility

- Schema versions only add fields. A client that knows schema 1 and 2 ignores fields it does not know and refuses a schema it does not know, keeping the scene it had (tested, `TEST-PLATFORMS-002`).
- Event frames carry `kind` strings. A client draws the kinds it knows (`task.*`, `incident.opened`) and ignores the rest (tested, `TEST-SPATIAL-900`). A new kind in the core therefore cannot break an old client.
- A cursor ahead of the log is refused, so a client with stale state takes a new snapshot instead of drawing a wrong scene.

## Platform options (to verify)

| | RealityKit (Apple) | OpenXR (Khronos) |
|---|---|---|
| What it is | Apple's 3D and spatial framework, used with SwiftUI for visionOS apps; also on iOS and macOS | An open standard API between an application and an XR runtime |
| Fits JARVIS because | Same vendor as the Mac app and Keychain; a visionOS app could show tasks as anchored objects | Works across several headset makers, so not tied to one vendor |
| Costs | Needs Apple hardware to test properly, a developer account to run on a device, and Swift code beside the Rust core | Needs a runtime and a headset to test, and a native renderer on top; the project has no such code |
| Risk | The device, its data protections and what an app may read are set by Apple | Runtime differences between vendors |
| Not known yet | Whether the owner has or wants such a device | Same |

Neither option can be chosen without the owner: it needs a device and an approved scope (the requirement says an immersive implementation needs approved scope and device access).

## Controlled extension lifecycle

A spatial client should be an extension that is added, upgraded and removed without touching the core: it is paired as a device (approval), receives only the capability it was granted for a bounded time, reads versioned documents and the event stream, and is revoked at any moment from the Control Center. Everything it needs from the core already works that way; what is missing is a transport and a real client.

## Demonstration

`jarvis_devices::spatial::EventClient` consumes the real event stream of a running core and keeps one orb per task, and the integration test `test_spatial_900_a_mock_spatial_client_follows_the_live_core_events_without_their_text` shows it: tasks submitted to a real core appear done, a conversation event with text is ignored and its text never reaches the scene, a client that disconnects and resumes ends with the same scene as one that stayed, repeated frames and old events change nothing, a broken frame changes nothing, and the client's reading does not change the core's log.

## Not done

A real RealityKit or OpenXR client, rendering, a private encrypted transport, a way to give a device `spatial.view` from the Control Center, enforcement in the core that a spatial device never receives payloads, and any test on a real device. These need decisions and hardware only the owner can provide.
