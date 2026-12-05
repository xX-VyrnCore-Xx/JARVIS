# Cloud AI on free credits (NVIDIA NIM)

Owner decision D2 (2026-12-04) and [ADR-019](../09-decisions/ADR-019.md): JARVIS can answer a conversation turn with NVIDIA NIM, on free credits only. It is off until you do all of the steps below, and the Control Center shows which one is missing.

What it does and does not do:
- Only your current message (and the fixed system text, if any) is sent. Earlier turns, memory, knowledge, files and anything the privacy filter classes as restricted never leave the Mac.
- No money is spent: the money budget stays at 0 and a provider is allowed only through a free quota you set (requests and tokens per day or month). An exhausted quota sends nothing.
- Counts of requests and tokens are kept; the text of requests and answers is not kept in the usage ledger. The answer is stored in the conversation like any other.
- Connections go only to `integrate.api.nvidia.com` over https, with no redirect and no proxy.

## Steps (you do these; JARVIS never writes a key anywhere)

1. In your configuration file set, in `[ai]`: `cloud_enabled = true` and `free_credits_only = true`, and keep `[budget] monthly_limit = 0.0`. A positive limit is refused when `free_credits_only` is on.
2. In `providers.toml` (next to the configuration file, or give `--providers FILE` to `jarvisd`), in the `nvidia-nim` block set `enabled = true` and `model = "<the model id you chose from the NVIDIA catalogue>"`. Leave `base_url` as it is: another host is refused.
3. Store your NVIDIA API key. Easiest: open the Control Center, section "API keys", paste it into the NVIDIA NIM slot and save; it goes to the macOS Keychain and is never shown again. Or, without the app, this prompts for the key so it never appears on a command line:

```bash
security add-generic-password -s dev.jarvis.keys -a provider:nvidia-nim -w
```

4. **With the app:** put the two files in `~/Library/Application Support/JARVIS/config/` as `default.toml` (a copy of `config/default.toml` with steps 1 edited in) and `providers.toml` (step 2), then quit and reopen the app: the app passes `--config` and `--providers` to its core when, and only when, those files exist (before this was added, the app never passed them, so Cloud AI stayed off however the files were set). **Without the app:** start `jarvisd` with `--config`. It prints `AI nvidia-nim attached (free credits only)`, or `AI not attached: <reason>`.
5. Open the Control Center, section "Cloud AI", and save a quota. Until a quota exists nothing is sent. Use the limits your NVIDIA account actually has: JARVIS cannot read your remaining credits from NVIDIA.

macOS may ask once whether `jarvisd` may use that Keychain item; allow it only if you started the daemon yourself.

## If something does not work
- "Off" in the Control Center: step 1 or 2 is missing, or the daemon was started without `--config`.
- "no key": step 3. "no free quota": step 5.
- Errors from NVIDIA (invalid key, quota, model name) come back as a failed turn; your message is still kept.
