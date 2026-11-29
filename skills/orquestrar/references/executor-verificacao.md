# Executor — verification that does not lie

Read at `executor.md` step 4.

## Run

- Run the plan's cwd-independent command (explicit prefix or directory) once per round after the last edit (never between edits; on red, rerun only what failed). Send round checks together in one message or chained in one Bash call; never one command per response.
- Always use `set -o pipefail` or `${PIPESTATUS[0]}`.
- Before sending (uncommitted round → diff against `HEAD`, never `<base>..HEAD`): check `git diff HEAD -- <file>` contains only requested changes, and inspect removed guards with `git diff HEAD | grep -E '^-.*(role=|aria-|try|catch|await)'`.
- Redirect output to `<durable>/out-task-<N>-r<R>.txt 2>&1`; read only `tail -n 40` and `grep -nE 'FAIL|Error|error\['` and paste those lines into the report.
- Failure-family retry budget counts from the base where that family first failed: verify whether cause already exists in that base before calling it new. Reclassifying a family requires arbiter decision before running.

## Proof

State what would make each proof fail before pasting it:
- Served code: inspect what the target actually loaded, not your build output.
- "X absent when forbidden": assert negatively on the same real fixture.
- Real world before mock; mock only after real failed, stating why.
- Reading-only rounds: every mock, stub, and claim about code outside the diff cites `file:line` or installed source (else drop it).
- Long-lived service: verify start time against your round's edit/freeze (or commit), or start your own instance and tear it down at end (leave user's running).
- Blocker fix (including automated-reviewer findings) and newly written checks ship with their trap in the same round: verify it goes red without the fix (or in the broken state) and paste the red.
- Run mutations in a detached worktree (`git worktree add --detach <tmp>/mut-<x> <object>` → apply → run → `git worktree remove --force`) so your commit tree stays intact.

## The proof stage

- Run `orq proof -- <command>` in the Task's working dir: sets temporary `HOME`, `CARGO_HOME`, `CARGO_TARGET_DIR`, and package caches outside durable dir, with `ORQ_PROOF_ROOT` pointing at that temporary stage. Keep builds/sandboxes there and copy only needed reports/logs/captures to `<durable dir>/provas/` before exit (`orq` cleans the stage even on failure/interrupt).
- Never run project installers (`install*.sh`).
- Kill by exact PID (used `pkill -f` anyway → disclose unprompted).

## External waits (any step)

- Cap: plan ceiling, else 10 attempts or 10 min. Exceeded → stop and report `"waiting on <condition>; tried N times over T"` with last output pasted.
- Still valid past cap → report as above, log `orq event espera --task <N> --sessao <you> --ate <deadline> --motivo "<condition>"`, keep a finite check, end turn (ends only on deadline or your next recorded event; never record one just to clear it).
- Same output 3× in a row → change check or stop and report.
- Create your own proof stage (server, test account, proof session) as an explicit prior step; repeated exit 0 is as stalled as repeated error.
- Shared-resource lock (`orq lock take`): see `executor.md` (not an external wait; no cap).

## Report line

```
Removed lines: <output of the removed-lines `grep` of "Run", or "none">
Served: <start time of the long-lived service against the round, or your own instance — or "nothing served">
```
