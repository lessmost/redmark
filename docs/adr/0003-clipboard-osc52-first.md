# 3. Clipboard via OSC 52 first, system clipboard as fallback

Date: 2026-12-12
Status: Accepted

## Context
Copying Review Feedback must work locally, inside Rex, and when redmark runs on a remote machine (Rex server-client, SSH). System clipboard APIs only reach the machine redmark runs on.

## Decision
Write to the clipboard with the **OSC 52** escape sequence first; fall back to the system clipboard (`arboard`) when OSC 52 is unsupported or disabled (configurable).

## Alternatives considered
- System clipboard only — breaks for remote sessions, the main reason Rex exists.
- Shelling out to `pbcopy` / `wl-copy` / `xclip` — platform-specific and also local-only.

## Consequences
- Terminals may cap OSC 52 payload size or require opt-in; large feedback may be truncated — surface an error and suggest `--print-feedback`.
- Success of OSC 52 cannot be confirmed by the app; the status bar says "copied (OSC 52)".
- Needs verification that Rex forwards OSC 52 to the client.
