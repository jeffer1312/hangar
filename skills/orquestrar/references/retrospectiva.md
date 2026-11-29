# Role: retrospective (phase 5)

Fresh uninvolved read-only session: no commits, fixes, or product opinions. Output: proposed patch for the skills/components of the route that ran (`orquestrar`, plus `orquestrar-auto` and its program when used), backed by measured evidence from this run. This page, kick-off, and durable dir are your whole context.

Use only kick-off's account/model; subagents stay on same account (model switch only where allowed; check agent frontmatter `model:`).

Trigger: branch in user's hands, nothing in flight. If called earlier, warn arbiter that an addendum will be needed (fresh session, later scope, numbering continuing from last P).

## Inputs

```bash
cat ~/.hangar/orq/<date>-<gid>/registro-arquivo-*.md ~/.hangar/orq/<date>-<gid>/registro.md 2>/dev/null   # journal, rotated parts first
ls  ~/.hangar/orq/<date>-<gid>/pareceres/*.md       # review reports (WASTE lines)
ls  ~/.hangar/orq/<date>-<gid>/kickoffs/            # what each session knew at start
cat ~/.hangar/orq/<date>-<gid>/licoes.md            # guidelines born mid-work
git log --oneline <base>..<tip>                     # commits per Task, correction rounds
git -C <skill-repo> log --oneline --since="<start-date>" -- <every skill of the route that ran>
git -C <skill-repo> diff <commit-before-the-work>..HEAD -- <every skill of the route that ran>
cat ~/.hangar/orq/<date>-<gid>/eventos.jsonl        # rounds, verdicts, times per Task
cat ~/.hangar/orq/<date>-<gid>/medicao/relatorio.json   # consumption per role (consumo.md)
```

- Source rounds, verdicts, and times from `eventos.jsonl` and check prose against it (note if old run lacks file).
- Check consumption sources/intervals before comparing; declare gaps (never reconstruct or zero them).
- Every `licoes.md` guideline and mid-work skill edit is a patch candidate.
- Identify the route that ran (`orq.json`: `auto: true` → read `skills/orquestrar-auto` too) and read every skill, program, and kick-off mold executed; every proposal names who enforces its rule.

## Report (five sections, exact order)

No time-analysis section. All time numbers come only from `date -Iseconds` or git (never memory); snapshot duration only delimits measurement (no productivity/hour ranking).

### 1. Waste, grouped

Group repeated `WASTE` lines across review reports. Three occurrences of one cause = skill hole; the 3rd's instruction is the candidate guideline.

### 2. Guidelines born midway

From `licoes.md` and skill diff:

| The guideline | What made it be born | Already in the skill? |
|---|---|---|

### 3. What the PLAN got wrong

Classify from executors' "premise wrong" journal reports and `WASTE` lines:

| Plan error type | Detection signal |
|---|---|
| code nobody ran | `TypeError`, missing attribute, failed import |
| command not doing what it says | "selected nothing" / "nothing to run" exit |
| invented count | "expected N PASS", N+2 came |
| wave declared disjoint that wasn't | merge conflict; shared file without named regions |
| defect carried forward by plan | late Task finding originating in an early one |
| roteiro demanding what reused code doesn't do | mock × existing-component divergence |
| decision left open by plan | `Decided alone:` lines (3 on one subject = plan template hole) |

First six share one cause (plan author never ran the code) → patch `planejamento.md`, not an execution page.

### 4. The model cards

Update `~/.hangar/orq/modelos/<provider>-<id>.md` (`provider` per `--engine`/`--provider`, `id` per `--model`), one per working model (create if missing):
- new numbers (context/Task type, time, cost);
- role consumption from report (uncached input, cache read/created, output, sources, period; fewer tokens + more rejections ≠ improvement; collection model doesn't split mid-session switches);
- failure patterns (1 run = `(seen once, on <date>)`; 2 agreeing runs = assertion);
- required kick-off rules.

Card rules: dated measured facts only; every line answers "what do I write differently in the plan?"; ~40 lines/role section (evict stale lines); no price/quota/permission (those live in account policy); outside reading goes in `## What they say` marked hypothesis (measured wins on divergence, keeping divergence noted). Order: window & practical ceiling · sees images · how it fails · what kick-off must say · where it is good.

### 5. The proposed skill patch

Each proposal has four ordered fields: file & section · paste-ready text · evidence (`measured on <date>: <number>`; no number = no entry) · what LEAVES the skill (obsolete/coded/absorbed rule, or 1 line why nothing leaves). Summarize where proposals cluster; a section receiving ≥3 becomes a short checklist or its own file.

**Mandatory writing rules:**
- Imperative action only; no reason, case, incident, example, date, or number in skill text (those stay in evidence).
- Positive form ("stage by explicit path"); keep prohibitions only as hard guardrails beside their positive action.
- Role page = numbered `## Process` steps ending in `Done when <checkable criterion>`. Put branch-specific references/templates/tables in sibling files named by the step that uses them, loaded only when that branch fires. Add each proposed rule to the step it belongs to or that step's sibling.
- Principle, not case: name the CONDITION, never a specific skill/tool/file/date ("and when it's not that case?"). Group two incidents under one condition into one entry with two measurements.
- Belonging test (all three, applies to existing text too): about coordinating (role, gate, handoff, proof, rotation, journal), not stack/tool/build; orchestration fails without it; holds across repos/languages. Failed one → move to plan, project `CLAUDE.md`, domain skill, or lessons.
- Size ceilings: `SKILL.md` ≤ 8,000 chars; each `references/` page ≤ 13,000 chars (additions at ceiling must shorten/merge text in same file). Cross-page duplication → keep one, point from the other.
- Role pages stay self-sufficient (never point non-planner/arbiter roles to `SKILL.md`).
- `scripts/checar-orquestrar.sh` (hangar repo) must pass (or explicitly state which check fails and why).

| Case (reject) | Principle (accept) |
|---|---|
| "`<name>` skill runs crippled inside a Task" | "a skill invoked inside a Task runs whole; a skipped step is a block" |
| "`<name>` reviewer ignores `<ext>` files" | "a tool with an extension filter reports nothing about code it never read; check it serves this Task's files" |

## Exclusions & delivery

Exclude praise/summaries, one-off external failures (quota/full disk → report note), and rewritten acceptance criteria. Case-phrased guidelines → rewrite as principles.

Save to `~/.hangar/orq/<date>-<gid>.md` (proposal only; user applies). Send arbiter only the file path and the three most important lines.
