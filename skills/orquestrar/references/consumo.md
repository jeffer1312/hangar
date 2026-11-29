# Consumption per role

Whoever opens a session measures its interval (reviewer measures verifier; arbiter measures own period). Read at opening, closing, and phase 5. No periodic polling, price lookups, or sweeping unrelated conversations.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

## Capture start and end

Use active Rust `<hangar-server>` (plan records Hangar checkout path; if unavailable, record the gap — never fall back to Python collector). Create `<durable>/medicao/` and pass confirmed absolute transcript path (never tmux name or glob):

```bash
<hangar-server> usage snapshot \
  --provider <claude|codex|pi|omp|kimi> --transcript <caminho-absoluto> \
  --role <papel> --session <nome> --model <modelo-observado> --effort <esforço-observado> \
  > <durable>/medicao/<name>-inicio.json
```

- Capture before first request (`-inicio.json`) and at close (`-fim.json`); verify exit code before recording.
- Already-running session: start marks observed period only (never synthesize zero start).
- Change of session, role, or model (or splitting Tasks/rounds): close current pair and open new distinct file names (never overlap total + parts).
- Wait for confirmed transcript creation before first request. Unreachable/lost source → record gap (missing end ≠ zero).
- Observe model and effort from the live session, never infer from contract or per call.
- Wait out partial writes; invalid JSON or reset counters block exact measurement. Report zero-delta pairs without counting as proven usage.

## Report

```bash
<hangar-server> usage report \
  --pair <durable>/medicao/<session1>-inicio.json <durable>/medicao/<session1>-fim.json \
  --pair <durable>/medicao/<session2>-inicio.json <durable>/medicao/<session2>-fim.json \
  > <durable>/medicao/relatorio.json
```

- Sums `end - start` per role (uncached input, cache read/created, output + source/identity/interval); overlapping intervals, swapped/truncated/rewritten files, or incompatible counters fail explicitly.
- Generate on the same machine before moving/archiving transcripts.
- Total covers registered pairs only; give subagents with own transcripts their own role-linked pairs or declare missing coverage (never discover children by directory/name).
- Keep `eventos.jsonl` types unchanged; log report paths via `orq log` and pass into phase-5 kick-off.
- Observed window includes idle time (not productivity); tokens ≠ price or subscription %; account quota shifts require separate attribution. Hangar panel shows live coverage, while interval measurement here stays authoritative.

## Comparing configurations

Used by phase 5 for waste and model cards. Model-switch test requires authorization (spends quota; phase 5 never triggers it): 2–3 runs per authorized config on representative tasks (same prompt, repo, criteria), logging versions, cache-split tokens by role, rejections, and verification. A single run is observation, not proof.
