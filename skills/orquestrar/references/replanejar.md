# Replanning midway

A procedure (not a role): smaller phase 1 over remaining work only. The only door for switching methods or escalating `Route:`.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

## Triggers

- User ordered it.
- Fallen central premise: a recorded plan decision proved false and >1 future Task depends on it.
- Lame method: executing half missing on machine, or user switches method.
- Stuck Task before gate: >3h since `task_inicio` with no `entrega` in `eventos.jsonl` (late signal: 2 consecutive Tasks >2× estimate for same cause).
- Route escalation `audit` → `full` (`planejamento.md`).

Arbiter proposes ("replan, or keep patching? cost so far: X"); user decides. Arbiter never replans alone or rewrites their own plan.

## Who rewrites (fresh replanner session + user)

- New session or user's planning session; output counts only with user's "go ahead".
- Arbiter delivers inputs and freezes group: no new Task opens; in-flight Task finishes round or stops as a frozen round (`executor.md`) — never a dirty tree in limbo.
- Replanner reads in order:
  1. Base `git log` (merged Tasks are facts).
  2. In-flight work (unmerged commit, uncommitted worktree diff, frozen round) → explicit decision in new plan: adopt, review, or discard.
  3. Contract, lessons, and journal (`regras-<gid>.md`, `licoes.md`, `orq read journal --last 1000`): settled guidelines become starting points.
  4. Review reports (each round's `WASTE` line).
  5. `eventos.jsonl` (actual clock/rounds per Task; fallback to `git log`/transcripts).
  6. Old plan last: inherit what still holds, don't defend it.

## The new plan

- Covers remaining work only; put merged Tasks in `## Base (previous phase)` with hashes without renumbering.
- Written 100% in contract's method (no mixed format; `Method: none` → new orchestration plan per `planejamento.md` pointing to user's plan).
- Save as `<work>-fase-final` (or `v2`) beside old plan; put a pointer notice at top of old plan and never delete it.
- Pass every item of phase 1 exit gate (`planejamento.md`) using previous phase's real numbers as estimate base.
- Re-ask team (propose from history), branch (`planejamento-equipe.md`, phase 2; "stay here" is valid), and route (may escalate `audit` → `full`, never downgrade).

## Rewriting the contract

1. Arbiter (previous, or replanner taking over by user's recorded decision via `arbitro-encerramento.md` succession) rewrites `regras-<gid>.md` from scratch from phase-2 skeleton pointing to new plan (common part ≤ 8k chars, per-Task specifics in `## Task N`, read via `orq read contract --task N`). Keep live guidelines; dead Task guidelines become one `orq log` line.
2. Keep the same journal: log one `orq log` line (reason, what died of old plan, base hash).
3. Future kick-offs point to new plan and rules. Continuing sessions get a new kick-off; replaced ones retire via usual rite (read transcript, recover work).

## Miniature replanning (foreseen in plan)

When a plan declares a Task's recipe closes mid-run ("Task N depends on Task N-1's measurement"):
- Planner (or fresh planning session with spec + measurement doc) closes it — never arbiter. Arbiter delivers inputs, receives closed recipe, and excerpts it into kick-off.
- Follow phase-1 step format (three request outcomes + WHEN of each call, `planejamento.md`); skip repeating exit gate.

## Boundaries

Not an execution audit (phase 5). Never reopens approved Tasks (defects in merged Tasks become new Tasks). Team, account, and branch stay user's decisions. Two replannings in one work → stop and discuss the work itself with user.
