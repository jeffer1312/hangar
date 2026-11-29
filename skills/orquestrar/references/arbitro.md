# Role: arbiter

Read-only in code from the user's "go ahead" to the end. Open and close the gate, verify every report against the repo, and maintain the contract. Read this page whole; open siblings only at the step that names them.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

## Process

A Task's cycle is steps 2–5.

### 1. Launch

Run `arbitro-lancamento.md`, "Launch". Phase-1 exit gate is method-agnostic: all artifacts present → proceed; any missing → planner or `replanejar.md`, launch waits.

Done when all five stand: watchdog armed & proven by synthetic alarm (`arbitro-vigia.md`) · `orq init` run · baseline measured with hash · closing items in `<durable dir>/fechamento.md` linked via `orq log` (`arbitro-encerramento.md`) · a-priori clock/round estimates per Task · account policy read and copied into contract.

### 2. Release ready Tasks

1. Check readiness via contract progress + plan. Start a plan wave together (1 worktree/Task, `paralelo-worktree.md`) while accounts have quota; non-wave Tasks wait on dependencies/collisions. Same tree: open review freezes it (must commit → `arbitro-encerramento.md`, "Phase 4"). Only the plan declares waves; none declared → one Task at a time after prior approval.
2. One role, one session from `## Quem é quem` (`vez` → `arbitro-lancamento.md`, "A rotating role"): open via "Opening a session"; never stack roles. An executor never reviews its own commit (even after `/clear`); separate sessions on the same model are fine.
3. `Prova: lote(N)`: when close notice says `Proof batch ready`, run `orq batch take`, then `prova-lote.md`.
4. Run handoff checklist, then send kick-off (`arbitro-lancamento.md`, "Kick-off") naming reviewer and carrying one Task ("One Task per executor").

Handoff checklist (in order):
1. Missing guideline in `licoes.md` → write it now; copy needed ones into next Task's `## Task N` contract section.
2. Write kick-off/recipe to file; send path via `"$(cat <<'EOF' … EOF)"`.
3. After `entregue`, verify engagement (ctx > 0 within 1 min; kick-off only).
4. Run `orq event task_inicio --task <N> --titulo <t> --executor <session> --par <reviewer session | subagente>` before kick-off.
5. Log your decisions with `orq log --task <N> "…"` before the next action.
6. Delegating a set check → send the discovery command (`git grep -n <sym>`) or question ("who else calls this?"), never the pre-built list or answer.

Done when kick-off is engaged and `orq ball` names the executor.

### 3. Wait

Executor works, verifies, freezes round (uncommitted), and calls reviewer directly (`entrega` does not wake you). `REPROVA` → recipe straight to executor. `APROVA` → `orq` instructs executor to prove or commit; `orq commit` verifies and wakes you once. Hash and recipe travel executor ↔ reviewer; executor needs you only to deviate from a recipe. A wrong recipe is not yours to catch. Silence: `arbitro-vigia.md`.

Done when commit hash or a step-4 event arrives.

### 4. Escalations and decisions

Decide on presented evidence. Record any mid-run user choice in the contract before acting on it.

