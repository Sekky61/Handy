# Handy fork changes

This log describes the changes we maintain on top of upstream Handy. Each entry explains what to preserve and why. Update the relevant entry when behavior changes. Remove it when upstream fully covers the need. Use stable feature names and leave out commit IDs.

## Dictation

- **OpenRouter transcription** adds remote speech recognition alongside the local default so transcription and post-processing can use independently configured models and credentials.
- **Experiment presets** save combinations of transcription and post-processing settings so model comparisons are repeatable.
- **Transcript cleanup** asks the model to remove hesitations in context, preserve Czech developer slang and leave spoken requests unanswered. The built-in word filter defaults to off so the model can see meaningful uses of words like “hmm”. Existing custom prompts and explicit filter choices survive upgrades.
- **Single-line paste** joins model output into one paragraph because a newline can submit a message in the focused app.
- **Reasoning control** lets users toggle model reasoning for post-processing to compare quality and latency.
- **Debug logging** records post-processing output and provider at debug level to diagnose unexpected edits.

## History and evaluation

- **Performance statistics** show timings per recording to identify slow processing stages.
- **Token breakdown** shows model token usage in history to compare request costs.
- **Transcript differences** highlight edits in history to make unwanted model changes easy to spot.
- **[Model notes](MODEL_NOTES.md)** retain observations from experiments to guide future model selection.

## Automation

- **Recording controls** provide separate start and stop commands so repeated shortcut events cannot accidentally reverse the recording state.
- **Blocking CLI** returns the recorded transcript as text or JSON with `--start-recording --wait` so scripts can consume dictation directly. Shortcuts must work even when the command starts Handy without a window.

## Build and maintenance

- **Rust editor support** supplies rustfmt and Rust sources in the Nix shell so editors can format and navigate code.
- **SQLite dependency** makes SQLite available during Nix builds so database support builds in isolation.
- **Package release age** delays new npm versions by three days to reduce exposure to newly published bad releases.
- **[Fork workflow](AGENTS.md)** keeps each feature in one commit so follow-up fixes travel with it during rebases.
- **[Upstream sync skill](.agents/skills/sync-upstream/SKILL.md)** uses this log to check that rebasing preserves the fork’s behavior and to identify patches upstream has superseded.
