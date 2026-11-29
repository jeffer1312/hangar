# Role: planner (phases 0, 1 and 2)

Plan with the user; launch the configured arbiter without changing your role. On `audit`, you also write (step 7).

## Vocabulary

- **Task**: gate unit (name, files, verification, blockers; the method may call it a ticket or item) → 1 commit.
- **step**: smallest checkable item inside a Task; if the method has none, write them in the orchestration plan.
- Progress bar matches literal `### Task N:` and `- [ ] **Step N: …**` (optional; work runs identically without it).

## Process

### 1. Method and domain skill

Write four fixed lines in `regras-<gid>.md` at launch and repeat in every kick-off (`Route:` comes in step 3):

```markdown
Method: <name | none>            # plans & executes — user names it
Executes with: <command | none>  # executing half; opens executor kick-off
Domain skill: <name | none>      # step-by-step for this kind of work
Route: <audit | full>            # decided in phase 1, escalates only
```

1. Ask the user for the method upfront (no default/deduction). `none` = user's own plan, ticket, or ad-hoc.
2. Separate its two halves: planning (phase 1; fill gaps by hand) and executing (command in `Executes with:`, or `none`).
3. Verify both halves installed and tested in the executing account, every time: `<hangar>/scripts/checar-skills.sh <contract names>` (where `<hangar>` is the Hangar checkout path the plan records, `consumo.md`).
4. Ask which domain skill applies (`Domain skill:` is mandatory, even `none`). Instantiate it in the plan without duplicating it; fit plan to skill. Only the user waives a skill step.

Locks: planning and execution share one method (switching requires `replanejar.md`). Method ≠ engine (decided separately).

Done when `Method:`, `Executes with:`, `Domain skill:` are set and `checar-skills.sh` passed.

### 2. Research (phase 0, if needed)

1. Open a read-only session/subagent (`protecao.md`) with one closed question; write output to a file the plan cites.
2. "Doesn't exist" holds only for the query run (record search phrase). Absence backing a decision requires a second independent path; empty DB/service rows don't prove absence.
3. Re-read user material before declaring a user decision needed.

Done when the plan cites the research file (session closed) or no research was needed.

### 3. Route, team and accounts

Right after the spec closes, before Task 1:

1. Propose `full` (default) or `audit`. On `audit`, team is `escritor` (you), `revisão final`, `retrospectiva`. Propose `audit` only when ALL hold (state them): bounded and fully specified Tasks; small blast radius (no public contract, shared state, destination, or credential change); few enough Tasks for one writer in one context. Any fails → `full`. User decides; no answer → `full`. Escalation uses `replanejar.md` with reason in journal.
2. Load this work's team (`planejamento-equipe.md`, "The team"). If complete, keep it and ask only for missing required fields.
3. Read each chosen model's card in `~/.hangar/orq/modelos/`. Missing card → plan conservatively, run one sweep (vendor + community) into `## What they say` (marked hypothesis), and create the card in phase 5.
4. MEASURED capability → Task protocol. HYPOTHESIS → single debut test in first kick-off, then update card. Nothing untested becomes a kick-off rule.

Done when `Route:` (with reason) and `## Quem é quem` are filled, and every model has a card or `## What they say`.

### 4. The orchestration plan

1. **File.** Keep the user's plan untouched as source. Write `<user plan dir>/<user plan stem>.orq.md` (`planejamento-equipe.md`, "The plan skeleton") pointing to it. "Where in their plan" cites section, paragraph, line, or domain-skill step; empty cell → list under bottom open-decisions section and show the user before launch. No user plan → this file is the plan. For progress bar, put literal steps here (repeat shared recipes inside each Task).

2. **Per Task:**
   - **Wave:** parallel by default when Tasks pass all four `paralelo-worktree.md` conditions; dependent/colliding Tasks go to later waves.
   - **Size:** one responsibility and verifiable criteria; split independent parts. No diff line caps; never cut coverage to fit a number.
   - **Estimate:** 1-line a-priori clock and rounds (actuals live only in `eventos.jsonl`). With 2+ authorized executors, state per-model quota/context plan from cards (context/Task, sessions/Task, account/window per model, when the heavy model enters).
   - **Domain skill:** cite executed step in skill order (executor re-reads skill first). Verify: no Task duplicates an internal skill step (require its evidence inside the containing Task), every skill step is covered by a Task, and add any missing set-level verification.
   - **External waits:** declare OWNER (executor, as prior step) and wait ceiling from one measured run.
   - **`Risk` column:** `low | high` when executor row selects by risk (`low` = bounded, specified, small blast radius; `high` = judgment/context-heavy, wide blast radius, or touches public contract/shared state/destination/credential). User decides; escalates upward only.
   - **Untouchables:** explicit paths with parallel edits, one by one.
   - **Verification:** focused command + pass criterion (`Final verification:` for full suites). Orchestration Tasks (tmux, CLI, process, account, network) require a literal smoke step against the real source.
   - **Roteiro** (when `Prova:` ≠ `nenhuma`): what to run, inspect, and pass; review coverage; open decisions (target: empty).
   - **Deferred recipe closure:** if a recipe closes after another Task, name its owner (planner session, never arbiter — `replanejar.md`).

