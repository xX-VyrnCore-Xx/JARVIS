# Cloud AI (NVIDIA NIM)

Owner decision D2 (2026-12-04), [ADR-019](../09-decisions/ADR-019.md) and [ADR-024](../09-decisions/ADR-024.md): JARVIS answers a conversation turn with NVIDIA NIM. **Since 0.2.3 there is one step left for you: the key.**

## What you do
1. Open the Control Center, section "API keys", paste your NVIDIA API key into the NVIDIA NIM slot and save. It goes to the macOS Keychain and is never shown again.
2. Quit and reopen the app once, then write to JARVIS in the Workspace.

The app writes two settings files on its first start, only if they do not exist yet: `~/Library/Application Support/JARVIS/config/default.toml` (cloud on, no money limit) and `providers.toml` (NVIDIA NIM with three models that share your one key, see ADR-033). Edit `model` there to use another model from the NVIDIA catalogue; the app never overwrites a file you changed. The shipped model ids were checked against NVIDIA's public model list on 2026-12-09 but not answered against the real service from the build environment: the Control Center's Test connection checks each model and names the one that fails. An old default file that still holds the retired model `meta/llama-3.3-70b-instruct` is replaced at the next start, and the old text is kept as `providers.toml.bak`.

## What it does and does not do
- Without a key nothing leaves the Mac. Connections go only to `integrate.api.nvidia.com` over https, with no redirect and no proxy.
- Sent: a short fixed instruction (answer in your language, answer first, say when unsure), **your current message and up to 10 earlier messages of the same conversation** (your yes of 2026-12-05, replacing the "current message only" rule of D2). Never sent: memory, knowledge, workspace files. Source-like current input is refused and source-like history is withheld using code-syntax markers; do not paste code into cloud conversations. The privacy filter also withholds restricted text and redacts confidential fields.
- Answers can be up to 1024 tokens; a longer text is shortened in the conversation, not refused.
- Complex answers may use headings and lists; code answers should be practical and include verification commands. The current NIM responder is text-only: it does not edit files or run those commands, and it must not claim otherwise.
- **No quota to set.** Until you set one in the Control Center ("Cloud AI"), a ceiling of 1,000,000 requests and 1,000,000,000 tokens per day and month applies, which you will not reach. A quota you set is enforced. JARVIS spends no money itself and cannot read your NVIDIA credits: NVIDIA limits or bills the key.
- Counts of requests and tokens are kept; the text of requests and answers is not kept in the usage ledger. The answer is stored in the conversation like any other.

## Without the app, or with your own files
`jarvisd --config FILE --providers FILE` reads the same two files (`[ai] cloud_enabled = true`, and in `providers.toml` the `nvidia-nim` block with `enabled = true` and a `model`; `base_url` must stay the official host). Key from a terminal, without it appearing on a command line:

```bash
security add-generic-password -s dev.jarvis.keys -a provider:nvidia-nim -w
```

## If something does not work
- Control Center says "off": the settings file is missing or edited so that `cloud_enabled` is not `true`, or `nvidia-nim` has no `model`.
- "no key": step 1.
- Errors from NVIDIA (invalid key, model name, their own limits) come back as a failed turn; your message is still kept.
- Still not tried against the real NVIDIA service by the developer: the first real answer is your test.
