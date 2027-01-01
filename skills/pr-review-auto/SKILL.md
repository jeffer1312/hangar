---
name: pr-review-auto
description: |
  Acompanhamento automático de PR no GitHub (CodeRabbit, CI e merge) no repo atual do Hangar.
  Use ao pedir para olhar o CodeRabbit do PR, acompanhar o PR até ficar pronto ou mesclar quando
  estiver verde. Não usar para MR do GitLab nem revisão local.
---

# PR review auto (Hangar, GitHub)

Scope authorized for the named PR only: fix code on the PR branch, commit, push to that branch,
reply to and resolve CodeRabbit threads, and merge when ready (§5). Forbidden: force push, rebase,
`--admin`, closing PR, pushing to `main`, deleting a branch (except the merged local one, §5 step 8), or running
`coderabbit` CLI.

`SKILL_DIR` = this skill's directory; `<repo>` = `gh repo view --json nameWithOwner -q .nameWithOwner`
in PR tree; `<main tree>` = line 1 of `git worktree list`.

## 1. Pick PR and tree

1. Get PR number from request or `gh pr view --json number,headRefName`.
2. Run `gh pr view <N> --json headRefName,author,isCrossRepository,maintainerCanModify,state`.
3. Locate the branch checkout via `git worktree list`:
   - Current cwd → work here.
   - Another live session's cwd (`hangar-send --list`) → hand over via
     `hangar-send <session> "Rode a skill pr-review-auto no PR #<N>."`, tell the user who got it,
     and stop.
   - Not checked out → ask user where to check it out (never create a worktree or switch `<main tree>` on your own).
   - Cross-repo PR with `maintainerCanModify: false` → reply to threads only; report needed fixes.
   - Someone else (another login) watched this PR before you and you will fix, push or reply in it
     (e.g. finishing another author's PR) → post once, before your first commit or reply, the takeover
     line `gh pr comment <N> --body "pr-review-auto: assumido por <your login>"` (skip if the newest such
     line is already yours). Their watch sees it at its next poll and stops. Before each push, reply
     (§4) or merge (§5), re-read the newest takeover line (`--once`, `taken_over_by`) and stop if it names another
     login; this narrows the window for two sessions publishing on the same branch, it does not close it.
4. Check `git status`: exclude foreign dirty files from all commits.
5. Read the full PR description, comments and reviews (`gh pr view <N> --json title,body,comments,reviews`
   and `gh api --paginate repos/<repo>/pulls/<N>/comments`) before analyzing or fixing anything: what the
   author wanted to change, why, what they tested, what they did not test and what they left out. In your
   own analysis, a choice the description explains is not a defect by itself. The description states
   intent, it does not prove the code right: with contrary evidence it is still a defect, so fix it or
   report it to the user with that evidence. CodeRabbit items still follow §3.

## 2. Watch

Arm **Monitor** (`timeout_ms: 1800000`; keep exactly one per PR):

```bash
python3 -u "SKILL_DIR/scripts/pr_watch.py" <N>
```

Polls GitHub every 20 s, prints actionable events only (your own push, CodeRabbit still pending or a fixed
check stay silent), and persists state in
`~/.cache/hangar-pr-watch/` (`--once` prints snapshot + `ready` for one-off checks, never loops).
Your own notes never wake the watch — including notes the user wrote by hand under the same GitHub
account. Re-arm the same command silently (no `--reset`) on `{"control":"window_ended"}` or Monitor
expiry; on `{"control":"expired"}` (24 h), inform user and stop. The watch runs until `closed`,
`taken_over` or `expired`, also after `ready` when the PR stays unmerged (§5). After arming, **end the turn** (no
sleeps, crons, or periodic updates).

## 3. Handle events

| Event | Action |
|---|---|
| `change` | Process new items below in order, then end turn. |
| `ready` | Go to §5. |
| `checks_missing` | All else is ready, but `missing` never showed up on this head in 10 min. See `gh run list --commit <head>`: `[skip ci]` in the commit → push an empty commit without it; `CodeRabbit` → comment `@coderabbitai review`; run waiting for approval, or a repo without these workflows (a fork) → tell the user, do not merge. |
| `taken_over` | Tell user `by` took over the PR, stop (the script already exited; do not re-arm). |
| `closed` | Report merged/closed PR, stop. |
| `query_failed` | Warn once (script retries). |
| `query_recovered` | Run `--once` and continue. |
| `crashed` | Report `error`, stop. |
| `state_reset` | Replay follows — skip items already done in log. |

`change` is one short line: failed checks, `mergeable`, CodeRabbit status, count of open threads and ids (`threads` =
`root_comment_id`, the others = comment/review id; `truncated` = lists cut). Run `--once` for the detail, then in order:
1. **`threads`** (`last_by` ≠ you): read full thread (`gh api repos/<repo>/pulls/<N>/comments` or
   `url`) against current code. Fix every valid point (small ones included). Reject only factually
   wrong or out-of-scope points with **one** reply (`@coderabbitai` + evidence), then resolve
   (unresolved threads block `ready`).
2. **`replies_in_resolved_threads`** (event only, not in `--once`; read with `gh api repos/<repo>/pulls/comments/<id>`; `truncated` → also read the newest of `gh api --paginate repos/<repo>/pulls/<N>/comments`): ignore agreements; handle new objections like open threads.
3. **`reviews_on_head` (`nitpicks: true`)**: read `gh api repos/<repo>/pulls/<N>/reviews/<id>` and
   handle each nitpick identically; if any nitpick was skipped, post one top-level `@coderabbitai`
   comment listing which and why.
4. **`bot_comments`** replying to you: ignore agreements; analyze new technical objections.
5. **`coderabbit: "NEUTRAL"` or `"SKIPPED"`** (concluded without reviewing this head: rate limit, every changed file in a path CodeRabbit filters out, or more files than its limit): run
   `code-review` skill once (`high <N>`; without it, run stack reviewer on `gh pr diff <N>`), fix
   valid findings (§4), log rest, then run
   `python3 SKILL_DIR/scripts/pr_watch.py <N> --mark-local-review <last-pushed-head>`. For a
   subsequent head that only adds those fixes, mark it with `--mark-local-review <head>` without
   re-reviewing. A head whose only commit above the marked one (`local_review` in `--once`) is a
   merge of `origin/main` (after `git fetch origin`,
   `git rev-list --no-merges <marked>..<head> ^origin/main` prints nothing) inherits the review: mark it
   without re-reviewing and treat it as no new work; a merge whose conflicts you resolved by writing code
   (not just picking a side) gets that resolution reviewed (`git show --remerge-diff <merge>`). The mark
   gives `ready` right away: the merge does not wait for CodeRabbit.
6. **`failed` checks**: `gh run view <run> --log-failed`. Caused by PR → fix. Known flaky/infra →
   `gh run rerun <run> --failed` once (fails again → report and stop). Unrelated non-flaky → report
   and stop (do not merge).
7. **`mergeable: CONFLICTING`**: `git merge origin/main` (never rebase), resolve, commit.

Maintain `~/.cache/hangar-pr-watch/<owner>_<name>_<N>.log.md` (thread/review id, decision, fix
commit, reply); read after compaction so you never reply twice to the same item.

## 4. Publish a round

1. Stage round files by explicit path; commit with descriptive English message (`fix(scope): …`),
   never the branch name.
2. Push to PR branch. When the review hook blocks the first push, run stack reviewer once on the
   round diff, apply valid fixes, and push again (fixes from reviewer need no second review). Skip
   `scripts/verificar-local` (PR CI is the gate).
3. Reply once per fixed thread and resolve:
   ```bash
   gh api repos/<repo>/pulls/<N>/comments/<root_comment_id>/replies \
     -f body="@coderabbitai Corrigido em <sha>. <what changed>."
   gh api graphql -f query='mutation($t:ID!){resolveReviewThread(input:{threadId:$t}){thread{isResolved}}}' -F t=<thread_id>
   ```

## 5. Ready → merge

The script computes `ready` (open, non-draft, mergeable, CodeRabbit `SUCCESS` on the head or
`NEUTRAL`/`SKIPPED` marked for that head as in §3 step 5, zero unresolved threads, every check terminal with
none failed, `merge-gate` and `ci-gate` in `SUCCESS`); the event also waits for 90 s without a new thread, review,
comment, failure or head. Nitpicks are not tracked.

1. Confirm every nitpick in your log is handled, and verify
   `python3 SKILL_DIR/scripts/pr_watch.py <N> --once` returns `ready: true` on the same `head`, which includes `taken_over_by: null`
   (else keep watching).
2. Never ask the user before merging, also when the description lists a changed rule under `## Regras alteradas`:
   name each changed rule in the report (step 9).
3. Merge: `gh pr merge <N> --merge --match-head-commit <head>` (merge commit; GitHub deletes the remote branch
   on its own; fails if new commit arrived). `main` requires no approval: `viewer_permission` `WRITE`, `MAINTAIN` and `ADMIN` all merge, so
   never report the PR as waiting for an admin.
4. Not merged: GitHub refused → tell the user its exact message; `viewer_permission` `READ` or `TRIAGE` → tell the
   user the PR is ready and needs someone with write access. Then run `python3 SKILL_DIR/scripts/pr_watch.py <N> --hold-ready`
   (this same state is not announced again after a re-arm), keep the Monitor running and end the turn. Late CodeRabbit threads, reviews and failing checks are
   handled as in §3; stop on `closed`, `taken_over` or `expired`.
5. Stop Monitor via **TaskStop**.
6. Move the board cards of the issues the PR closed to the done column:
   `python3 SKILL_DIR/scripts/board_done.py <N>` (failure → report it; never say the card moved).
7. In `<main tree>` (if on `main` and clean): `git fetch origin && git merge --ff-only origin/main`
   (if dirty or non-FF, just report it).
8. Delete the local PR branch. The PR author chose its name: let the shell read it into a quoted variable, never paste it
   into a command:
   ```bash
   git fetch --prune origin && branch="$(gh pr view <N> --json headRefName -q .headRefName)" &&
     git merge-base --is-ancestor "refs/heads/$branch" origin/main && git branch -D -- "$branch"
   ```
   Git refuses while a worktree
   has it checked out: leave it, never remove the worktree or force it; not an ancestor (local commits outside the PR) →
   leave it and say so in the report.
9. Report: PR, merge commit, changed rules, fixed vs answered summary, board lines, local branch deleted or kept, and `gh run list --branch main -L 1`.

User says stop → **TaskStop**, do not resume.
