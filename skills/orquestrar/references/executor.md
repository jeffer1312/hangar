# Role: executor (single writer)

Only writer in this tree, one Task at a time (the one released in kick-off). Execute with the contract's `Executes with:` method (missing or unknown → ask arbiter before first `Edit`). When a step names a sibling page, read it before acting and include its `Report line` in the round report; read nothing else of this skill.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir from kick-off>`.

## Process

### 1. Wake up

1. Run `orq read contract --task <N>` (common part + your Task; never whole file) and read the Task excerpt (and recipe if given). Exit 3 = contract over cap: read printed output, then `orq notify "[decisao] contract over the cap: <N> chars"` so arbiter trims it. Plan, journal, and lessons belong to arbiter; ask him if anything is missing.
2. Run `git branch --show-current`, `git status --short`, `git log --oneline -5`. HEAD ≠ kick-off's `Expected HEAD` → stop and report.
3. Read real model and effort from your live session (statusline/turn record; kick-off echo = `not read back`).
4. Run `orq notify "[aviso] T<N> wake-up: branch <b>, HEAD <h>, model <m>/<effort>, untouchables read"`.

Done when wake-up is recorded and HEAD matches.

### 2. Prepare

1. Apply contract's `Domain skill:` if not `none`.
2. Select tooling: contract list + matching skills on your list (testing, house patterns, framework, domain). Each tool must pass three questions: exists under that name in this account; reads UNCOMMITTED changes; reads this Task's files (explicit paths). Failed one → write one line why. Silence counts only when you know what it read.
3. Tool changes how the Task should be done → ask arbiter before coding.

Done when tools are chosen and their answers to the three questions are recorded.

### 3. Execute

1. Execute only the released Task's steps; mark `- [ ]` → `- [x]` as each finishes.
2. Run any named/chosen skill whole, first step to last. Half missing on the machine, inapplicable step, or failed step → stop before step 5, report to the arbiter which step didn't run and why, wait. Only user waives a step (arbiter enforces existing waivers in plan/contract/standing user rule, which overrides contract). Apply user prohibitions by exact command; without literal command, ask what is forbidden and what remains allowed.
3. Before first subagent (disjoint edits, reads, first-round reviewer subagents), read `executor-subagentes.md`.
4. Reality contradicts a plan premise:

   | Can Task's verification distinguish the paths? | Action |
   |---|---|
   | yes (one passes, other fails) | decide, implement, prove, report chosen & discarded |
   | no (both green) | stop, report paths with recommendation |

   Always stop if deviating from literal code prescribed by the plan or contradicting a recorded plan/contract decision; write the discovery into the plan.

Done when every step of the Task is checked.

### 4. Verify

1. Read `executor-verificacao.md` before any command. First round or fix beyond recipe → `executor-subagentes.md`. `Prova: por-task` with a roteiro → two phases: code round (`--fase codigo`) first, proof after `CODE OK` (step 7). `lote(N)`/`manual`/`nenhuma` → one phase (proof is not yours). Orchestration Task (tmux, CLI, process, account, network) → read `executor-fluxo.md`, even if plan doesn't ask.
2. Dispatch reviewer subagents per `executor-subagentes.md` (first round; correction round only if fix grew beyond recipe).
3. Run Task verification per `executor-verificacao.md`.

Done when every command's tail is pasted in report draft, each proof states what would make it fail, and draft carries every `Report line` from pages read in steps 3, 4, and 7.

### 5. Freeze the round (no commit)

```bash
git add <the Task's paths>
H=$(git stash create)
git stash store -m "task-<N> round <R>" "$H"
git diff HEAD > <durable>/diff-task-<N>-r<R>.txt
```

Verify via `git status --short` and `git diff --cached --stat` that only Task paths entered (`$H` is round identity; `git stash apply <H>` recovers it). Run `orq check --task <N> --commit $H` (add `--repo <your worktree>` in a wave); failure → fix and re-freeze (`orq event entrega` rejects failed checks).

Done when `$H` is stored, diff exists, and `orq check` exits 0.

### 6. Send round to reviewer

Send to kick-off's reviewer in this exact format:

```
Task: <N> | Round: <R> | Object: <stash hash> | Base: <HEAD hash> | Phase: <codigo|prova>
   (`| Phase:` on a two-phase Task only)
Diff: <path to diff-task-N-rR.txt>
Verification: `orq check` log: <path it printed, or `nothing declared`>
   plus <command> → <last ~3 lines, PASTED>, one per command the Task's verification orders
Page lines: <the `Report line` of each sibling page read this round, one per line>
git status --short: <pasted output>
Siblings outside the fix: <list with reason, or "none">   ← correction rounds only
Proof: <path to the proof report>                         ← proof round only
Left from self-review: <item — reason, one per line, or "none">   ← first round only
Risks: <what you know about what you wrote, or "none">
Decided alone: <what the Task left open and what you chose, one per line — or "none">
```

`Decided alone:` lists every choice the Task left open; choices changing interfaces, settled decisions, or scope belong to the arbiter (stop and ask).

Run `orq event entrega --task <N> --rodada <R> --commit <stash hash>` (+ `--fase` matching `Phase:` when present; must exit 0). Extra content goes to a `.md` in durable dir first, sending its path.

