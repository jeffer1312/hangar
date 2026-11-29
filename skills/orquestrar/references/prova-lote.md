# Proof batch (`Prova: lote(N)`)

Read when `orq batch take` prints a batch; read only your role's section and named siblings.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

## Arbiter

1. `orq batch take` prints `lote <n>: T<N> <roteiro> <commit> …` (absolute roteiro paths).
2. Open proof session from executor row (`arbitro-lancamento.md`) on integrated branch at tip containing all printed commits. Kick-off: this page path, `Role: proof session`, `Batch: <n>`, full printed line, durable dir.
3. Once all result files exist, open judge from reviewer row. Kick-off: this page path, `Role: proof judge`, `Batch: <n>`, durable dir.
4. Any `fail` in `pareceres/lote-<n>.md` → ONE fix Task in next wave (`arbitro.md` steps 2–5) listing every failed Task and its result file.

Done when `pareceres/lote-<n>.md` exists and any failures form one next-wave Task.

## Proof session

1. Verify `git merge-base --is-ancestor <commit> HEAD` for each printed Task (missing → stop and notify arbiter).
2. Run each roteiro whole in printed order without editing code (record failures, never fix).
3. Write `<durable dir>/provas/lote-<n>/task<N>.md`: line 1 = `pass` or `fail`; per roteiro step, action + observed result + absolute path of evidence files kept under `<durable dir>/provas/lote-<n>/`.
4. Send arbiter only the directory path.

Done when every printed Task has its result file.

## Judge (reviewer row)

1. Read each `provas/lote-<n>/task<N>.md`, its roteiro, and cited evidence (if roteiro cites a skill, read its reviewer side). A roteiro step without evidence → `fail` ("no evidence").
2. Write `<durable dir>/pareceres/lote-<n>.md`: one line per Task, `T<N>: pass | fail — <reason, evidence path>`.
3. Send arbiter the path (fix nothing, open no Task).

Done when every batch Task has its `pass` or `fail` line.
