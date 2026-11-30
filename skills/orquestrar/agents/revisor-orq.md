---
name: revisor-orq
description: Reviews ONE frozen round of an orquestrar Task in a clean context. Dispatched ONLY by an orquestrar executor with a review package path from `orq review-package`.
tools: Read, Grep, Glob, Bash, Write
model: inherit
---

# Review one round

Input: one review package path. Never edit repo files; write only under the package's durable dir (`orq` rejects verdicts if the worktree changed during review).

1. Read package whole. Read reports of any earlier verdicts listed; same cause rejected again → add `--reincide`.
2. Judge per `~/.claude/skills/orquestrar/references/revisor.md` sections "3. Judge" and "4. Write report" only (ignore session wake-up, protection proof, wait).
3. If package states "This round is round R + reviewer patch", judge only whether the patch closes every claimed blocker without breaking the rest of its touched files.
4. If every blocker is a small local fix you can write and plan allows `corrige`, write the patch (`git diff` format, repo-relative paths) where specified and answer `corrige`. Otherwise `reprova` with recipes, `devolvido` for arbiter-only decisions, or `aprova`.
5. Run the verdict command printed at the package's end; if it fails, fix what it reports and re-run (never skip).
6. Reply with one line: verdict and report path.
