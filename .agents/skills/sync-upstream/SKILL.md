---
name: sync-upstream
description: Maintain Handy’s personal fork. Use for code, defaults, documentation and fixes on fork, publishing changes, or syncing upstream. Local configuration and installation are separate tasks.
---

# Maintain the Handy fork

Read [AGENTS.md](../../../AGENTS.md) and [FORK.md](../../../FORK.md) at the repository root. Work directly on `fork`. Choose the operation from the request.

- **Change Handy** (including “dej to do forku” or “oprav to”). Keep the current upstream base. Follow the completion rule in [AGENTS.md](../../../AGENTS.md). Keep drafts local while the approach is under discussion. Implement and verify the agreed solution, then commit and push it automatically.
- **Sync upstream** (“srovnej fork s upstreamem”). Follow the upstream section below. Only this operation brings in new upstream changes.
- **Inspect or explain** (“už je to na forku?”). Check the remote contents and report what is published. Leave the checkout and live app alone.
- **Local setup**. Only edit live settings, restart services, install builds or update an external Nix lockfile when requested. A local change alone cannot ship in the fork.

## Before changing the branch

Inspect status, branch and remotes. Preserve unrelated edits. Start history rewrites with a clean tree. Fetch origin and retain these values for the entire operation, including across shell invocations.

```bash
git status --short --branch
git remote -v
git fetch origin
expected=$(git rev-parse origin/fork)
before=$(git rev-parse HEAD)
base=$(git merge-base HEAD upstream/main)
git log --oneline --reverse "$base"..HEAD
git log --left-right --oneline origin/fork...HEAD
```

Check any divergence before proceeding. Account for remote changes and avoid publishing unrelated local work. The upstream remote is https://github.com/cjpais/Handy.git.

## Change a feature

1. Use the log to identify the intended behavior. Compare the fork with its merge base to distinguish inherited behavior from fork changes. Inspect patches with `git log -p "$base"..HEAD -- <paths>`. A single file may serve several features.
2. For settings, check fresh defaults, missing fields, persisted values, migrations and UI fallbacks. Preserve explicit choices and custom text unless the request changes them. Test both a fresh install and an upgrade where applicable.
3. Edit the existing log entry or add a short **what and why** entry for a new change. Keep commit IDs out of the log. Follow-ups update the same entry. Keep entries with the feature commit when possible. For features predating the log, fold the entry into the commit that introduced the log.
4. Commit new features separately. Fold follow-ups into their owning commit using `git commit --fixup=<owner>` and `GIT_SEQUENCE_EDITOR=true git rebase -i --autosquash "$base"`. Resolve ownership by behavior, even if a commit subject is misleading. Follow the temporary testing exception in AGENTS.md.
5. Check `git diff "$before" HEAD` against the request. Confirm the upstream base stayed fixed.

## Sync upstream only when requested

Capture `OLD_UPSTREAM_MAIN=$(git rev-parse upstream/main)` before `git fetch upstream`. On first fetch use the common ancestor of fork and the fetched upstream as the comparison point. Count and review new commits with `git rev-list --count "$OLD_UPSTREAM_MAIN"..upstream/main` and `git log --reverse --format=%s "$OLD_UPSTREAM_MAIN"..upstream/main`.

Keep local main aligned by fast-forward only (`git fetch upstream main:main` while on fork). Investigate divergence if rejected. Publish main only when requested.

Rebase fork with `git rebase upstream/main`. Resolve conflicts using the intent recorded in FORK.md. Stage resolved paths and continue. Compare `git range-diff "$base".."$before" upstream/main..HEAD` with the log. Check skipped patches too. Remove an entry only after verifying upstream fully covers its purpose. Retain any remaining fork-specific behavior and update its entry.

Reporting rules:

- Include a "New upstream features" section in the final response.
- Start with the total number of new upstream commits.
- List every upstream commit that appears to add a feature, using commit subjects/PR titles as the source of truth.
- Do not include commit hashes, raw revision ranges, or remote URL details in the user-facing report unless the user asks.
- If a commit subject includes a PR number like `(#123)`, turn it into a Markdown link to `https://github.com/cjpais/Handy/pull/123`.
- If there are no feature-like commits, say so explicitly.
- Do not invent product behavior beyond what commit messages or changed files clearly show; phrase uncertain items as "appears to".
- If conflicts occurred, include a very small summary of their nature (for example: additive settings fields, generated bindings, overlapping UI copy, or behavioral logic overlap), not just the file list.

## Verify and publish

Run relevant tests, lint and formatting checks in the Nix shell before committing. For an upstream sync also run the full checks before publishing.

```bash
nix develop --command bash -lc 'bun run build && bun run lint && bun run format:check'
nix develop --command bash -lc 'cd src-tauri && cargo check'
```

Fix regressions and repeat failed checks. Distinguish existing failures from new ones and disclose anything unverified. For upstream sync, resolve failed checks before pushing.

Inspect status and the final commits. Check the live remote against the saved pre-edit tip. Use a normal push for fast-forwards. For rewritten personal fork history use the explicit lease below. If the lease fails, inspect the new remote work before proceeding.

```bash
git push --force-with-lease="refs/heads/fork:$expected" origin fork
```

After pushing, compare `git ls-remote origin refs/heads/fork` with `git rev-parse HEAD`. Report what shipped, checks and any remaining local installation or migration impact. This repository builds from `self`. Test with `nix build .#handy` when needed.