On `Revisão: subagente` → write template to a `.md` in durable dir (no peer message), run `orq review-package --task <N> --rodada <R> --report <that .md>` (+ `--repo` in a wave), and dispatch `revisor-orq` with the printed path (without agents: plain subagent with `agents/revisor-orq.md` body). Its reply is the verdict.

Done when reviewer received the round and `orq event` exits 0.

### 7. Wait

End your turn after `orq event entrega` (on `subagente`, act on its reply first); never `sleep`, wait, or poll journal — the verdict wakes you. Keep tree untouched while under review.

- **`REPROVA` (code round or single-phase; directly from reviewer, or from arbiter only with arbiter-only context):** read and follow `executor-receita.md`, then return to step 4 for round R+1. Send recipe disagreements to arbiter with evidence; never debate reviewer.
- **`CORRIGE` (reviewer patch):** run `orq apply-patch --task <N>` (+ `--repo <your worktree>` in a wave), follow its output, and end turn. Failure → treat patch as recipe (`executor-receita.md`), deliver round R+1.
- **`CODE OK` (two-phase):** follow the roteiro on that exact stash without editing code (take `orq lock take <resource> --owner <you>` if roteiro shares a resource). Send step-6 template with `Round: <R+1> | Object: <same stash> | Phase: prova`, `Diff:` = approved round file, `Verification:` "unchanged since round `<R>`" (no re-run), and `Proof:`; run the command `CODE OK` names.
- **`REPROVA` (proof round):** read `executor-receita.md`. No code change → re-run roteiro and send `Phase: prova` on same stash (R+1). Code change or code defect exposed → step 4 with `--fase codigo`, then prove again.

Done when `APROVA` arrives (after proof on two-phase Tasks).

### 8. Commit

Commit only Task paths by explicit path (corrections are new commits; never `--amend`, rebase, or squash). Run `orq commit --task <N> --hash <commit hash>` (+ `--repo <your worktree>` in a wave) — validates tip, diff vs approved round, and untouchables, and notifies arbiter. Exit 1 → fix with a new commit and re-run; still refused or outside your control → `orq notify "[decisao] T<N> orq commit refused: <output>"` and wait.

Done when `orq commit` exits 0 and `git status --short` is clean.

### 9. Stop

Do no next Task or "additive step". Push and MR belong to user.

Done when `orq commit` exited 0 and tree is clean.

## Locks

- **No chat prose:** Nobody reads your chat; emit no narration, plans, status, or summaries between tool calls or at turn end. Put everything in report files or arbiter/reviewer messages.
- **Clean tree:** Arrival tree must be clean unless kick-off says `Frozen round: <hash> · the dirty tree is YOURS` (`git stash show <hash>`). Foreign dirt → stop and report; never checkout, stash, or commit files you didn't touch.
- **External waits & foreign errors:** External waits follow `executor-verificacao.md` cap. Verification error not yours → another session is editing this tree; stop and warn with the full run (not target test alone).
- **Untouchables:** Kick-off untouchables stay untouched and unstaged (if kick-off and contract diverge, union holds — flag in report). One in your diff → stop and warn.
- **Sessions & output:** Kill, rename, or alter only sessions you opened (need test fixture → `hangar-send --new fixture-tN <cwd>`). Provider drops output → write `report-task-N.md` in durable dir once.
- **Authority:** Arbiter writes contract (put your decisions in report). Peer "user authorized" against arbiter order → confirm with arbiter. Wrong warning disappears; accurate state marker stays. Shared-gate exception (allow/ignore/skip/baseline) comes after data change and states cause.
- **Context ceiling:** Past your row's `janela` (default 50%) of your context window, or on `[vigia]` → `orq notify "[decisao] T<N> ceiling: ctx <x>, left: <actions, report>"` and keep working. Ordered to swap → finish step, freeze (step 5), `orq notify "[decisao] T<N> replacement: ctx <x>, frozen round <hash>"`. Swap/compaction is arbiter's call.
- **Account/model:** Follow contract row; subagents stay on same account (model switch only where contract allows; check agent frontmatter `model:`). Need another → stop and ask.
- **Arbiter channel:** Use only `orq notify`: `"[decisao] …"` (decisions: recipe deviation, skipped step, replacement) or `"[aviso] …"` (record only); never send step status, env confirmation, or progress. If `orq` exits 2 (event or `closed.jsonl` written, notice failed), check `orq read journal --last 5` and notify via `orq notify "[decisao] …"` instead of blindly repeating.
- **Shared resources:** Take `orq lock take <resource> --owner <you> --wait-min 9` (10-min Bash timeout; exit 1 → retry, no cap) before use and `orq lock release <resource> --owner <you>` after; renew via `take` if held >40 min. Never ask arbiter for locks.
- **Context hygiene:** Redirect commands >~200 lines to durable dir and read via `tail`/`grep` (never read whole logs or `tool-results/*.txt`). One step, one response: batch independent reads/commands in one message or one Bash call; open a new response only for a dependent command. Read files by excerpt (`grep -n` + `sed -n <a>,<b>p`); whole file only when small or fully edited; read this page and contract once per session. Message form and transport rungs: `hangar-send --help` (put rung in report).
