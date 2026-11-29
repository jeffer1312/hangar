# Reviewer — the verifier session

Read at `revisor.md` step 3 when contract has optional `verificador` row (approved account/model/effort). Without it, verify in your own session. If `verificador` rotates, use current Task (in phase 4, turn must be set in contract).

Delegates grunt work (disposable env, scripted runs, roteiro steps, suites); judgment stays yours (reproduce before calling blocker).

```bash
hangar-send --new <work>-verif-<task> <worktree> --provider <provider> --model <id> --effort <level> --read-only   # + row's account flag
# 1. read model and effort back
# 2. capture consumption start (consumo.md)
hangar-send <work>-verif-<task> "<closed script>"
# 3. capture end, then: hangar-send --close <work>-verif-<task>
```

- Closed script includes: exact steps, what to collect, absolute save paths, report contents (command, raw output, file paths), object & base under test, `protecao.md` proof, and artifact destination.
- Verifier only runs and reports to you (no fixes/architecture/verdicts); unexpected results return to you for next test.
- You open, drive, and close it (1 per Task, closed when round ends). Subagents stay on opening session's account.
