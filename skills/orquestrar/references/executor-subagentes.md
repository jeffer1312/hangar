# Executor — subagents inside your session

Read at `executor.md` step 3 before first subagent, and step 4 on round 1.

| The steps… | Execution |
|---|---|
| disjoint file sets | parallel subagents (1 per set) |
| dependent output or shared file | you, in series |
| read-only (callers, tracing, precedents) | parallel subagents |

- Give each arm the literal list of files it may touch.
- Arms only edit/read and report to you; git, verification, plan checkboxes, contract, and every message to another session stay with you.
- After all return: inspect changes, run verification once (step 4), freeze, and list each arm's touched files in report.
- Round 1 (before sending): dispatch contract tooling table's reviewer subagents in parallel with explicit Task paths. Correction round: re-run only if fix grew beyond recipe (new file, new symbol, unnamed step).
- Unclear output or edits outside an arm's file list → revert its part and redo yourself.

## Report line

```
Subagents: <arm → files it touched, or "none"> · reviewers: <names dispatched from the contract's tooling table | "the contract has no table" | "waived by <who>">
```
