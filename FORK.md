# Handy fork changes

Keep one section per fork commit, oldest first, in the order shown by `git log --reverse --format=%s upstream/main..HEAD`. Use stable names without commit IDs. Update the section when a change evolves and remove it when upstream fully covers the need.

## OpenRouter transcription

**What** — OpenRouter is an optional speech recognition backend. Local transcription remains the default.

**Why** — Transcription and post-processing can use different providers, credentials and models.

## Upstream sync skill

**What** — The [sync-upstream skill](.agents/skills/sync-upstream/SKILL.md) follows the fork's completion rule for everyday changes and checks upstream rebases against this log.

**Why** — A rebase can silently drop a change or leave a patch that upstream already covers.

## Post-processing debug logs

**What** — Debug logs include the provider and the text returned by the model.

**Why** — The raw response helps trace unexpected edits back to the model or Handy.

## Fork workflow

**What** — [AGENTS.md](AGENTS.md) directs agents to keep drafts local while the approach is open, fold fixes into their feature commits and automatically push and verify completed work on `fork`.

**Why** — The user can settle design choices before publication without having to request a push for every finished change.

## Recording controls

**What** — The CLI provides separate `--start-recording` and `--stop-recording` commands alongside the toggle. Start and toggle also work when Handy launches.

**Why** — The first shortcut press should work even if Handy is closed, and repeated start or stop events should leave recording in the requested state.

## Rust editor support

**What** — The Nix development shell supplies rustfmt and Rust sources.

**Why** — Editors can format code and navigate the standard library using the project toolchain.

## History performance statistics

**What** — History shows processing timings for each recording.

**Why** — Per-stage timings reveal where dictation slows down.

## Post-processing reasoning control

**What** — Users can toggle model reasoning for post-processing.

**Why** — This makes it possible to compare output quality and latency with reasoning enabled or disabled.

## History token breakdown

**What** — History shows model token usage for each request.

**Why** — The breakdown helps compare the cost of different prompts and models.

## History transcript differences

**What** — History highlights edits between the original and post-processed transcripts.

**Why** — Unwanted corrections are easier to spot in long recordings.

## Model observations

**What** — [Model notes](MODEL_NOTES.md) record observations from transcription experiments.

**Why** — Prior results guide model selection and future experiments.

## Transcript cleanup and paste behavior

**What** — The prompt removes hesitations in context, preserves Czech developer slang and leaves spoken requests unanswered. The word filter defaults to off. Upgrades preserve custom prompts and explicit filter choices. Handy joins model output into one line before pasting.

**Why** — The model needs context to distinguish a hesitation from a meaningful “hmm”. A pasted newline can accidentally send a message.

## Waiting for a recording from the CLI

**What** — `--start-recording --wait` returns the transcript on stdout as text or JSON. Local transcription workers start before CLI parsing so their private flags remain valid.

**Why** — Scripts can consume dictation directly without reading the clipboard.

## Package release age and CLI completion fixes

- **Package installs** — Bun waits three days before accepting newly published npm versions to reduce exposure to bad releases.
- **Hidden startup** — Handy initializes shortcuts when a waiting CLI starts it without a window so the user can stop recording.
- **Response delivery** — Handy closes the write side after sending the transcript so the waiting client receives end-of-file and exits.

## Speech recognition experiment presets

**What** — Presets save combinations of transcription and post-processing settings.

**Why** — Switching between known configurations makes model comparisons repeatable.

## SQLite in Nix builds

**What** — The Nix package declares SQLite as a build dependency.

**Why** — Database support must build in isolation without relying on host libraries.

## Retry failed dictations

**What** — Handy retries temporary provider failures twice, respects short provider delays and shows the reason for post-processing failures. The tray can retry the failed step of the latest saved dictation and copy the result.

**Why** — A rate limit or lost connection should not cost a recording. Retrying just post-processing avoids sending the audio again after a key is renewed.
