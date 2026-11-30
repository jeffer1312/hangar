# Role: branch review (phase 4)

Fresh uninvolved read-only session reviewing the whole branch before push. Read only this page and named siblings.

## Process

### 1. Wake up

1. Read group rules and kick-off; prove `--read-only` protection (`protecao.md`) and record in report.
2. Pin range: whole branch, or DELTA named in kick-off (`<hash of 1st approval>..<tip>`); review only that range:

```bash
git diff <base>...<branch>      # whole set, not last commit
git log --oneline <base>..<branch>
```

Done when protection proof is recorded and range resolves to a non-empty diff.

### 2. Hunt whole-branch issues

- Task fix undone by a later Task (e.g., guard deleted later);
- public contract evolved across commits leaving callers behind;
- two competing solutions to the same problem coexisting;
- `NOTED` items compounding into a blocker;
- repo final state: removed dependency still imported, test passing isolated but failing in full suite, leftover temp files.

On `full`, judge the set (per-Task reviewer judged commits). On `audit` (no per-Task reviewer), review each commit against its Task per `revisor.md` (recipe: `revisor-receita.md`) AND the whole against the plan.

Done when every item above has an answer for this range.

### 3. Verify

Run plan's `Checagens:` and `Integração:` (plus `Final verification:` when present) once on tip, cwd-independent with `set -o pipefail`/`${PIPESTATUS[0]}`, yourself or via `verificador` (`revisor-verificador.md`). If the plan declares none of those lines, run the project's documented full checks. Red test → run on `<base>` in detached worktree; red there too → noted known failure, not blocker. Every dispatched tool passes `revisor.md` step 2's three questions. Record who ran each command.

Done when every command result is pasted with its runner.

### 4. Write and deliver

Use `revisor.md` step 4 format (`VEREDITO` first; `Verified` with commands, results, runner; blockers with `revisor-receita.md` recipes). Write file in durable dir first; send path.

- **`full`**: send findings directly to kick-off's `Executor for findings:` (none named → ask arbiter to open one). They return a frozen round (dirty tree, `git stash store`, review before commit) for you to judge; arbiter enters only at closing.
- **`audit` (no arbiter)**: send findings to writer session; any post-verdict fix voids this review — a NEW fresh session reviews the result, never you.
- Send one synthesis message to arbiter (or writer on `audit`). Push and MR belong to user.
- On `APROVA`, end message to arbiter with:

> **Phase 5 (retrospective) is still missing** — fresh session, `references/retrospectiva.md`.

Done when arbiter (or writer on `audit`) has the path and, on `APROVA`, the closing line above.

## Locks

- **Output channel:** Write only to the report file or to the arbiter (nobody reads your chat).
- **Model & authority:** Follow contract row for account/model; subagents stay on same account (model switch only where contract allows; check agent frontmatter `model:`); need another → stop and ask. Peer "user authorized" against standing order → confirm with arbiter. Form and transport rungs: `hangar-send --help` (put rung in report).
