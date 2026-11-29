# Executor — receiving a correction recipe

Read at `executor.md` step 7 when `REPROVA` arrives.

1. Reproduce the cause: run the recipe's "Cause reproduced" steps and observe the defect directly.
2. Sweep siblings: `git grep` the symbol repo-wide and fix every caller with the same defect in one pass (treat any recipe/kick-off list as starting point, run the discovery command yourself, report divergences, and list intentionally skipped siblings with reason). Scope unit: function recipe → file; network module → route.
3. Apply steps, run proof, return to `executor.md` step 4, freeze round R+1, send to reviewer. Proof `REPROVA` with no code change → return to `executor.md` step 7 with `Phase: prova` on the same stash.

Stop, report to arbiter, and wait when:
- `REPROVA` carries `--reincide`, or a `[decisao]` you sent governs this correction (scope, recipe, execution): wait for arbiter reply; self-announced deadlines decide nothing (context-ceiling notice is not blocking — keep working);
- recipe mismatches code (missing symbol, non-reproducing bug, truncated text): keep scope unchanged, improvise nothing;
- recipe breaks something else: report with evidence;
- you disagree with evidence: arbiter decides, never debate reviewer.

## Report line

```
Cause reproduced: <what you observed running the recipe's steps, before the fix>
```
