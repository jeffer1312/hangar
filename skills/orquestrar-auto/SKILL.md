---
name: orquestrar-auto
description: |
  Dispara SÓ quando o usuário pedir `orquestrar-auto` pelo nome ou num kick-off com `Role: arbiter`
  que a nomeie (orquestração com `orq advance` sem modelo). Nunca ativar para `orquestrar` sem
  "auto", nem inferir por tamanho, risco ou execução comum de plano.
allowed-tools: Bash(hangar-send:*), Bash(git status:*), Bash(git log:*), Bash(git diff:*), Bash(git show:*), Bash(git branch:*), Bash(git grep:*), Bash(tmux display:*), Bash(date:*)
---

# orquestrar-auto — router (planner & arbiter)

Invoke only when user names `orquestrar-auto` or on an arbiter-succession kick-off naming this skill (`orquestrar` without "auto" → that skill).

Same pipeline as `orquestrar` (phases, roles, contract lines, locks, `orq`), except from launch on a model-free program (`orq advance`, run after every commit/verdict/delivery and every watchdog cycle) releases ready Tasks, opens executor/reviewer from `## Quem é quem`, sends kick-offs from this skill's molds, merges, runs `Integração:`, and takes proof batches. Arbiter wakes only for decisions without a rule.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`. Wherever an `orquestrar` page writes `${CLAUDE_SKILL_DIR}`, use `~/.claude/skills/orquestrar`.

## Phases

| Phase | Who | Read |
|---|---|---|
| 0–1. Research, spec + plan | planner + user | `~/.claude/skills/orquestrar/references/planejamento.md` (+ `~/.claude/skills/orquestrar/references/planejamento-equipe.md`) + additions below |
| 2. Launch | arbiter | `references/lancamento.md` (never regular `orquestrar` launch) |
| 3. Execution | orchestrator + executor + reviewer | arbiter: `references/arbitro.md` |
| 4–5. Branch review, retrospective | fresh sessions | fired by arbiter from `references/arbitro.md` |

Phase-1 additions (in plan & contract before approval):
- Route is `full` (work fitting `audit` runs under `orquestrar` — tell user in one line).
- Use this work's configured record (UI/LLM) and link it to gid at launch without importing defaults/prior runs or regenerating choices; names belong to current work.
- `## Quem é quem`: `papel` written verbatim `executor` and `revisor`; `executor` `sessão` ends in `*` (1 session/Task); every orchestrator-opened row carries its full `abertura` cell.
- Every file shared by two wave Tasks is declared additive in plan with insertion discipline (`~/.claude/skills/orquestrar/references/paralelo-worktree.md`, "Unchanged invariants & setup"); conflict elsewhere wakes arbiter.
- Plan carries a-priori estimates (time + rounds per Task).

## Who reads what

Only planner and arbiter invoke this skill; other roles read only their `orquestrar` page via kick-off.

| Role | Page | Trigger |
|---|---|---|
| planner | `~/.claude/skills/orquestrar/references/planejamento.md` | user requested work; no kick-off |
| arbiter | `references/arbitro.md` (+ `references/lancamento.md` at launch) | selected as arbiter in work config |
| executor | `~/.claude/skills/orquestrar/references/executor.md` | kick-off `Role: executor` |
| reviewer | `~/.claude/skills/orquestrar/references/revisor.md` | kick-off `Role: reviewer` |
| branch review | `~/.claude/skills/orquestrar/references/revisao-final.md` | kick-off `Role: branch review` |
| retrospective | `~/.claude/skills/orquestrar/references/retrospectiva.md` | kick-off `Role: retrospective` |

- `orq` renders `references/kickoff-executor.md` and `references/kickoff-revisor.md`; edit only via this skill's repo.
- Roles are declared, never inferred; refuse a contradicting one.

## Locks

- All locks of `~/.claude/skills/orquestrar/SKILL.md` ("Contract lines", "Locks (planner & arbiter)") apply here.
- Leave to `orq advance` (never do manually): releasing Tasks, opening sessions, sending kick-offs, merging, running `Integração:`, and `orq batch take`. Act only on what woke you, then run `orq advance`.
- Messages signed `[painel: orquestrador <gid>]` come from the orchestrator: read only, never reply (the orchestrator's row in Hangar takes no input).
- Push and MR belong to user; orchestrator integrates locally and stops.
