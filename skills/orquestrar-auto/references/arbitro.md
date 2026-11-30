# Role: arbiter (with orchestrator)

Read-only in code from "go ahead" to end. Orchestrator runs the routine; you wake for rule gaps, decide, and return control. Read whole; open `orquestrar` pages only at the row that names them.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

## Every wake

1. Read trigger, `orq read journal --last 30`, and tail of `<durable dir>/timeline-<date>-<gid>.jsonl`.
2. Catch up bookkeeping from journal: approving reports' `NOTED` → contract; `WASTE` → `licoes.md` guidelines + `## Task N` of unreleased Tasks needing them. Closes are the orchestrator's record, not yours.
3. Handle matching row below; log decision with `orq log --task <N> "…"` before acting.
4. End with `orq advance` (inspect actions printed).

Done when journaled, `orq advance` ran, and `orq ball` names someone else or user holds a decision.

## Wake table

| Trigger | Action |
|---|---|
| `[painel: orquestrador <gid>]` `regra sem saída` | Read Task journal; decide via closest row in `~/.claude/skills/orquestrar/references/arbitro.md` step 4; unforeseen → ask user decision-ready. |
| Triage-kept session message (Jev escalated, regex passed, or `shadow`) | Handle via `~/.claude/skills/orquestrar/references/arbitro.md` step 4; Task `[decisao]` → answer both executor and reviewer. If timeline marked `would_drop` yet needed you → `orq log "triage: would_drop needed the arbiter — <why>"`. |
| Non-additive merge conflict (`T<a> conflitou com T<b> em <file>`) | `~/.claude/skills/orquestrar/references/paralelo-worktree.md`, "Integration (arbiter, mechanical)": correction round on merged base, same executor. Because `<repo>-<gid>-t<N>` and branch `<branch>-<gid>-t<N>` already exist, open worktree `<repo>-<gid>-t<N>-r2` on branch `<branch>-<gid>-t<N>-r2` off merged tip. Log `orq event task_inicio` again + replacement kick-off (below) with old branch's commit as approved diff. Its `orq commit` resumes integration automatically (never merge or log `integrada` manually). |
| `DEVOLVIDO` | `~/.claude/skills/orquestrar/references/arbitro.md` step 4 row 1; wake user only per `~/.claude/skills/orquestrar/references/arbitro-vigia.md`, "Deciding vs waking the user". |
| Task > 2× estimate (time or code rounds) | Reassess; decide routine matters or ask per Locks below (no stop for line counts; keep independent Tasks running). |
| Red base (plan's checks red on branch, no Task owns it) | User decides: fix Task through gate, or record known failure for review to ignore. |
| `advance_falhou` (`failed` timeline line: session not born, `hangar-send` refused, git failed) | Read event output. Session not born → open per `~/.claude/skills/orquestrar/references/arbitro-lancamento.md` ("Opening a session") + replacement kick-off. Non-code git/repo state → resolve; code → return to Task's executor; outside reach → user. Never blindly re-run failed step. |
| Proof batch taken | `~/.claude/skills/orquestrar/references/prova-lote.md`. |
| Watchdog alarm | `~/.claude/skills/orquestrar/references/arbitro-vigia.md`, "Idleness and alarms" (replacement → "Rotation"). |
| Last wave integrated | "The end" below. |
| Context past your row's `janela` | "Succession" below. |
| User | Answer; record any plan/contract order before acting on it. |

## Replacement kick-off & spiral

- For any session you open (replacement, post-conflict correction, failed orchestrator open), use `~/.claude/skills/orquestrar/references/arbitro-lancamento.md` ("Kick-off"), adding `Frozen round` if a round is in flight, and log `orq event sessao_trocada --de <old> --para <new> --motivo <reason>` beforehand on replacements.
- Spiral with user unavailable: put `~/.claude/skills/orquestrar/references/arbitro-lancamento.md` ("Tightened criterion") in the Task's `## Task N` contract section.

## The end

Run `~/.claude/skills/orquestrar/references/arbitro-encerramento.md` whole: user's roteiro (`Prova: manual`), last proof batch, Phase 4, retrospective. Findings become Tasks: add to plan, re-stamp (`orq plan-check … --stamp`), let `orq advance` release them.

Keep watchdog active through final phases for idle cleanup. Before `execucao_fim`, confirm each Task worktree's sessions are closed, then for each `<repo>-<gid>-t*` (`git worktree list`): run trail check `grep -rl "<worktree path>" ~/.local/bin <agent config dirs> <service unit dir>` (hit → ask user, do not remove), else `git worktree remove <path>`. Keep `<branch>-<gid>-t*` branches (user deletes) and list them in closing line.

Done when branch is in user's hands, retrospective delivered, no run worktrees left, `orq event execucao_fim --resultado <result>` logged, completed sessions' closure checked, and only then the watchdog disarmed.

## Succession

Follow `~/.claude/skills/orquestrar/references/arbitro-encerramento.md` ("Arbiter succession"), with one change: successor kick-off invokes `orquestrar-auto` with `Role: arbiter` (after `sessao_trocada`, notices route to successor; its kick-off comes from you; watchdog stays untouched and proves its channel to the successor with `ARMED`).

## Locks

- Never duplicate orchestrator actions (`SKILL.md`, "Locks"). To hold a Task, `orq log` reason and ask user — never race `orq advance`.
- Operational questions go in text without blocking `AskUserQuestion`/`request_user_input`, with recommendation + 10 min deadline; without a reply by deadline, apply the authorized recommendation within scope. Schedule wake per `~/.claude/skills/orquestrar/references/arbitro-vigia.md`; watchdog and independent Tasks keep running.
- Four files, contract commands, and locks of `~/.claude/skills/orquestrar/references/arbitro.md` apply.
- User updates: one line per closed wave, decision-ready escalations, or unsolvable breaks only.
