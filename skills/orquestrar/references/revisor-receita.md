# Reviewer — the recipe

Read at `revisor.md` step 3 for every blocker (blocker without recipe is not a delivery).

```
Cause reproduced: <step by step that makes it happen + what is observed>
Where: <file:line, exact function/symbol>
All the callers: <git grep of the symbol — the COMPLETE list, not "and others">
Proof of the recipe: <what I measured that supports step 1 — the MECHANISM I propose, not the defect>
Steps:
  1. <concrete change>
  2. <...>
Final behavior: <what starts happening under the same step by step>
Proof: <test/harness to create or run, and what it must say>
```

## Field rules

- Describe one design. If you can't close the recipe, investigate further or downgrade to `NOTED` stating what's missing.
- Mandatory caller inventory for "unify X", "centralize Y", "every path validates Z": run `git grep`, paste full list, state each caller's new state.
- Async consumer data → declare all three states (success, failure, pending). Action typing into user session → declare trigger. Applies equally to arbiter-closed recipes in replanning.
- Branching a function or syncing state across instances → cite by `file:line`: the read deciding the branch (at entry or after which `await`), every caller (including automatic), and every writer of that state after that read.

## Close the class, not the entry

- GLOBAL ACTION defect (focus, scroll, shared-store write): `git grep` every verb site performing the action and fix all at once; state cause as what code does wrong (naming a state/origin component only describes an entry).
- Stuck/wrong STATE defect: count every door reaching the condition, including non-symbol paths (conditional unmount, route change, parent teardown); prefer closing the condition over patching each door.

## Prove before sending

1. Framework MECHANISM (cleanup, lifecycle, unmount, reactivity, flush order): stamp the live instance before acting and check stamp after (presence alone can't tell "reappeared" from "never left").
2. Sizing NUMBER (cap, reserve, layout limit): measure why the element has its current size first.
3. ORDERING rule: write the general rule (e.g., "most specific claim wins") and explicitly answer "and when neither matches?".
