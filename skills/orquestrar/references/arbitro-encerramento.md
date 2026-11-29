# Arbiter — closing and succession

Read after code Tasks finish (`arbitro.md` step 6) and on arbiter handover. Closing items are created at launch (`arbitro.md` step 1).

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

## Closing items (written at launch)

Write to `<durable dir>/fechamento.md` and link via `orq log`:

```markdown
## Closing — own items, written at LAUNCH

- [ ] **Branch review** — trigger: every code Task approved. Fresh session, `<base>..tip`.
      Kick-off adds `Executor for findings: <session | none yet — ask the arbiter for one>`.
- [ ] **Retrospective (phase 5)** — trigger: the branch is in the user's hands and nothing in
      flight. Fresh session, `retrospectiva.md`. Product: a proposed patch for the skill, at
      `~/.hangar/orq/<date>-<gid>.md`. Kick-off carries: `Durable dir: <path>` ·
      `Branch range: <base>..<tip>` · `Skill repo: <path> (commit before the work: <hash>)` ·
      `Cards: ~/.hangar/orq/modelos/`. Before the request, generate `medicao/relatorio.json`
      per `consumo.md` and include its path, with the sources/periods left unmeasured; do it
      before moving the transcripts.
```

- Both roles need a `## Quem é quem` row at launch (missing → stop and ask). Retrospective is unconditional.
- If phase 5 starts while post-approval findings still become Tasks, append immediately to `<durable dir>/fechamento.md`:

```markdown
- [ ] **Retrospective addendum** — trigger: nothing in flight. Scope: the Tasks that entered
      after `<hash of the 1st approval>`. Fresh session, numbering continuing from the last P.
```

## Pre-branch-review proofs

- **`Prova: manual`**: after all code Tasks pass, run `orq batch take`, write `<durable dir>/roteiro-manual.md` (one section per Task in printed order, full roteiro + commit hash), send path to user and test with them. Failures enter the gate (`arbitro.md` steps 2–5). Done when user has path.
- **`Prova: lote(N)`**: run `orq batch take`; if a batch prints, run `prova-lote.md`. Done when every taken batch has `pareceres/lote-<n>.md` and any fix Task is approved.

## Phase 4 — branch review

1. Trigger: every code Task approved (never "after Task N"; manual non-code Tasks excluded).
2. Open a fresh uninvolved session (`arbitro-lancamento.md`; never a subagent of yours).
3. Monitor via standalone watchdog (`arbitro-vigia.md`, "Arming" step 4); keep execution watchdog `-e` active for cleanup.
4. Kick-off: role page, `Role: branch review`, `<base>..<tip>`, parallel paths to ignore, out-of-scope items, pipeline vs foreign commits (mark reviewed or out of scope; add directed question for any foreign commit serving as Task base).
5. Open review freezes the tree (docs-only commit = `DEVOLVIDO`). If forced to touch: announce first, commit (never disk-only), send new hash + per-file diff + proof `git diff --stat <hash-under-review> <new-hash> -- <code-dirs>` (empty = prior review holds). If file changed mid-read, own it, give new hash, freeze.
6. Findings re-enter `arbitro.md` steps 2–5. On rejection, open an executor (never edit code yourself, not even one line); record code author in contract (`eventos.jsonl` stores `veredito`'s `sessao`). If the user asked you for code directly, the request ends and you return to the gate.
7. Two parallel final reviews: hold overlapping findings until both deliver, notifying both.
8. Closing sentence to user: approval, foreign commits in range, and how code reaches their environment (deploy/publish/install). Push and MR are user's.
9. Close branch-review session explicitly by opened name and verify Task-pair cleanup (`arbitro-vigia.md`, "Closing sessions").

Done when approved, closing sentence sent, branch-review session closed, and cleanup active until clear.

## Reopened branch

- ≥2 post-approval commits in same area → fresh delta set review (same format as phase 4, delta only).
- Review finding → normal Task. New user request → state cost first ("adds one more set review before push, or waits on its own branch after push"); user chooses.

## Phase 5 — retrospective

1. Trigger: branch in user's hands, nothing in flight. Open fresh `retrospectiva` session (`arbitro-lancamento.md`) with closing-item kick-off fields and standalone watchdog (`arbitro-vigia.md`, "Arming" step 4).
2. Close retrospective session explicitly, log `orq event execucao_fim --resultado <result>`, and verify cleanup (`arbitro-vigia.md`, "Closing sessions").
3. After retrospective, `execucao_fim`, and confirming no active session/proof: run `orq podar` (dry-run list + logical bytes), then `orq podar --apply` and `orq podar --check` (keeps reports, journal, events, captures; unreadable journal fails both; active/resumed run blocks `--apply`; `--check` catches orphan sandboxes and exits 1 while anything regenerable remains). Log result via `orq log`; prune failure remains a closing impediment.

Done when patch exists at `~/.hangar/orq/<date>-<gid>.md`, `execucao_fim` logged, prune and cleanup verified, monitors disarmed, and retrospective closed.

## Arbiter succession

Trigger: context past `janela` (default 50%) and cost decision favors swap (`arbitro-vigia.md`, "Rotation"). Edited `árbitro` row applies to your successor whenever succession happens for another reason.

1. Finish open gate and wait for all your background subagents; dispatch no new Task.
2. Write `<durable dir>/passagem.md` headed `# Handover to the next arbiter (<date -Iseconds>)` with what the successor cannot discover from pointed files (point, never copy context; no line cap): `my running subagents: none`; current Task/gate state; live and retired sessions (name, account, model, effort, measured ctx); HEAD + `git status` + uncommitted disk; remaining plan/pending items; dated user decisions not yet in rules; traps paid; absolute paths (plan, `regras-<gid>.md`, `licoes.md`, `eventos.jsonl`, durable dir); last `eventos.jsonl` line; closing items + owners.
3. Open successor on current `árbitro` row; log `sessao_trocada` (`arbitro-vigia.md`, "Rotation") before kick-off (`orq` and watchdog route to successor automatically; successor proves same gid in sidecar before its first act and leaves watchdog untouched — `ARMED` proves channel). Kick-off: invoke `orquestrar` with `Role: arbiter`, paths to `<durable dir>/passagem.md`, rules, and plan, and instruction to take over and run `hangar-send --close <your name>` once confirmed.
4. Update `árbitro` row session name; run `orq log` ("left at `<ctx>`, successor `<name>` took over"); stop dispatching (never close yourself).

Done when successor confirms takeover, `árbitro` row updated, and successor closes you.

Baton-pass locks (any role):
- Tag every written decision's origin: `user, <date>` · `my decision, <date>` · `proposed, no answer`.
- Successor ignores untagged/`proposed` items until confirmed with user (never outgoing session).
- Point to closing items and files; never restate or say "read previous transcript".
- Launch no subagent after deciding to leave; wait out running ones.
- Successor closes outgoing session only when handover reads `my running subagents: none`; otherwise asks it to wait them out first.