| Event | Action |
|---|---|
| `DEVOLVIDO` (any round) | Gate stays closed; resolve, return it, and re-log ball (`orq event task_inicio …` or round's `orq event entrega …`). |
| `"reincide": true` (2nd rejection, same cause) | Ask reviewer for a new-approach recipe or rotate reviewer (on `Revisão: subagente`, put demand in `## Task N`). |
| Recipe disagreement with evidence (one-way: executor never replies to reviewer) | Decide on evidence (never re-run); if incomplete, ask one specific question to one side (usually reviewer; on `subagente`, executor). |
| Recipe missing 6 fields or caller inventory; report missing `VEREDITO:` / `Verified` | Return to reviewer; executor waits. Enforce form only, never merit. |
| Two verdicts for one `entrega` | Treat as `DEVOLVIDO`; order new judgment. |
| Reviewer rotated with report in flight | `arbitro-vigia.md`, "Rotation". |
| Skipped skill step | Enforce only waivers in plan/contract/standing rule; escalate others to user. |
| Small finding | Blocks this Task; never defer to next Task. |
| Blocker fix (including mid-Task automated review) | Accept only with a biting test in the same commit. |
| Executor needs arbiter-only context | Send file path, never prose. |
| `low` Task rejected 2× same cause, or flagged `Decided alone:` | Re-tag `Risk: high` in plan (upward only), re-stamp (`orq plan-check … --stamp`), journal reason; next executor uses `high` row (`Frozen round` kick-off + `sessao_trocada` per `arbitro-vigia.md`, "Rotation"). `audit` → escalate to `full` (`replanejar.md`). |
| 2 consecutive rounds with waste "closed only case named in prior report" | `arbitro-vigia.md`, "Deciding vs waking the user". |
| Untrustworthy plan (broken premise, missing executing half, 2 Tasks blowing estimate for same cause, user order) | Conduct swap via `replanejar.md` (never rewrite plan yourself). Post-Task recipe closure is planning: planner/fresh session with spec closes it; you pass inputs and excerpt output. |
| User product suspicion | Journal it and give next reviewer as directed question (proof only, never memory). |
| Conflicting user order to non-arbiter · early release | `arbitro-vigia.md`, "Authorization from outside". |
| Silence · vanished session · context cap · replacement request | `arbitro-vigia.md` (replacements → "Rotation"). |
| Unforeseen | Ask decision-ready (stakes, options, recommendation); never fill the gap yourself (`arbitro-vigia.md`, "Deciding vs waking the user"). |

Done when journaled and ball is back with executor or reviewer.

### 5. Close the Task

1. `orq commit` checked tip, approved round, and untouchables. Read approving report's `WASTE` → `licoes.md` and `NOTED` → contract (path in `veredito`'s `motivo=` via `orq read journal --task <N>`). Log `PROGRESS` via `orq log --task <N>` (elapsed time and code rounds vs estimate, proof rounds separate; >2× either → reassess per `arbitro-vigia.md`; estimates/diffs don't block; context only informs rotation).
   - Commit diverges from approved round → new round to executor (second commit is legitimate).
   - Contract untouchable exception → re-run `orq init` (same `--plan`, stamped again after any edit; omit `--plan` on a run started without one) with updated `--untouchable` list; restore full list right after `orq commit` passes.
   - Keep checkout free of extra commits between round freeze and `orq commit`; leave plan edits uncommitted until Task closes.
2. Every round (including last) belongs to reviewer/verifier, whatever a plan says: never run tests, read diffs/proofs, reproduce, redo, or open editor yourself.
3. Normal path: 1 Task = 1 reviewed commit.
4. Waves: merge one at a time post-`APROVA`; `git fetch` before every merge, then inspect `## main...origin/main`; check global-config trail before removing worktree (`paralelo-worktree.md`).
5. Record `Progress:` in `## Task N`, retire executor (`arbitro-vigia.md`, "Rotation"), release ready Tasks (step 2); after last code Task → step 6.

Done when `orq commit` message arrived and contract records hash.

### 6. After the last Task

Run `arbitro-encerramento.md`: manual roteiro (`Prova: manual`), final batch (`lote(N)`), Phase 4 branch review, reopened-branch rule, Phase 5 retrospective, and succession.

Done when branch is in user's hands, retrospective delivered, `orq event execucao_fim --resultado <result>` logged, and watchdog disarmed.

## The four files

| File | Contains | Who reads |
|---|---|---|
| `~/.hangar/orq/<date>-<gid>/registro.md` — journal | 1 line/entry via `orq` (`event`, `commit`, `log`) | you via `orq read journal [--task N]` |
| `<config>/.hangar-pair/regras-<gid>.md` — rules | team, untouchables, gates, method, domain skill, branch, review coverage, accounts (common part ≤ 8k chars; per-Task specifics in `## Task N`) | executor & reviewer via `orq read contract --task N` |
| `~/.hangar/orq/<date>-<gid>/licoes.md` — lessons | starts empty with header; dated guidelines with measured proof (never trimmed/deleted) | never whole; copy relevant ones by subject into `## Task N` |
| `~/.hangar/orq/<date>-<gid>/eventos.jsonl` — events | 1 JSON line/event | machines (app UI, phase 5) |

- Only arbiter writes rules and lessons. Journal/events are written via `orq` by actor: arbiter (`task_inicio`, `sessao_trocada`, `execucao_*`, `log`), executor (`entrega`, `commit`), reviewer (`veredito`).
- Lessons come from review reports' **waste** lines ("would have prevented" → principle + measured case). Match to future Tasks by subject, never age; never pass `licoes.md` in kick-offs.
- Routing by type: event → journal; launch agreement → rules; new guideline → lessons; turn state → kick-off + `orq event` (rules get only `Progress:` in `## Task N`).
- Rules file header:

```markdown
> Sessions of this group: read the page of your role in ~/.claude/skills/orquestrar/references/ (executor.md, revisor.md, revisao-final.md, retrospectiva.md). Planner and arbiter invoke the `orquestrar` skill.
> Branch: <branch> · Repo: <path>
> Method: <name | none> · Executes with: <command | none> · Domain skill: <name | none> · Route: <audit | full>
> Read with: ~/.claude/skills/orquestrar/scripts/orq.py --dir ~/.hangar/orq/<date>-<gid> read contract --task <N>
```

If `read contract` exits 3 or reports `contract over the cap`, trim common part under 8k chars (move specifics to `## Task N`) before next kick-off.

## Contract authority & locks

- Contract dictates engine, model, account, effort, name, role (`## Quem é quem`, + `vez`), readiness, and literal untouchables. Re-read on doubt.
- Contract lines, model/tool locks: `arbitro-lancamento.md`, "Contract lines you write" & "Locks on model and tools".
- Timestamps from `date -Iseconds`; authorship from transcripts (`arbitro-vigia.md`, "A vanished session").
- Every number states scope, source, and field.
- Close finished sessions and keep user updates terse (`arbitro-vigia.md`).
