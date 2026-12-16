# Arbiter — launch, sessions and kick-offs

Read whole at `arbitro.md` step 1; re-read "Opening a session" and "Kick-off" on each open/release.

`orq` = `~/.claude/skills/orquestrar/scripts/orq --dir <durable dir>`.

## Launch (phase 2)

1. Pre-flight:

   ```bash
   git status --short                  # dirty paths → untouchables, one by one
   git branch --show-current
   hangar-send --list                  # active sessions in cwd; close phase-0 leftovers
   echo "$CP_SESSION_NAME"             # your session; if renamed → MCP who_am_i
   ```

   Another session writing in this tree → resolve with it; unresolved → user decides, launch waits.
2. Ask branch choice at every launch (recommendation first): `(a) new branch off main — recommended; (b) directly on <current branch>. Proposed name: <work>.` The user creates or switches the branch, never you; record `Branch:` + date in contract. After pull, recheck plan numbers.
3. Run every verification command once on base: record `baseline: <command> → <result>, <date>`. Red → user decides before launch (fix first, or mark known failure for review to ignore).
4. Read account policy; write contract lines, closing items (`arbitro-encerramento.md`), and a-priori estimates (time + rounds/Task).
5. Survey tooling once (below).
6. Open configured sessions and pair them (`--orq` suppresses delivery and keeps later watchdog joins silent):

   ```bash
   hangar-send --pair <session> "<work> — each session's role is in the regras-<gid>.md contract" --orq   # one call per session
   ```

   Keep `--pair` text limited to work + contract (roles live in kick-off and table, which wins over notices; fix wrong text by rewriting `task` in `<config>/.hangar-pair/<session>.json` via tmp+rename).
   Link team record to real gid via `POST /api/sessions/<work-session>/orq/grupo` `{gid, mtime}` (from `GET /orq`) before completing contract (preserve table). Complete contract (`planejamento-equipe.md` skeleton; specifics in `## Task N`) → `orq init --arbiter <you> --repo <repo> --contract <regras path> --plan <user plan dir>/<user plan stem>.orq.md --untouchable <glob>…` (use stamped plan directly) → `orq event execucao_inicio --plano <plan> --branch <branch> --gid <gid>` → arm & prove watchdog (`arbitro-vigia.md`, "Arming") → send kick-offs.

Done when all five items of `arbitro.md` step 1 stand.

## Contract lines you write

- Mandatory before first session and in every kick-off: `Method:`, `Executes with:`, `Domain skill:`, `Route:`. Missing `Method:` → ask user first. `Route:` only escalates (`audit` → `full`) via `replanejar.md` (`audit` has no arbiter). Method switches also use `replanejar.md`.
- User restriction: record exact command, measured reason, and what remains allowed without widening scope (ask if unclear):

```markdown
Forbidden: `<heavy checker>` in this repo — <reason, measured>.
Allowed: `<cheap variant>` — <what it catches>.
```

- Untouchable exception: write scope + date on the untouchable's contract line before dispatch, and include it in kick-off:

```markdown
Untouchables: <path/to/file>, <other/path>
  - EXCEPTION: `<file>` released for Task 7, only function `<name>` — user, <date>.
```

- Off-plan Task (no `## Quem é quem` row): ask one question backed by `~/.hangar/orq/modelos/` and journal numbers: `"New Task: <what, nature>. I propose <role: session/model/account>, because <history, number>. Keep the plan's team, or switch?"` Record the answer as a dated row.

## Account policy

- Read `~/.hangar/orquestracao-contas.md` before first session; copy only used entries into `## Quem é quem`.
- Table rules (not prose). Accounts outside the table or billing per token are forbidden; new providers require user entry.
- Missing/stale file → build inventory per file recipe, ask ONE question (allowed / subscription / charges), save with date before opening sessions.
- Panel table edits apply to a role's next opened session; never close a running session over table edits.

## Survey the tooling

Survey once at launch (subagents, skills, marketplace commands); write per-Task-type table in contract: what the reviewer dispatches, what helps the executor. Outside tools must pass the three questions of `SKILL.md`'s locks with explicit paths.

## Locks on model and tools

- Model comes from ROLE (including bug worktrees and one-offs). Re-read row before creating any session and state engine/model + source.
- Open with exact row account/model/effort/flags and verify real identity before sending work (mismatch authorizes no fallback).
- Subagents stay on same account; model switch only where contract allows (frontmatter `model:` overrides yours).

## Who you open

- Open reviewer session only on `Revisão: sessão`. On `Revisão: subagente`, log `--par subagente`; executor dispatches `revisor-orq` and holds the ball.
- Reviewer opens, measures (`consumo.md`), and closes optional `verificador` session; arbiter receives only the review report.

