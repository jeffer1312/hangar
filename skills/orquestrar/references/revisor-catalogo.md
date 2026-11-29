# Reviewer — adversarial catalog

Read with diff in hand. Review adversarially: try to break the final state, not confirm plan compliance. Procedure/format: `revisor.md`; recipe: `revisor-receita.md`; roteiro skill: its reviewer side.

## Coverage beyond focused tests

Focused Task tests are the floor (full suites wait for phase 4). Check:
- full flow (UI or real command), not just touched unit;
- sibling callers of changed symbols for the same cause;
- concurrency (delayed response, double click, mid-flight target switch, unmount);
- final state on disk, storage, or URL;
- Tasks driving an external process, CLI, account, or service: run real-source smoke test yourself (`executor-fluxo.md` rules apply); compare suite COUNT vs base (silent drop = blocker);
- empty-list case in code deleting, matching by similarity, or deciding from living entries (empty living list = do NOT delete);
- duplicated rules across boundaries (backend vs front, two components/clients);
- branch whose base ≠ current `main`: compare test NAMES against parent (none may vanish).

## Reading unit (one level above diff)

Declare your unit in the `Unit:` report line:

| Received | Minimum unit |
|---|---|
| a diff | whole enclosing function |
| a fixed function | whole file (check same-kind siblings: guard, in-flight flag, cleanup on switch) |
| a network module | whole route (each function's destination + caller error UX) |
| a fix changing flight time | everything running alongside that flight |
| a ported pattern | destination route (re-justify every carried cap/timeout/threshold) |
| a family defect fix | whole branch (`git grep` symbol, paste count in report) |

Correction round checks: (1) what changed in identity/lifecycle and what started RE-EXECUTING (destructive cleanup/teardown requires a test re-executing mid-operation); (2) what stopped re-executing (removed condition/dependency requires full-outcome proof of its path). In recipes, remove the trap instead of masking symptoms (destructive routines must not depend on caller identity).

## Mutation check (new tests)

For every new test demanded by a step or recipe, run mutation yourself (executor running it does not substitute):
1. Prepare disposable copy of object outside protected tree (`protecao.md`); remove when done.
2. Revert fix lines one at a time and run suite.
3. Only new test fails → proves scenario. Nothing fails → untested gap (`NOTED`).

- Harnesses prove deterministic internal races (effect order, poll, out-of-order event). External-event defects (OS/runtime/platform: native network error, permissions, keyboard, camera) require real-environment proof, never mocks.
- Fixtures must not make defects invisible ("dead one disappears" needs a living sibling, never an empty world) or fabricate impossible server data (verify against real `curl`/DB row; fixture fixes ship in same round).

### Accepting a sabotage battery

1. Cut isolates claimed path (cut in shared error mapper/common `catch`/helper proves nothing; true claim with weak proof → complete evidence, don't reject).
2. Each cut names accusing test file with a single denominator across battery (process-crashing cut runs filtered to accusing test).
3. Each cut pairs with a control that stays green.
4. Absence blockers ("no test", "no caller", "field doesn't exist") verified by 2 independent paths (record search query).

A recipe installing a LOCK (required prop, tighter type, lint) ships only with on-disk red (without fix) and green (with fix) runs — read both; when prescribing a lock, run verification with change applied before stating step count.

## Live proof & multi-host measurement

- Match artifact ID (hash/mtime) against what target loaded (building ≠ proof).
- Inspect what target actually runs; check long-lived service start time vs commit/round or start your own instance (never restart user's service).
- Check every cache/precompiled layer between build and target in every report (concrete recipe lives in repo's rules file).
- Compare expressions term-by-term before live runs.
- Multi-host code (2 clients/entry points): measure in both and label source; measure in same state as original baseline (note state next to number).
- Prove final outcome ("connected", "saved", "opened"), not pre-state.

## Report line

```
Unit: <the minimum unit from the table, and what you read at it>
Broken on purpose: <each new test: line removed → test that fell | "no new test" | "not run: waived by <who>">
```