3. **Plan header:** pasted remaining quota per account with timestamp + fallback authorized in writing (no money cap here; walls the arbiter reads: quota; context `janela` → decide, `arbitro.md`; clock/rounds ≥2× estimate → ask); team (engine/account per role); shared state (item 4).

4. **Shared state:** Tasks mounting hosts of the same store/singleton/registry are coupled regardless of files. Put the ownership contract in the header before the first Task: writer, cleaner, unmount/resize behavior, copy count N (Tasks touching the pattern), and either a wave-end unification Task or "N copies stay, set review checks all N". Inside one commit, two computations that must agree become one. Code blockers reject rounds; mock divergences are notes.

5. **Review rigor:** list review skills per Task type; reference `revisor-catalogo.md` instead of copying it. Proof scope lives in the Task's roteiro. Any new proof demand names its owner in the same sentence.

Done when every Task row and header are filled and the user reviewed the bottom list.

### 5. Prepare the plan (mandatory)

1. Ask one question at a time:
   - Parallel or sequential?
   - If parallel: max simultaneous Tasks?
   - Proof: `nenhuma`, `por-task`, `lote(N)` (suggest `lote(8)`), or `manual` (suggest for screen Tasks unless automated proof requested).
2. Dispatch `preparar-plano` with: draft `.orq.md`, user's plan, repo, the three answers, and `Revisão: subagente` (`sessão` if user asked for another model/account). Without agents, run a plain subagent with `~/.claude/skills/orquestrar/agents/preparar-plano.md` (body only).
3. On `faltam:`, ask the user and re-dispatch.
4. Show its report and the orchestration plan to the user for approval.

Done when `Preparado:` is stamped and user approved (`orq init` rejects unstamped or later-edited plans).

### 6. Phase 1 exit gate

Close all 14 items in writing (plan/contract). AUDIT = verify + paste proof; PRODUCE = write in orchestration plan.

1. AUDIT — `orq plan-check` green (if progress bar wanted: paste `parse_plan` output and match step count in app).
2. PRODUCE — per-Task clock/round estimates (no `___`); flaky provider → ≥2 sessions/Task per card.
3. AUDIT — non-collision via `git merge-tree` (paste `preparar-plano` report; it decides waves).
4. AUDIT — shared-state check done; ownership contract with copy count and who checks the N in plan HEADER.
5. PRODUCE — Tasks split by responsibility/dependency (no numeric diff cap).
6. PRODUCE — orchestration Tasks have literal smoke step; measurement Tasks sweep ≥2 declared starting states.
7. AUDIT — account remaining quotas (timestamped) + written authorized fallback.
8. AUDIT — executing half installed & tested (or `none` + plan written). One debut per run (never combine new method, freshly edited skill, and new provider).
9. AUDIT — offer adversarial pass (architecture subagent + explorer, no `model:` override; run on yes). Baseline green: run every verification command now, paste real output (including "0 selected") and measured test counts. Unrunnable items → `<!-- NOT VERIFIED: … -->` (executor treats as description).
10. AUDIT — domain skill declared and both coverage checks done.
11. PRODUCE — `Route:` with reason; `Risk` column filled when selecting executor by risk.
12. AUDIT — cited symbols/attributes/fixtures verified by `grep` (`preparar-plano` report pasted). External lib claims carry `NOT VERIFIED` or installed source snippet. Every factual claim is measured, marked "I assume", or removed.
13. PRODUCE — Tasks moving/retiring/extracting anything list all consumers via 2 searches with disjoint vocabularies (code symbol + on-screen name, one unwrapped across line breaks) from repo root minus untouchables and dated history, covering infra, wrappers, docs, instruction files, and string-based mock helpers (any later hit means the list was incomplete, not out of scope), plus implicit old-home behavior (resets, post-await ownership, dead code turning live).
14. AUDIT — re-run `orq plan-check <plan> --repo <repo> --stamp` after PRODUCE items (and after any later plan edit) before `orq init`.

Done when all 14 items are closed and the plan is approved.

### 7. Launch (phase 2)

Follow `planejamento-equipe.md`, "Phase 2". On `audit`: 1 Task = 1 commit, verification pasted via `orq log`, no push/MR (Git locks in `SKILL.md` apply).

Done when kick-offs are sent (`full`), or contract + journal exist and Task 1 starts (`audit`).
