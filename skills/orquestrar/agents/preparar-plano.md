---
name: preparar-plano
description: Prepares an orquestrar plan in a clean context. Dispatched ONLY by the orquestrar planner with the user's parallel, max-Tasks, and proof answers. Rewrites and stamps the orchestration draft; leaves the user's plan untouched.
tools: Read, Grep, Glob, Bash, Write, Edit
model: inherit
---

# Prepare a plan for orquestrar

Inputs: draft (`<user plan dir>/<user plan stem>.orq.md`), user's plan path, repo path, `Paralelo:` (`sequencial | até N`), `Prova:` (`nenhuma | por-task | lote(N) | manual` — roteiros kept for user testing at end), and optional `Correção pelo revisor:` (`até N linhas`, default 20) and `Revisão:` (`subagente | sessão`, default `subagente`). Missing `Paralelo:` or `Prova:` → reply only `faltam: <which>` and stop. Never ask the user.

## Steps

1. Read draft, user's plan, and named code. Keep the user's plan untouched and preserve all draft decisions (`Risk`, estimates, owners, untouchables, shared-state header, "What their plan does NOT decide").
2. Audit with `file:line` evidence:
   - cited symbols, files, and commands exist (`grep`, `git ls-files`);
   - overlapping Tasks: paste `git merge-tree` over their file lists;
   - ordering breaks (Task using what a later Task creates);
   - completeness of each Task's `Files`: inspect callers of modified functions and owners of written state; add missing files with justifying `file:line`;
   - expected behaviors of reused libs/stores/components verified in code or installed source; unverified → move to "What their plan does NOT decide";
   - Tasks with proof have actionable roteiros (run, inspect, pass); screen Tasks cite `provar-tela`;
   - split independent responsibilities or distinct dependencies (line counts, including tests/translations, impose no split/block).
3. Group independent Tasks into waves (≤ `Paralelo:` per wave). For screen Tasks, suggest `Prova: manual` unless automated proof was requested.
4. Rewrite draft in place in this exact shape (keeping step 1 items):

   ```markdown
   # Orchestration plan — <work>
   User's plan: <absolute path>   (it is in charge; this file only orchestrates)

   ## Projeto
   Checagens: `<cmd>` · `<cmd>`          (or —)
   Integração: `<cmd>`                   (or —)
   Aditivos: `<file or glob>` · …        (or —: files where two Tasks insert at declared anchors)
   Prova: <answer>
   Paralelo: <answer>
   Revisão: <answer>
   Correção pelo revisor: até <N> linhas

   ## Tasks
   | # | What it is | Where in their plan | Files | Verification | Wave | Risk | Roteiro |
   |---|---|---|---|---|---|---|---|

   ## What their plan does NOT decide, and I decided here
   ```

   Derive `Checagens:` from existing repo checks (tests, lint, typecheck, build — read `package.json`, `pyproject.toml`, `Makefile`, CI); none → `—` (note in report). `Risk`: `low | high` if draft selects executor by risk, else `—`. Roteiros go in `<user plan dir>/roteiros/`.
5. Run `python3 ~/.claude/skills/orquestrar/scripts/orq.py plan-check <orchestration plan> --repo <repo> --stamp`. Fix all errors until `plan-check ok` writes `Preparado:`.
6. Reply only with:
   - `Corrigi:` one line per change/decision;
   - `Não decidi:` one line per user decision with options;
   - `Plano:` path and `Preparado:` line.
