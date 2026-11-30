# Tasks in parallel (one worktree each)

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

Default is parallel: Tasks passing all four conditions share a wave (1 writer/worktree, independent gates). Within one tree, executor still parallelizes disjoint file sets via subagents (`executor-subagentes.md`).

## Four conditions (all required)

Planner audits them in phase 1 with the user (`planejamento.md` exit-gate item 3): `preparar-plano` runs files per Task × `git merge-tree` (files from steps' text) and pastes output (prose claims don't substitute; arbiter never deduces later). New repo: audit condition 3 on design.

1. **Disjoint regions:** shared file only in plan-named regions with untouched lines between them (verified in steps' text); insertions into shared lists use distinct declared anchors, never both at end.
2. **No symbol crosses:** nothing Task A creates/modifies is consumed by Task B (check consumers, not just writers).
3. **No shared state:** same store, singleton, registry, cache, or table = coupled regardless of files.
4. **Isolated verification:** each Task's verification runs alone in its worktree.

Any fails → later wave after colliding Task. Wave size ≤ plan's `Paralelo:`; release whole wave while accounts have quota. Trigger passed → plan carries per-worktree setup below.

## Unchanged invariants & setup

One writer/tree; reviewer judges each Task's branch tip; arbiter stays read-only; untouchables, explicit staging, no `--amend`, and 6-field recipes still apply.

```bash
BASE=$(git rev-parse HEAD)          # HEAD at release after merges — record per Task
git worktree add /path/wt-t2 -b <work>-t2 "$BASE"
git worktree add /path/wt-t3 -b <work>-t3 "$BASE"
```

- One executor session per worktree (`arbitro-lancamento.md`, "Opening a session"), kick-off carrying worktree path, branch, and `Expected HEAD` = `$BASE`. Close with `orq commit --task <N> --hash <hash> --repo <worktree>`.
- Contract records per Task: `$BASE`, worktree, branch, merge order, plus that phase 4's fresh final review (`first $BASE..tip`) is where Tasks first meet.
- Per-worktree costs: own dependencies; plan declares per-Task isolated resources (ports, data dirs); shared resources (device, display, external account) use `orq lock take`/`release` (`executor.md`; holder releases before closing work; arbiter checks lock holder on unexplained idle); shared additive files (i18n, exports) follow declared block order, never append-at-end.
- Shared git hooks: worktrees never run `git merge main` or installers; arbiter integrates in main checkout; only user disables hooks.

## Integration (arbiter, mechanical)

Merge one branch at a time, only after its `APROVA` (only the reviewer's `APROVA` closes a gate), when `git status --porcelain --untracked-files=no` is empty (pause merges while any round is open on main line):

```bash
git merge --no-ff <work>-t2
# run plan's `Integração:` commands here
```

- **Merge conflict:** never resolve yourself — losing Task gets a correction round on merged base with the same executor (fresh worktree off merged tip, approved diff as reference, only its region redone). Exception: positional conflict in a file declared in plan's `Aditivos:` — resolve by merge strategy and prove by content (key counts each side before/after, zero value changes).
- **`Integração:` red (after each merge; isolated `APROVA` proves only right alone):** return to that Task's executor on main line — dirty tree, frozen round, reviewer `APROVA`, then commit.
- **Wave cleanup (before closing batch):** run trail check `grep -rl "<worktree path>" ~/.local/bin <agent config dirs> <service unit dir>`, then `git worktree remove` each (no orphan worktrees).
