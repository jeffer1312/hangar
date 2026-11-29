# Arbiter — launch and handover to orchestrator

Read whole once at user's "go ahead". Return to `arbitro.md` once first wave is released.

`orq` = `~/.claude/skills/orquestrar/scripts/orq.py --dir <durable dir>`.

## 1. Pre-flight

Run `~/.claude/skills/orquestrar/references/arbitro-lancamento.md`, "Launch" items 1–5 whole; red baseline → user decides before anything opens.

Checks specific to this skill:
1. `## Quem é quem` has rows for every opened role (`papel` verbatim `executor`, and `revisor` on `Revisão: sessão`, plus final review & retrospective), complete `abertura` cells accepted by the session creator (read-only roles never carry `--headless`), and `executor` `sessão` ending in `*`. Missing/wrong → fix with user now; launch waits.
2. Stamped plan (`orq plan-check <plan> --repo <repo> --stamp`) declares `Paralelo:`, `Integração:`, additive files, and a-priori estimates.
3. Triage mode: `--jev on --regex shadow` unless user ordered otherwise (regex drops only after user reviews `would_drop` lines in first run and enables `--regex on`).

Done when baseline is recorded, table passes, and triage mode is set.

## 2. Group (gid before `orq init`)

Create single-member orchestration group (open no session):

```bash
hangar-send --pair --orq "<work> — each session's role is in the regras-<gid>.md contract"
```

Read `gid` from your sidecar. If team was configured in another planner session, link its record via the authenticated API before completing contract sections:

```http
POST /api/sessions/<work-session>/orq/grupo
Content-Type: application/json

{"gid":"<real-gid>","mtime":<mtime-read-from-GET-orq>}
```

On HTTP 409, re-read current record without overwriting table/choices. Founder's own draft links automatically on group creation. Re-read `GET /orq` and use returned file (shared record). Single-member group stays alive; watchdog joins orchestrator-opened sessions.

Done when sidecar has `gid` and `orq` mark.

## 3. Contract, init, start

1. Complete linked `regras-<gid>.md` preserving team table (`~/.claude/skills/orquestrar/references/planejamento-equipe.md` skeleton; header from `~/.claude/skills/orquestrar/references/arbitro.md`, "The four files") and add under header:

   ```markdown
   > Orchestrator: <gid>-orq, a program without a model. It releases Tasks, opens sessions, delivers kick-offs, merges and integrates. Its messages are signed [painel: orquestrador <gid>]; never reply to them.
   ```

2. Write closing items in `<durable dir>/fechamento.md` (`~/.claude/skills/orquestrar/references/arbitro-encerramento.md`, "Closing items").
3. Initialize, log start, and run `orq advance` immediately (releases first wave without waiting for watchdog):

   ```bash
   orq init --auto --jev on --regex shadow --arbiter <you> --repo <repo> \
     --contract <regras path> --plan <user plan dir>/<user plan stem>.orq.md --untouchable <glob>…
   orq event execucao_inicio --plano <plan> --branch <branch> --gid <gid>
   orq advance
   ```

   Durable dir: `~/.hangar/orq/<date>-<gid>/`. Later triage/untouchable change → re-run `orq init` with every argument, changing only that one.

Done when `orq.json` has `"auto": true`, `execucao_inicio` is logged, and `orq advance` ran once.

## 4. Arm watchdog

```bash
systemd-run --user --unit=vigia-<gid> --property=Restart=always --property=RestartSec=20 \
  ~/.claude/skills/orquestrar/scripts/vigia.sh <you> -e ~/.hangar/orq/<date>-<gid> -m 5
```

Each cycle also runs `orq advance`. Proof: `[vigia] ARMED …` arrives within 2 min (`active` is not proof). Never pause it to ask the user (ask in text with recommendation/deadline so orchestrator continues). Disarm only after `execucao_fim` and confirmed cleanup (or recorded impediment).

## 5. Hand over

1. Check `<durable dir>/timeline-<date>-<gid>.jsonl`: one `advance` line per opened session and delivered kick-off for wave 1.
2. Confirm `orq ball` names every wave-1 executor.
3. Any `failed` line or missing wave Task → `arbitro.md`, row `advance_falhou`.
4. Send user one line: launched, wave-1 Task count, and orchestrator row in Hangar.

Done when wave-1 executors hold the ball. Switch to `arbitro.md`.