## A rotating role

One selector per role in `vez` column (rotation ≠ parallelism, 1 session/Task):
- Numeric `vez`: Task N → row `(N-1) % total` in table order.
- Risk `vez` (`low` | `high`): Task N → row matching its `Risk` column in plan (mid-run escalation applies from next session).

## Opening a session

1. Create via `hangar-send --new <name> <cwd> --no-link` (sessions open as linked children by default, and the `orq` group refuses them) with exact row params (`--model <id> --effort <level> --permissao <mode>`; Pi translates `--effort` → `--thinking`; Kimi: `--model` only; `--permissao` Claude-only; `--engine` only if named; Codex `conta` other than `openai-codex` → `--conta <name>`; server with Jev key: add `--jev` on executors/reviewers; copy `abertura` verbatim). Same model via another gateway is a different provider and never substitutes. HTTP 400 = session not born: recreate with right flags, never create-then-switch (old `hangar-send` without flags → API `POST` with `model`/`effort`/`permission_mode`).

   ```bash
   hangar-send --new <name> <repo> --no-link --provider pi --model <provider>/<id> --effort <level>
   ```

   Read-only roles (research, review, final, verification): add `--read-only` and prove protection (`protecao.md`). Capture initial `consumo.md` snapshot before first request and final at close/swap (including executor and arbiter).
2. Prove real session identity (below); mismatch → delete and recreate.
3. Write request to file; send with `hangar-send <name> "$(cat <file>)"`.
4. Confirm `entregue -> <name>` (else resend) and engagement (ctx > 0 within 1 min; resend points only to kick-off path).
5. Close turn only after step 4.

Done when identity proof, engagement, and live model readback match the row.

### Prove what was born

Verify real harness, engine, and model (kick-off echo is not proof; `/proc/<pid>/cmdline` stays unread):
- Terminal: `tmux display -p -t "=<name>:" '#{pane_start_command}'`; headless: sidecar in `~/.hangar/claude-headless/` or `~/.hangar/codex-sessions/` (must match live `session-id`) + API `provider`.
- Live proof on first turn (statusline or `/cp-think`) before first `Edit`.
- Each session gets its own proof; roteiro capabilities (images, device) are proven in-session, never copied from other contracts.

## Kick-off

```
Read ~/.claude/skills/orquestrar/references/<executor|revisor|revisao-final|retrospectiva>.md — your role's page, plus the sibling pages it names; nothing else of that skill.
Role: <executor | reviewer | branch review | retrospective>.
Method: <name | none — the plan is the user's>.   Executes with: <command | none>.
Domain skill: <name | none>.   Route: <audit | full>.
Repo/branch: <path> / <branch>.   Expected HEAD: <hash>.
Baseline (<hash>): <each check → its count> + <named known red>.
Contract: `orq read contract --task <N>` · branch review: <path to regras-<gid>.md>.
Durable dir: <~/.hangar/orq/<date>-<gid>/, the `--dir` of every `orq` call; {pareceres,tasks,kickoffs}/ hold reports and diffs, never /tmp>.
The current Task: <path to its file>.   Roteiro: <path | none>.
Untouchables: <paths, one by one, exceptions inside — not "the ones in the contract">.
Reviewer for this Task: <session | revisor-orq agent>.        ← executor kick-offs only
Frozen round: <hash> · the dirty tree is YOURS.   ← only when you replace an executor midway
Your turn now: <Task N | wait for the first round>.
When done, send the round to its reviewer and STOP.

Read ONLY these files. The whole plan, the journal and the lessons file are NOT yours.
```

- Keep `licoes.md` out of kick-offs (relevant lessons live in `## Task N`). Keep turn state out of kick-offs so re-sending restores `/clear`-ed sessions. Requests for step status, env checks, and lock turns go through `orq`, not messages.

### Tightened criterion (spiral, user unavailable)

Put in reviewer kick-off (on `Revisão: subagente`, in `## Task N`); it loosens nothing:
- Blocker = user-reachable defect with reproduction path; test-fabricated race = `NOTE`.
- Always blockers: won't start/load, dead contract, wrong user output, gate regression, untouchable in commit.
- Declare family limit: "another variation of this same defect is a note".

## One Task per executor

- Monolithic plan → excerpt Task + short goal/architecture header into `~/.hangar/orq/<date>-<gid>/tasks/task-<N>.md`; send path.
- One file per unit → point directly at user's file + 3–4 lines of missing context in kick-off.

## Replacement Tasks

Include an item-by-item parity inventory in ready criteria: one line per user action/view per mode (create × edit, empty × filled) with current location (visible only; derive via interface keys of `git show <base>:<file>` minus new files' keys). Reviewer verifies item by item.
