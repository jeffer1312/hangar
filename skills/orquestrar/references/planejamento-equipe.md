# Planner — team, skeletons, contract and launch

Sibling of `planejamento.md`: "The team" → step 3; "The plan skeleton" → steps 4–5; "Phase 2" + contract skeleton → step 7.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

## The team

1. Read allowed-account policy (constrains options; never selects the team).
2. Read `GET /api/sessions/<work-session>/orq` (shared by UI and LLM: `arquivo` is draft before group, contract after).
3. Existing team: preserve accounts, models, efforts, roles, order/rotation, window, and flags; propose no replacement, repeat no choices, and ask only for missing required fields. Leave empty/`-` optional fields at provider defaults.
4. No team: record user's explicit choices via UI or `POST /orq` (no default team, prior contract, or example models).
5. New session names use `session_prefix`. Keep explicitly chosen names and existing links; changing the table does not close sessions.
6. The arbiter row defines who launches; if it's a new session, open it and hand over the approved plan and record ref. One writer per tree; fresh independent final review.
7. At launch, link this same record to the real gid via `POST /orq/grupo {gid, mtime}`. Add contract sections without rewriting the team table; keep no second editable config elsewhere.

Done when every route role (including final review and retrospective) has a filled row whose `abertura` flags are accepted by the session creator (checked now).

## `## Quem é quem`

Raw machine-read values (`-` = optional default); explanations stay outside the table.

```markdown
## Quem é quem

| papel | sessão | provider | conta | modelo | esforço |
|---|---|---|---|---|---|
| árbitro | <work>-arbitro | <selected> | <selected> | <selected> | <selected-or-default> |
| executor | <work>-t* | <selected> | <selected> | <selected> | <selected-or-default> |
| revisor | <work>-review* | <selected> | <selected> | <selected> | <selected-or-default> |
| revisão final | <work>-final | <selected> | <selected> | <selected> | <selected-or-default> |
| retrospectiva | <work>-retro | <selected> | <selected> | <selected> | <selected-or-default> |
```

- `provider`: `claude` | `codex` | `pi` | `kimi`. `conta`: config-dir name (Claude: `padrao`, `200-01`), `~/.kimi-code/config.toml` provider (Kimi), catalog provider (Pi), `openai-codex` or `~/.codex-<name>` (Codex). `sessão` ending in `*` = 1 session per Task.
- Optional columns: `janela` (before `abertura`; context % where arbiter evaluates handover, e.g. `60%`, `-` = 50%; reference only, never an order to stop, read by watchdog) and `abertura` (last; `hangar-send --new` flags like `--headless`, `--permissao`, `--engine`, `--subagente`, `--jev`; `-` = defaults; copy verbatim from panel).
- Optional `vez` column (`| papel | vez | sessão | …`): one selector per role — rotation (`1, 2, 3`; Task N → `(N-1) % total`) or risk (`low`/`high`; matches Task's `Risk`). Rule: `arbitro-lancamento.md`.
- Optional `verificador` row (`<work>-verif-*`, own account/model/effort): delivers proofs while reviewer decides (without it, reviewer runs tests). Mid-run addition requires user authorization.
- Reviewer judges every round, including the last; arbiter wakes only for decisions and next Task.
- Include phases 4 and 5 in the table. Final review trigger: "fires when every code Task is approved" (never "after Task N").
- Below the table: one literal open command per role (`--read-only` on research/review/final/verification per `protecao.md`), where write tests run, where reports go, and measurement command + owner (`consumo.md`).
- Multi-repo: header `Repo: <one> (+ <other> from T13 on)`; each row opens in its Task's repo (1 writer/tree); declare agreed cross-repo contracts upfront:

```markdown
## Interfaces combinadas
- <route, payload, event or type agreed between the repos>
```

- Subagents read, sessions write (editing outside cwd requires a session in that repo). Remote sessions (`servidor::sessao`) don't join groups: use 1:1 messages and write agreements into the local contract by hand.

## The plan skeleton

Target shape for `<user plan dir>/<user plan stem>.orq.md`: exact template in `~/.claude/skills/orquestrar/agents/preparar-plano.md` step 4 (`preparar-plano` rewrites the draft into it; roteiros go in `<user plan dir>/roteiros/`). `orq plan-check <plan> --repo <repo> --stamp` writes `Preparado:` under the title; later edits void it.

## Phase 2 — Launch

- **`full`**: arbiter reads `arbitro.md` and runs `arbitro-lancamento.md` ("Launch"): pre-flight, branch question, baseline, sessions, contract, kick-offs.
- **`audit`**: open no session yet. Run pre-flight, branch question, and baseline (`arbitro-lancamento.md`); write contract (below; 3-row table, `Route: audit`); log journal via `orq log`; write Task 1 yourself. Open phase 4 after last Task commits, phase 5 after branch is handed to user.

### The contract skeleton

Copy into `regras-<gid>.md`; unused fields get `n/a` and stay in place. Common part ≤ 8k chars; per-Task specifics go in `## Task N` at the end (`orq read contract --task N`). Session-replacement history goes to `orq event sessao_trocada`, never here.

````markdown
<first lines: `arbitro.md`, "The four files">
> Lessons: <path to licoes.md>. User's plan: <path>.
> Orchestration plan: <path | this very file>. Starting HEAD: <hash>.

## Quem é quem
<the team table, "`## Quem é quem`" above>
A group notice contradicting that table: the table wins.

## What the plan owns (point, don't copy)
Task order, steps, verification per Task, untouchables, roteiros: <plan, section>.
Baseline: <command> → <result>, <date>.

## Review tooling (per Task type)
| Task type | Subagents/skills to dispatch | Don't use (reason in one line) |
|---|---|---|

## What the review must cover
<full flow, sibling callers, concurrency, final state>

## Quota and fallback
<remaining quota per account, with reading time; where to migrate when it runs out>

## Supervening decisions
<date> — <decision, whose, reason in one line>

## Task N — <title>
<worktree, roteiro path, untouchable exceptions, recipe path; on close: `Progress: <hash> · <verdict> · <who fixed>`>
````
