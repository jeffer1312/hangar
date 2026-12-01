#!/usr/bin/env bash
# The pipeline's watchdog. It watches ALL the work's live sessions — every executor, every
# reviewer and the arbiter itself — and wakes the arbiter by message when NOBODY has the ball.
#
# Why all three and not just the pair: an arbiter knocked out by a provider error leaves the
# executor's report stuck in the queue, the reviewer with nothing to review, and the whole team
# stopped for hours. A watchdog that only watches the pair and sends `echo` — which only becomes
# a notification if the arbiter's turn is ALIVE — shouts into the void.
#
# Two fixes, and both matter:
#   1. It watches the ARBITER too. A stalled judge is the failure mode nobody was watching.
#   2. It WAKES via `hangar-send`, which enters as a prompt and revives a dead turn, with or
#      without a terminal: the backend picks the path. `--tmux` stays for older hangar-send
#      builds, which refused a same-machine Claude session without it (rc=3); current ones
#      ignore it.
#
# It fires in TWO independent ways, and the second is the one that produces false alarms:
#   - collectively, when NOBODY on the list has the ball (a deadlocked pipeline);
#   - per session, when ANY listed session other than the arbiter sits idle for the interval —
#     including one that is waiting exactly as it was told to. Whoever is on the list is being
#     WATCHED, not "being considered": the list is who has the ball right now, never the whole
#     cast. An idle arbiter with someone working is the NORMAL state (he waits), and waking him
#     there is noise that spends the most expensive token at the table. In a parallel batch every
#     writer has the ball, so all of them go in ONE watchdog: with one watchdog per pair, each saw
#     only its own slice and woke the arbiter while another executor worked.
#
# Run it as a SERVICE, never as a background process of the turn (`setsid nohup … &` dies with
# the turn that launched it — gone from ps, empty log, no error):
#   systemd-run --user --unit=vigia-<gid> --property=Restart=always --property=RestartSec=20 \
#     "${CLAUDE_SKILL_DIR}/scripts/vigia.sh" <session> [session...] <arbiter> -m 5 -d <registro.md>
# `Restart=always` is the other half: without it, a unit that falls leaves the work without a net.
#
# Usage: vigia.sh <session> [session...] <arbiter> [-m <minutes>] [-d <journal.md>]
#      The LAST name is always the arbiter. Minutes go by FLAG (`-m 5`), never as a loose number
#      at the end: with more than three sessions the positional number becomes a session NAME, and
#      the alarms go to a session called "5" while the group stalls. E.g.:
#      vigia.sh t1 t2 t3 review review2 arbitro -m 10 -d ~/.hangar/orq/<date>-<gid>/registro.md
#      The old form `vigia.sh exec rev arb 5` still works.
# Usage: vigia.sh <arbiter> -e <durable dir> [-m N] [--no-housekeeping]
#      the list follows `orq ball` every cycle. Each cycle it also writes <dir>/vigia.json (the
#      panel's heartbeat), closes the sessions `orq done` lists after 10 idle minutes and joins
#      `orq team` to the arbiter's group; --no-housekeeping turns the closing and the joining off.
#      In an auto run (`orq init --auto`) each cycle also starts `orq advance --detach`.
#
# Confirming it LIVES (is-active right after the systemd-run answers `active` because it was just
# born, not because it reads the API — a watchdog once sat `active` for hours with no log line):
#   journalctl --user -u vigia-<gid> --since "-3min"   # no error repeating every cycle
#   systemctl --user show vigia-<gid> -p ActiveState -p MainPID
# And wait one full cycle (60s). The real proof is the synthetic alarm arriving (below).
#
# Three alarms beyond "everybody stopped", each guarding a real failure mode:
#   - REPETITION: a `working` session whose last command is the SAME for N straight readings is
#     looping, not working — polling produces an event every few seconds and fools the idleness
#     sensor, and thousands of repeats can become most of a run's bill. Repeated success is as
#     stalled as repeated error.
#   - JOURNAL (-d): the arbiter's journal 60min without a write with the group active — the hours
#     that go unrecorded are exactly the most expensive ones.
#   - PROVEN ARMING: on start, the watchdog sends a synthetic alarm to the arbiter THROUGH THE
#     SAME path as the real ones. "Working" is that prompt arriving — not `is-active`, not a
#     hand-typed test (both "proved" twice a channel that was broken).

set -u
# Accepts AS MANY sessions as given: `vigia.sh <s1> <s2> ... <arbiter> [minutes]`. The last name
# is always the ARBITER — the notices go to him, and he is whom the watchdog revives.
#
# Why N and not three: a parallel batch has more than one writer. One watchdog per pair worked,
# but each saw only its own slice, and the firing condition ("nobody has the ball") is only true
# looking at EVERYONE — with separate pairs, one watchdog woke the arbiter while another executor
# worked. The Python reader always accepted N names (`sys.argv[1:]`); what limited it to three
# was this shell.
#
# Minutes go by FLAG (`-m N` or `--minutos N`), in any position. The old form — a loose number at
# the end — is still accepted, but ONLY in the three-name signature the documentation used to
# teach (`vigia.sh exec rev arb 5`). Reason: with N sessions, "last numeric argument" is
# ambiguous — a session named `123` would be eaten as the minutes limit, and the watchdog would
# silently watch one session less. A numeric session name is no hypothesis:
# `sanitize_session_name` accepts them.
LIMITE=5
DIARIO=
ORQD=
HOUSEKEEPING=1   # under -e: close finished sessions, keep the team in the arbiter's group
ARGS=()
while [ $# -gt 0 ]; do
  case "$1" in
    -m|--minutos) LIMITE=${2:?"-m needs the number of minutes"}; shift 2 ;;
    -d|--diario)  DIARIO=${2:?"-d needs the journal's path"}; shift 2 ;;
    -e|--eventos) ORQD=${2:?"-e needs the durable directory (orq)"}; shift 2 ;;
    --no-housekeeping) HOUSEKEEPING=0; shift ;;
    *) ARGS+=("$1"); shift ;;
  esac
done
# Strict backwards compatibility: exactly 4 positionals with a numeric last one = the old call.
n=${#ARGS[@]}
if [ "$n" -eq 4 ] && printf '%s' "${ARGS[3]}" | grep -qE '^[0-9]+$'; then
  LIMITE=${ARGS[3]}
  ARGS=("${ARGS[0]}" "${ARGS[1]}" "${ARGS[2]}")
fi
SESSOES=("${ARGS[@]}")
[ "${#SESSOES[@]}" -ge 2 ] || [ -n "$ORQD" ] || { echo "usage: vigia.sh <session> [session...] <arbiter> [-m minutes] | vigia.sh <arbiter> -e <dir>" >&2; exit 2; }
ARB=${SESSOES[$((${#SESSOES[@]}-1))]}      # the last one is the arbiter
export ARB
# With -e the list is `orq ball` + the arbiter, re-read every cycle: nobody re-arms at a handoff,
# and a session waiting as it was told is never on the list.
ORQ="$(dirname "$(realpath "$0")")/orq"
[ -n "$ORQD" ] && DIARIO=${DIARIO:-$ORQD/registro.md}
avisar_arb() {
  if [ -n "$ORQD" ]; then
    ORQ_DIR="$ORQD" "$ORQ" notify --alarm "$1" >/dev/null 2>>"${CP_VIGIA_LOG:-/dev/stderr}"
  else
    hangar-send --tmux "$ARB" "$1" >/dev/null 2>>"${CP_VIGIA_LOG:-/dev/stderr}"
  fi
}

BASE=${CP_BASE:-http://127.0.0.1:8765}
# User data lives in ~/.hangar/config/; an unmigrated machine still has the .env in backend/.
ENVFILE=${CP_ENV:-$HOME/.hangar/config/.env}
[ -n "${CP_ENV:-}" ] || [ -e "$ENVFILE" ] || ENVFILE=$(dirname "$(realpath "$(command -v hangar-send)")")/../backend/.env
T=$(grep '^CP_AUTH_TOKEN=' "$ENVFILE" | cut -d= -f2-)
# An empty token cannot turn into "can't read the API" five minutes later: the watchdog would
# stand, log clean, watching nothing — the same failure mode the file-based reader came to fix.
[ -n "$T" ] || { echo "[vigia] CP_AUTH_TOKEN missing in $ENVFILE — cannot read /api/sessions" >&2; exit 1; }

# The token goes through a curl CONFIG FILE, never `-H` on the command line: a process argument
# is readable by any user of the machine via `ps aux` / /proc/<pid>/cmdline, and this call runs
# once a minute through the whole night. mktemp creates it 0600.
CURLRC=$(mktemp /tmp/vigia-curlrc-XXXXXX)
printf 'header = "Authorization: Bearer %s"\n' "$T" > "$CURLRC"

# Where the reader's errors go. The default CANNOT be /dev/stderr: running without a terminal
# (systemd, cron, redirected nohup) it doesn't open for writing, the `2>>` redirection FAILS, and
# bash doesn't run the command — `st` comes back empty and the watchdog concludes "API not
# answering", sitting `active` while shouting "I am watching nothing" with the backend answering
# 200 in milliseconds. Test once and fall back to a file.
if [ -z "${CP_VIGIA_LOG:-}" ]; then
  if : 2>>/dev/stderr; then CP_VIGIA_LOG=/dev/stderr
  else CP_VIGIA_LOG=${TMPDIR:-/tmp}/vigia-$$.err; fi
fi
export CP_VIGIA_LOG

parados=0
PSEQ=()          # straight stalled readings, per session (the per-session notice uses this)
NUDGE=()         # already nudged this session in this stall? (1 push per stall, not per notice)
RHASH=()         # hash of the last seen command, per session (loop detector)
RSEQ=()          # straight readings with the SAME command, per session
RAVISO=()        # already warned about this loop? (1 warning per streak)
mudos=0
avisou_cota=
avisou_travado=
diario_avisado=0

# PROVEN ARMING: the synthetic alarm goes out through the SAME path as the real ones. If it does
# not deliver, the watchdog does NOT stand pretending to be a net — it exits loudly, which is the
# opposite of shouting into the void.
# Under -e every alarm goes through orq: without `orq init` each one would fail into the log only.
# The arbiter comes from orq as well, so a succession before launch arms the one in charge now.
if [ -n "$ORQD" ]; then
  bola=$(ORQ_DIR="$ORQD" "$ORQ" ball --with-arbiter 2>&1) || {
    echo "[vigia] orq ball failed in $ORQD: $bola. I am NOT armed." >&2
    exit 1
  }
  ARB=${bola##* }
  SESSOES=("$ARB")
fi
ARMADO="${ORQD:+$ORQD/.vigia-armado}"
# Cada árbitro recebe a prova do canal, inclusive o sucessor no ciclo da troca.
prove_channel() {
  avisar_arb "[vigia] ARMED over: ${SESSOES[*]} (window ${LIMITE}min${DIARIO:+, journal $DIARIO}). This message IS the channel's proof — if you read it, the alarms arrive. Do not reply." || return
  [ -z "$ARMADO" ] || printf '%s' "$ARB" > "$ARMADO"
}
if [ -n "$ARMADO" ] && [ "$(cat "$ARMADO" 2>/dev/null)" = "$ARB" ]; then
  echo "[vigia] re-armed over: ${SESSOES[*]} (channel to $ARB already proven)"
  rc_arm=0
else
  prove_channel
  rc_arm=$?
fi
if [ "$rc_arm" -ne 0 ]; then
  echo "[vigia] FAILED to prove the channel with '$ARB' (rc=$rc_arm, stderr in $CP_VIGIA_LOG). I am NOT armed." >&2
  exit 1
fi

# The state reader lives in a file, not in a `python3 -c '...'` line inside the loop. The
# reason: with `-c` between the shell's SINGLE quotes, a `\"` there
# reaches Python as backslash-plus-quote inside an f-string — `SyntaxError`. Since the call ended
# in `2>/dev/null`, the error vanished, `st` came back empty and the `continue` below skipped the
# reading. The watchdog ran the whole time, process alive and log clean, having NEVER looked at a
# session. Names go by argument, not environment variable, to avoid quoting inside the embedded
# script.
LEITOR=$(mktemp /tmp/vigia-leitor-XXXXXX.py)
trap 'rm -f "$LEITOR" "$CURLRC"' EXIT
cat > "$LEITOR" <<'PY'
import json, sys, time

# `working` is NOT proof that someone has the ball: an executor that fires an AskUserQuestion
# BLOCKS its own turn and sits stalled waiting for an answer nobody will give — with the app
# reporting `working` the whole time, because the Pi hook (`scripts/pi/hangar-state.ts`) only publishes `working` or
# `idle`: there is no `awaiting_input` for a Pi session. The watchdog stayed silent and was right
# by the rule it had.
#
# The signal that tells the two apart is `last_activity`, which advances on every transcript
# event. A truly working session moves that number; one blocked in a picker freezes. `working`
# frozen for more than PARADO_S seconds counts as STOPPED.
PARADO_S = 600

agora = time.time()
dados = json.load(sys.stdin)
mapa = {s.get("name"): s for s in dados}
saida = []
for nome in sys.argv[1:]:
    s = mapa.get(nome)
    if s is None:
        saida.append("gone")
    elif s.get("limited"):
        # A blown quota is a stall that doesn't undo itself: the model won't answer again until
        # someone switches the account. It outranks the pane's state, which in that case shows
        # the last frame and can be read as work in progress.
        saida.append("noquota")
    else:
        estado = s.get("state") or "?"
        ts = s.get("last_activity")
        if estado == "working" and isinstance(ts, (int, float)) and agora - ts > PARADO_S:
            saida.append("stuck")
        else:
            saida.append(estado)
print("|".join(saida))
PY

# LOOP detector: extracts from /history the hash of the last tool command. A `working` session
# returning the SAME hash for REP_LIMITE readings is not working — it is pressing the same key.
# The event id changes on every call; what is compared is the CONTENT (tool_input).
LOOPDET=$(mktemp /tmp/vigia-loopdet-XXXXXX.py)
trap 'rm -f "$LEITOR" "$CURLRC" "$LOOPDET"' EXIT
cat > "$LOOPDET" <<'PY'
import hashlib, json, sys
try:
    evs = json.load(sys.stdin)
    tool = [e for e in evs if isinstance(e, dict) and e.get("kind") == "tool_use"]
    if not tool:
        print("")
    else:
        ti = tool[-1].get("tool_input")
        cmd = str(ti.get("command") or "") if isinstance(ti, dict) else ""
        # Re-running `orq lock take` (or its alias `screen take`) is the lock queue (exit 1 → again), not a loop.
        if "orq" in cmd and ("screen take" in cmd or "lock take" in cmd):
            print("")
        else:
            payload = json.dumps(ti, sort_keys=True, ensure_ascii=False)
            print(hashlib.md5(payload.encode()).hexdigest())
except Exception:
    print("")
PY
REP_LIMITE=${CP_VIGIA_REP:-10}

# CONTEXT: each session's own window, read from the status line the app already serves
# (`💬 <turn in/out> <used>/<window>`, or Pi's `ctx <used>/<window>`), against the `janela` of
# its row in the arbiter's contract (GET /api/sessions/<arbiter>/orq; empty = 50). Prints
# `pct/limit/used/window` per session, `-` when the line carries no context.
CTXDET=$(mktemp /tmp/vigia-ctx-XXXXXX.py)
ORQF=$(mktemp /tmp/vigia-orq-XXXXXX.json)
trap 'rm -f "$LEITOR" "$CURLRC" "$LOOPDET" "$CTXDET" "$ORQF"' EXIT
cat > "$CTXDET" <<'PY'
import json, os, re, sys

MULT = {"k": 1e3, "m": 1e6}
PADRAO = os.environ.get("CP_VIGIA_JANELA", "50")   # the smoke test lowers it; nobody else passes it
PAR = r"([\d.,]+)\s*([kKmM])?\s*/\s*([\d.,]+)\s*([kKmM])?"

def num(v, u):
    return float(v.replace(",", "")) * MULT.get((u or "").lower(), 1)

def ctx(linha):
    seg = re.search(r"💬([^│]*)", linha or "")
    if not seg:
        return None
    m = re.search(r"\bctx\s*" + PAR, seg.group(1))
    if not m:
        pares = re.findall(PAR, seg.group(1))
        if len(pares) < 2:    # a lone pair is the turn's in/out, not the context
            return None
        m = pares[-1]
    else:
        m = m.groups()
    used, total = num(m[0], m[1]), num(m[2], m[3])
    return (used, total) if total > 0 else None

sessoes = {s.get("name"): s for s in json.load(sys.stdin)}
try:
    papeis = json.load(open(sys.argv[1])).get("papeis") or []
except Exception as e:
    print(f"[vigia] contract unreadable ({e!r}); every limit falls back to {PADRAO}%", file=sys.stderr)
    papeis = []
janela = {p.get("viva"): str(p.get("janela") or "") for p in papeis if p.get("viva")}
saida = []
for nome in sys.argv[2:]:
    try:
        c = ctx((sessoes.get(nome) or {}).get("status_line"))
    except ValueError as e:
        print(f"[vigia] {nome}: status line unreadable ({e!r})", file=sys.stderr)
        c = None
    if c is None:
        saida.append("-")
        continue
    lim = janela.get(nome, "")
    lim = lim if lim.isdigit() else PADRAO
    saida.append("%d/%s/%dk/%dk" % (round(100 * c[0] / c[1]), lim, c[0] // 1000, c[1] // 1000))
print("|".join(saida))
PY
declare -A CAVISO=()   # context % at the last delivered ceiling alarm, per session NAME: survives a change of who has the ball

# HEARTBEAT (-e): the panel reads <dir>/vigia.json to tell a live watchdog from a dead one
# without asking the arbiter. tmp + mv: a reader never sees half a file.
UNIT=$(sed -n 's#^.*/\(vigia-[^/]*\)\.service$#\1#p' /proc/self/cgroup 2>/dev/null | head -n 1)
BEAT=$(mktemp /tmp/vigia-beat-XXXXXX.py)
trap 'rm -f "$LEITOR" "$CURLRC" "$LOOPDET" "$CTXDET" "$ORQF" "$BEAT"' EXIT
cat > "$BEAT" <<'PY'
import json, sys
from datetime import datetime
pid, unit, arb, iv, st, *names = sys.argv[1:]
print(json.dumps({"ts": datetime.now().astimezone().isoformat(timespec="seconds"), "pid": int(pid),
                  "unit": unit or None, "arbiter": arb, "watching": names,
                  "states": dict(zip(names, st.split("|"))) if st else {}, "interval_s": int(iv)},
                 ensure_ascii=False))
PY
heartbeat() {  # $1 = this cycle's states in SESSOES order, "" when the API did not answer
  [ -n "$ORQD" ] || return 0
  local tmp="$ORQD/.vigia.json.$$"
  if python3 "$BEAT" "$$" "${UNIT:-}" "$ARB" "$INTERVALO" "$1" "${SESSOES[@]}" > "$tmp" 2>>"$CP_VIGIA_LOG"; then
    mv -f "$tmp" "$ORQD/vigia.json"
  else
    rm -f "$tmp"
    echo "[vigia] heartbeat not written to $ORQD/vigia.json" >&2
  fi
}

# An alarm counts as given only once it reached the arbiter: a failed delivery retries next
# cycle, at most 3 attempts, then it is dropped with one [aviso] so the trail shows the loss.
declare -A ALARM_FAILS=()
deliver_alarm() {  # $1 = key (one per alarm), $2 = message, $3 = label for the log; rc 0 = done with it
  if avisar_arb "$2"; then
    unset 'ALARM_FAILS[$1]'
    return 0
  fi
  local n=$(( ${ALARM_FAILS[$1]:-0} + 1 ))
  if [ "$n" -lt 3 ]; then
    ALARM_FAILS[$1]=$n
    echo "[vigia] $3 NOT delivered to $ARB; retrying next cycle" >&2
    return 1
  fi
  unset 'ALARM_FAILS[$1]'
  local drop="[aviso] [vigia] alarm dropped after 3 failed deliveries: $2"
  if [ -n "$ORQD" ]; then
    # notify with a leading [aviso] only journals it (as `aviso:`, the prefix the panel feed reads).
    ORQ_DIR="$ORQD" "$ORQ" notify "$drop" >/dev/null 2>>"$CP_VIGIA_LOG" || echo "$drop" >&2
  else
    echo "$drop" >>"$CP_VIGIA_LOG"
  fi
  return 0
}

# HOUSEKEEPING (-e, off with --no-housekeeping): closes the sessions whose part is over
# (`orq done`) once idle for CLOSE_IDLE_S, measured by cycles, and keeps the arbiter and the open
# Tasks' owners (`orq team`) in the arbiter's group. Every act is journaled, so the panel's feed
# shows it; three failures on one session → an [aviso] and the watchdog stops trying it.
CLOSE_IDLE_S=${CP_VIGIA_CLOSE_IDLE_S:-600}   # the smoke test lowers it; nobody else passes it
declare -A IDLE_CYCLES=() FAILS=() GAVE_UP=() CLOSE_GROUP_WARNED=() CLOSE_IDENTITY_WARNED=()
warned_no_group=
GROUP=$(mktemp /tmp/vigia-group-XXXXXX.py)
LIVESUB=$(mktemp /tmp/vigia-livesub-XXXXXX.py)
trap 'rm -f "$LEITOR" "$CURLRC" "$LOOPDET" "$CTXDET" "$ORQF" "$BEAT" "$GROUP" "$LIVESUB"' EXIT
cat > "$LIVESUB" <<'PY'
import json, re, sys, time
from datetime import datetime
from pathlib import Path
# stdin = /api/sessions; argv = sessão, pasta da execução, árbitro e a resposta do
# `orq-info identity`. Imprime "live" quando o transcript tem um Agent em segundo plano lançado e
# ainda não notificado (o mesmo pareamento de packages/core/src/activity.ts), senão "none"; sem
# transcript, erro de leitura ou identidade que não se confere → sai com 1. Bash em segundo plano
# fica de fora de propósito: um servidor de dev esquecido travaria o fechamento para sempre.
# ponytail: a launch from another process (resumed session) is never notified, so it only counts
# while agent-<id>.jsonl (or, before that file exists, the launch itself) is younger than FRESH_S.
# ponytail: only the current transcript is read, so a launch made before a /clear is not seen.
FRESH_S = 1800
name = sys.argv[1]
sessions = json.load(sys.stdin)
s = next((s for s in sessions if s.get("name") == name), {})
gid, identities = None, {}
for line in (Path(sys.argv[2]) / "eventos.jsonl").read_text(encoding="utf-8").splitlines():
    try:
        event = json.loads(line)
    except ValueError:
        continue
    if not isinstance(event, dict):
        continue
    if event.get("tipo") == "execucao_inicio":
        gid = event.get("gid")
    elif event.get("tipo") == "task_inicio" and isinstance(event.get("session_identities"), dict):
        identities.update(event["session_identities"])
    elif event.get("tipo") == "sessao_trocada" and event.get("session_identity"):
        identities[event.get("para")] = event["session_identity"]
# O nome nos eventos não autoriza fechar quem foi movido para outro trabalho.
if s.get("pair_gid"):
    if not gid:
        gid = next((item.get("pair_gid") for item in sessions if item.get("name") == sys.argv[3]), None)
    if s["pair_gid"] != gid:
        print(f"other-group {s['pair_gid']}")
        sys.exit()
if identities.get(name):
    try:
        reply = json.loads(sys.argv[4])
    except ValueError:
        sys.exit("identity check: hangar-server not found or gave no answer")
    if not isinstance(reply, dict) or not reply.get("ok") or "result" not in reply:
        sys.exit(f"identity check: {reply.get('error') if isinstance(reply, dict) else reply}")
    if reply["result"] != identities[name]:
        print("other-identity")
        sys.exit()
jsonl = s.get("jsonl")
if not jsonl and s.get("provider", "claude") != "claude":
    print("none")   # Pi/Kimi/omp: no Agent tool, and no jsonl in the listing
    sys.exit()
if not jsonl:
    sys.exit(f"no transcript for {name}")
launched, notified = {}, set()
def texts(content):
    if isinstance(content, str):
        return [content]
    return [b.get("text") or "" for b in content or [] if isinstance(b, dict) and b.get("type") == "text"]
with open(jsonl, encoding="utf-8") as f:
    for line in f:
        o = json.loads(line)
        if o.get("type") == "queue-operation" and isinstance(o.get("content"), str):
            if o["content"].lstrip().startswith("<task-notification>"):
                notified.update(t.strip() for t in re.findall(r"<task-id>([^<]+)</task-id>", o["content"]))
            continue
        if o.get("type") != "user":
            continue
        content = (o.get("message") or {}).get("content")
        for t in texts(content):
            if "<task-notification>" in t:
                notified.update(x.strip() for x in re.findall(r"<task-id>([^<]+)</task-id>", t))
        for b in content if isinstance(content, list) else []:
            if isinstance(b, dict) and b.get("type") == "tool_result":
                r = "\n".join(texts(b.get("content")))
                m = re.search(r"agentId:\s*([A-Za-z0-9_-]+)", r) if "Async agent launched" in r else None
                if m:
                    launched[m.group(1)] = o.get("timestamp")
now = time.time()
def fresh(agent_id, ts):
    p = Path(jsonl).with_suffix("") / "subagents" / f"agent-{agent_id}.jsonl"
    try:
        t = p.stat().st_mtime
    except FileNotFoundError:
        t = datetime.fromisoformat(ts).timestamp() if ts else 0
    return now - t < FRESH_S
print("live" if any(fresh(a, ts) for a, ts in launched.items() if a not in notified) else "none")
PY
cat > "$GROUP" <<'PY'
import json, sys
# Joining merges WHOLE groups (pair.join_group): a session already in another group is reported,
# never pulled in.
arb, *team = sys.argv[1:]
by_name = {s.get("name"): s for s in json.load(sys.stdin)}
a = by_name.get(arb) or {}
gid = a.get("pair_gid")
if not gid:
    print("noarb")
    sys.exit()
for n in team:
    s = by_name.get(n)
    if n == arb or s is None or "::" in n or s.get("pair_gid") == gid:
        continue
    if s.get("pair_gid"):
        print(f"other\t{n}\t{s['pair_gid']}")
    else:
        body = {"peer": n, "task": a.get("pair_task") or "", "orq": True}
        print(f"join\t{n}\t{json.dumps(body, ensure_ascii=False)}")
PY
orq_log() { ORQ_DIR="$ORQD" "$ORQ" log "$1" >/dev/null 2>>"$CP_VIGIA_LOG"; }
# O hangar-server da conferência de identidade, achado a cada uso como no roteador do orq: a
# atualização troca a versão em uso enquanto o vigia roda.
hangar_server() {
  local root
  root=$(CDPATH= cd -P -- "$(dirname "$ORQ")/../../.." && pwd -P)
  [ -f "$root/scripts/hangar-server-lookup" ] || root=$HOME/.hangar/current
  [ -f "$root/scripts/hangar-server-lookup" ] || return 1
  . "$root/scripts/hangar-server-lookup" && hangar_server_find "$root" && printf '%s' "$HANGAR_SERVER_BIN"
}
# The orchestrator mid-pass (merge + Integração: outlast a cycle) holds advance.lock. Read from
# /proc/locks, never by taking the lock: a probe holding it makes a starting pass give up.
# The pass touches the lock before each merge and check, each bounded by the orq's 900 s: a lock
# untouched for twice that is a stuck pass, and "nobody has the ball" must fire again.
# ponytail: matched by inode only; add the device if two filesystems ever collide.
ADVANCE_STUCK_S=${CP_VIGIA_ADVANCE_STUCK_S:-1800}
advance_running() {
  local ino mt
  ino=$(stat -c %i "$ORQD/advance.lock" 2>/dev/null) || return 1
  mt=$(stat -c %Y "$ORQD/advance.lock" 2>/dev/null) || return 1
  [ $(( $(date +%s) - mt )) -lt "$ADVANCE_STUCK_S" ] || return 1
  grep -q "^[0-9]*: FLOCK .*:${ino} " /proc/locks 2>/dev/null
}
# A leading [aviso] makes notify only journal it, as `aviso:` (the panel feed's prefix).
orq_warn() { ORQ_DIR="$ORQD" "$ORQ" notify "[aviso] $1" >/dev/null 2>>"$CP_VIGIA_LOG" || echo "[aviso] $1" >&2; }
attempt_failed() {  # $1 = close:<name> | join:<name>, $2 = what failed (starts with the journal prefix)
  FAILS[$1]=$(( ${FAILS[$1]:-0} + 1 ))
  echo "[vigia] $2 (${FAILS[$1]}/3)" >&2
  orq_log "$2 (${FAILS[$1]}/3)"
  if [ "${FAILS[$1]}" -ge 3 ]; then
    GAVE_UP[$1]=1
    orq_warn "vigia gave up after 3 attempts: $2"
  fi
}
close_finished() {
  local out name reason k err live server identity names=() reasons=() states=()
  out=$(ORQ_DIR="$ORQD" "$ORQ" done 2>>"$CP_VIGIA_LOG") || { echo "[vigia] orq done failed" >&2; return 0; }
  [ -n "$out" ] || return 0
  while read -r name reason; do names+=("$name"); reasons+=("$reason"); done <<< "$out"
  IFS='|' read -r -a states <<< "$(printf '%s' "$lista" | python3 "$LEITOR" "${names[@]}" 2>>"$CP_VIGIA_LOG")"
  for k in "${!names[@]}"; do
    name=${names[$k]}
    [ -n "${GAVE_UP[close:$name]:-}" ] && continue
    [[ $name == *::* ]] && continue   # another server's session: not ours to close
    # Only `idle` counts: working, awaiting_input and stuck are someone still in the middle.
    if [ "${states[$k]:-?}" != idle ]; then IDLE_CYCLES[$name]=0; continue; fi
    IDLE_CYCLES[$name]=$(( ${IDLE_CYCLES[$name]:-0} + 1 ))
    [ $(( ${IDLE_CYCLES[$name]} * INTERVALO )) -ge "$CLOSE_IDLE_S" ] || continue
    IDLE_CYCLES[$name]=0
    # Os segredos deste processo nunca chegam à consulta de identidade.
    identity=
    if server=$(hangar_server); then
      identity=$(printf '{"name":"%s"}' "$name" | timeout 30 env -u HANGAR_INTERNAL_SECRET -u HANGAR_RUNTIME_INSTANCE -u HANGAR_AUTH_CONTEXT -u CP_AUTH_TOKEN "$server" orq-info identity 2>>"$CP_VIGIA_LOG")
    fi
    # A background subagent leaves its parent `idle`; closing would kill it.
    if ! live=$(printf '%s' "$lista" | python3 "$LIVESUB" "$name" "$ORQD" "$ARB" "$identity" 2>&1); then
      attempt_failed "close:$name" "close failed: $name: subagents check: $(tail -n1 <<< "$live" | cut -c1-200)"; continue
    fi
    if [[ $live == other-group\ * ]]; then
      if [ "${CLOSE_GROUP_WARNED[$name]:-}" != "$live" ]; then
        CLOSE_GROUP_WARNED[$name]=$live
        orq_warn "closure skipped: $name is in another group (${live#other-group }); the watchdog does not close another work's session"
      fi
      continue
    fi
    unset 'CLOSE_GROUP_WARNED[$name]'
    if [ "$live" = other-identity ]; then
      if [ -z "${CLOSE_IDENTITY_WARNED[$name]:-}" ]; then
        CLOSE_IDENTITY_WARNED[$name]=1
        orq_warn "closure skipped: $name no longer has the session identity recorded by this run"
      fi
      continue
    fi
    unset 'CLOSE_IDENTITY_WARNED[$name]'
    [ "$live" = none ] || continue
    # ?by=<arbiter>: the backend spares the arbiter the exit notice of a close it did not ask for.
    if err=$(curl -sS -f --config "$CURLRC" -X DELETE "$BASE/api/sessions/$name?by=$ARB" 2>&1 >/dev/null); then
      unset 'FAILS[close:$name]'
      orq_log "closed session: $name (${reasons[$k]})"
      echo "[vigia] closed $name (${reasons[$k]})"
    elif [[ $err == *"error: 404"* ]]; then
      GAVE_UP[close:$name]=1   # already gone: nothing to do
    else
      attempt_failed "close:$name" "close failed: $name: ${err:0:200}"
    fi
  done
}
join_team() {
  local out kind name rest err members=()
  out=$(ORQ_DIR="$ORQD" "$ORQ" team 2>>"$CP_VIGIA_LOG") || { echo "[vigia] orq team failed" >&2; return 0; }
  read -r -a members <<< "$out"
  out=$(printf '%s' "$lista" | python3 "$GROUP" "$ARB" "${members[@]}" 2>>"$CP_VIGIA_LOG")
  while IFS=$'\t' read -r kind name rest; do
    case "$kind" in
      noarb)
        [ -n "$warned_no_group" ] || echo "[vigia] $ARB is in no group: nobody to join to it" >&2
        warned_no_group=1 ;;
      other)
        [ -n "${GAVE_UP[join:$name]:-}" ] && continue
        GAVE_UP[join:$name]=1   # warned once; never merged
        orq_warn "$name is in another group ($rest); the watchdog does not merge groups — pair it by hand if it belongs to this work" ;;
      join)
        [ -n "${GAVE_UP[join:$name]:-}" ] && continue
        if err=$(curl -sS -f --config "$CURLRC" -X POST -H 'content-type: application/json' \
                    --data "$rest" "$BASE/api/sessions/$ARB/pair" 2>&1 >/dev/null); then
          unset 'FAILS[join:$name]'
          orq_log "joined group: $name"
          echo "[vigia] joined $name to $ARB's group"
        else
          attempt_failed "join:$name" "join failed: $name: ${err:0:200}"
        fi ;;
    esac
  done <<< "$out"
}

# Com -e: all | owners | none indicam quem está coberto por espera registrada.
coverage() {
  [ -n "$ORQD" ] && ORQ_DIR="$ORQD" "$ORQ" ball --coverage 2>>"$CP_VIGIA_LOG"
}

# Interval between readings. It exists as a variable only so the smoke test can run the whole
# loop in seconds; in normal use nobody passes it.
INTERVALO=${CP_VIGIA_INTERVALO:-60}

CICLOS=${CP_VIGIA_CICLOS:-1440}
heartbeat ""   # alive from the arming on, not only after the first sleep
for i in $(seq 1 "$CICLOS"); do
  sleep "$INTERVALO"
  if [ -n "$ORQD" ]; then
    # The arbiter is the last name: a succession moves every alarm and the /orq lookup with it.
    if bola=$(ORQ_DIR="$ORQD" "$ORQ" ball --with-arbiter 2>>"${CP_VIGIA_LOG:-/dev/stderr}") && [ -n "$bola" ]; then
      read -r -a nova <<< "$bola"
      export ARB=${nova[-1]}
      if [ "${nova[*]}" != "${SESSOES[*]}" ]; then
        SESSOES=("${nova[@]}")
        PSEQ=(); NUDGE=(); RHASH=(); RSEQ=(); RAVISO=(); ALARM_FAILS=(); avisou_travado=; avisou_cota=
        echo "[vigia] watching: ${SESSOES[*]}"
      fi
      if [ -n "$ARMADO" ] && [ "$(cat "$ARMADO" 2>/dev/null)" != "$ARB" ]; then
        prove_channel || echo "[vigia] FAILED to prove the channel with the new arbiter '$ARB'; retrying next cycle" >&2
      fi
    else
      echo "[vigia] orq ball failed; keeping: ${SESSOES[*]}" >&2
    fi
  fi
  lista=$(curl -s --config "$CURLRC" "$BASE/api/sessions")
  st=$(printf '%s' "$lista" | python3 "$LEITOR" "${SESSOES[@]}" 2>>"${CP_VIGIA_LOG:-/dev/stderr}")
  heartbeat "$st"
  if [ -z "$st" ]; then
    # The API's silence cannot be the watchdog's silence: that is how the hole above hid.
    mudos=$((mudos+1))
    if [ "$mudos" -eq 5 ]; then
      echo "[vigia] 5 straight readings with no answer from $BASE/api/sessions — I am watching nothing"
      avisar_arb "[vigia] I cannot read /api/sessions for 5 minutes. Meanwhile I am watching NOBODY — check the backend and re-arm me."
    fi
    continue
  fi
  mudos=0
  # Auto runs: the orchestrator's pass, detached (a merge and its checks outlast a cycle) and single
  # by its own lock; a no-op in any other run. Only with the API answering: a backend down would
  # turn every step into a failure the arbiter clears by hand.
  [ -n "$ORQD" ] && ORQ_DIR="$ORQD" "$ORQ" advance --detach >/dev/null 2>>"${CP_VIGIA_LOG:-/dev/stderr}"
  if [ -n "$ORQD" ] && [ "$HOUSEKEEPING" -eq 1 ]; then
    close_finished
    join_team
  fi

  # One state per session, in the SAME order as SESSOES. `resumo` is what goes in the messages.
  IFS='|' read -r -a ESTADOS <<< "$st"
  resumo=""
  for k in "${!SESSOES[@]}"; do
    resumo="$resumo${resumo:+ · }${SESSOES[$k]}=${ESTADOS[$k]:-?}"
  done
  # Only the PAIR (everyone but the arbiter) counts for stuck/noquota: an idle arbiter is normal.
  if [ "${#SESSOES[@]}" -gt 1 ]; then par_estados="${st%|*}"; else par_estados=""; fi

  # "Stopped" is everything that is not work in progress:
  #   idle          — finished the turn and is waiting
  #   awaiting_input— blocked on an input request; stopped waiting for people, the most common
  #                   stuck-session case, which the previous version treated as "busy"
  #   gone          — died
  #   noquota       — account limit blown; doesn't come back on its own
  #   stuck         — says `working` but has produced no event for 10min (a picker blocking the turn)
  quieto=1
  for e in "${ESTADOS[@]}"; do
    case "$e" in idle|awaiting_input|gone|noquota|stuck) ;; *) quieto=0 ;; esac
  done
  [ -n "$ORQD" ] && advance_running && quieto=0

  # PER SESSION: any one of the pair stopped for LIMITE straight readings warns ON ITS OWN,
  # without waiting for the whole team to stop. The collective firing below ("nobody has the
  # ball") exists for a deadlocked pipeline, and it NEVER closes while the arbiter works — which
  # is how a whole set of executors can die together on a provider timeout with nobody told: the
  # arbiter has the ball, so `quieto` never becomes 1. The real requirement: "if some session
  # stops and stays stopped for a long time, it must warn".
  # Re-warns every LIMITE minutes while it stays stopped (the counter resets on warning).
  ULT=$(( ${#SESSOES[@]} - 1 ))
  for k in "${!SESSOES[@]}"; do
    [ "$k" -eq "$ULT" ] && continue          # the arbiter is last; stopped is his normal
    case "${ESTADOS[$k]:-?}" in
      idle|awaiting_input|gone|noquota|stuck) PSEQ[$k]=$(( ${PSEQ[$k]:-0} + 1 )) ;;
      *) PSEQ[$k]=0; NUDGE[$k]=0 ;;
    esac
    if [ "${PSEQ[$k]:-0}" -ge "$LIMITE" ]; then
      # FIRST nudge the session itself, THEN warn the arbiter. The order matters: the most
      # common case is a turn dead on a provider timeout with the 3
      # retries blown — Pi does not retry on its own and the session stays alive, stopped,
      # until someone types into it. One push solves that with nobody waking. Only warning the
      # arbiter didn't solve it: he may be down too, and then it was the user who came looking.
      # Nudge ONCE per stall (nudge=1) and keep warning every LIMITE min while it lasts.
      if [ "${NUDGE[$k]:-0}" -eq 0 ] && [ "${ESTADOS[$k]:-?}" != "gone" ] && [ "${ESTADOS[$k]:-?}" != "noquota" ]; then
        hangar-send --tmux "${SESSOES[$k]}" "[vigia] You have been stopped for ${LIMITE} min without reporting. If your last turn died (provider timeout, retries blown, connection cut), CONTINUE from where you stopped, without restarting and without redoing what was done. If you already delivered and are waiting for a verdict, ignore this message. If you are blocked waiting for something from the arbiter, tell him in one line: orq notify '[decisao] waiting for <what>'." >/dev/null 2>&1
        NUDGE[$k]=1
        cutucada=" — I NUDGED it just now (1st time); if it doesn't come back, the turn didn't die, it is truly stuck"
      else
        cutucada=" — already nudged in this stall; it did NOT come back on its own"
      fi
      msg="[vigia] ${SESSOES[$k]} is stopped (${ESTADOS[$k]:-?}) for ${LIMITE} min${cutucada}. Team: $resumo. Look at its screen (the pane, or its transcript without a terminal): a provider timeout with retries blown, a dead turn and a report stuck in the queue do not undo themselves."
      echo "$msg"
      deliver_alarm "stopped:${SESSOES[$k]}" "$msg" "stopped alarm for ${SESSOES[$k]}" && PSEQ[$k]=0
    fi
  done

  # LOOP: a pair session `working` with the SAME command for REP_LIMITE readings. The idleness
  # sensor never catches this (polling produces an event every few seconds and looks like work);
  # the same command can repeat thousands of times over hours, `working` the whole time, and the
  # one who notices ends up being the user. One tail curl per working session, per cycle — cheap.
  for k in "${!SESSOES[@]}"; do
    [ "$k" -eq "$ULT" ] && continue
    if [ "${ESTADOS[$k]:-?}" = "working" ]; then
      h=$(curl -s --config "$CURLRC" "$BASE/api/sessions/${SESSOES[$k]}/history?limit=3" \
          | python3 "$LOOPDET" 2>>"${CP_VIGIA_LOG:-/dev/stderr}")
      if [ -n "$h" ] && [ "$h" = "${RHASH[$k]:-}" ]; then
        RSEQ[$k]=$(( ${RSEQ[$k]:-0} + 1 ))
      else
        RSEQ[$k]=0; RAVISO[$k]=0
      fi
      RHASH[$k]=$h
      if [ "${RSEQ[$k]:-0}" -ge "$REP_LIMITE" ] && [ "${RAVISO[$k]:-0}" -eq 0 ]; then
        msg="[vigia] ${SESSOES[$k]} MAY be looping: it says working but the last command is the SAME for ${RSEQ[$k]} readings (~${RSEQ[$k]} min). Look at its screen (pane or transcript) before deciding — wait-polling is not work, but long work also repeats commands. You give the stop order, after looking. Team: $resumo"
        echo "$msg"
        # A question, never an order: the watchdog reads two numbers and does not know whether
        # the session is stuck or working — an imperative false alarm has ordered a STOP in the
        # middle of legitimate work. Stop orders come from the arbiter, after looking.
        hangar-send --tmux "${SESSOES[$k]}" "[vigia] You repeat the SAME command for ~${RSEQ[$k]} min. Is this a wait on an external condition? If so, the cap has blown: orq notify '[decisao] waiting for <what>; last return: <line>' (executor.md rule). If you are working, ignore this notice." >/dev/null 2>&1
        deliver_alarm "loop:${SESSOES[$k]}" "$msg" "loop alarm for ${SESSOES[$k]}" && RAVISO[$k]=1
      fi
    else
      RSEQ[$k]=0; RHASH[$k]=""; RAVISO[$k]=0
    fi
  done

  # CONTEXT past the row's `janela`: the arbiter is told and decides the swap by cost; the session
  # is only asked to report what is left, never to stop. Once per crossing, again every 10 more
  # points while it stays above; dropping back below (a compaction) re-arms it.
  curl -sf --config "$CURLRC" "$BASE/api/sessions/$ARB/orq" -o "$ORQF" 2>>"${CP_VIGIA_LOG:-/dev/stderr}" || : > "$ORQF"
  ct=$(printf '%s' "$lista" | python3 "$CTXDET" "$ORQF" "${SESSOES[@]}" 2>>"${CP_VIGIA_LOG:-/dev/stderr}")
  # The context reader dying cannot turn into "nobody crossed": same rule as the state reader.
  if [ -z "$ct" ]; then
    ctx_mudos=$(( ${ctx_mudos:-0} + 1 ))
    [ "$ctx_mudos" -eq 5 ] && avisar_arb "[vigia] I cannot read the sessions' context for 5 minutes: the context handover alarms are OFF. The reason is in ${CP_VIGIA_LOG}."
  else
    ctx_mudos=0
  fi
  IFS='|' read -r -a CTXS <<< "$ct"
  for k in "${!SESSOES[@]}"; do
    nome=${SESSOES[$k]}
    c=${CTXS[$k]:--}
    [ "$c" = "-" ] && continue
    IFS='/' read -r pct lim usado total <<< "$c"
    if [ "$pct" -lt "$lim" ]; then CAVISO[$nome]=0; continue; fi
    # Past the ceiling the session keeps working until the arbiter decides; with no decision the
    # alarm comes back every 10 more points instead of going quiet for good.
    ult=${CAVISO[$nome]:-0}
    [ "$ult" -gt 0 ] && [ "$pct" -lt $(( ult + 10 )) ] && continue
    ainda=""; [ "$ult" -gt 0 ] && ainda=" STILL past it, no swap since the alarm at ${ult}%."
    if [ "$k" -eq "$ULT" ]; then
      msg="[vigia] YOUR context is at ${pct}% of your window (${usado}/${total}); your row's ceiling is ${lim}%.${ainda} Decide by cost (arbitro-vigia.md, \"Rotation\"): finish the act past the ceiling, or run your succession at the nearest clean point (arbitro-encerramento.md, \"Arbiter succession\"). Record the decision with its numbers: orq log --task <N> \"…\"."
    else
      hangar-send --tmux "$nome" "[vigia] Your context is at ${pct}% of your window (${usado}/${total}); your role's ceiling is ${lim}%.${ainda} Tell the arbiter what is left and keep working until the arbiter decides: orq notify '[decisao] ceiling: ctx ${pct}%, left: <actions, screenshots, report>'." >/dev/null 2>&1
      msg="[vigia] ${nome} is at ${pct}% of its window (${usado}/${total}; its row's ceiling is ${lim}%).${ainda} I asked it to tell you what is left. Decide by cost (arbitro-vigia.md, \"Rotation\"): little left → it finishes past the ceiling; much left → swap at the nearest clean point. Record the decision with its numbers: orq log --task <N> \"…\"."
    fi
    echo "$msg"
    deliver_alarm "context:$nome" "$msg" "context alarm for $nome" && CAVISO[$nome]=$pct
  done

  # Stalled JOURNAL: the arbiter's journal is the retrospective's net; >60min without a write
  # with the group active is the arbiter working without a trail. Re-warns hourly.
  if [ -n "$DIARIO" ] && [ -f "$DIARIO" ]; then
    # eventos.jsonl is the journal's sibling in the same directory, and stalled during work is
    # the SAME failure — so the check looks at the OLDER of the two, and names the stalled one.
    parado=$DIARIO
    mtime=$(stat -c %Y "$DIARIO" 2>/dev/null || echo 0)
    eventos="$(dirname "$DIARIO")/eventos.jsonl"
    if [ -f "$eventos" ]; then
      mtime_ev=$(stat -c %Y "$eventos" 2>/dev/null || echo 0)
      if [ "$mtime_ev" -lt "$mtime" ]; then parado=$eventos; mtime=$mtime_ev; fi
    fi
    idade=$(( $(date +%s) - mtime ))
    # Com todos os responsáveis em espera, nenhum evento é devido antes do prazo.
    if [ "$idade" -ge 3600 ] && [ "$diario_avisado" -lt "$(( idade / 3600 ))" ] && [ "$(coverage)" != all ]; then
      if deliver_alarm trail "[vigia] The trail ($parado) has gone $(( idade / 60 ))min without a write, with the group active. The journal and eventos.jsonl are written AT the event — if reports/merges happened in this window, they are outside the trail." "trail alarm"; then
        diario_avisado=$(( idade / 3600 ))
        echo "[vigia] trail stalled for $(( idade / 60 ))min ($parado)"
      fi
    fi
    [ "$idade" -lt 3600 ] && diario_avisado=0
  fi

  # A STUCK session in the pair warns immediately, without waiting for all three to stop: the
  # arbiter holds the ball precisely because he thinks the other one is working. It was the
  # real case — 1h17 of stalled queue with everyone thinking the Task moved.
  case "$par_estados" in
    *stuck*)
      if [ "$avisou_travado" != "$par_estados" ]; then
        msg="[vigia] STUCK session: $resumo. It says 'working' but has produced no event for over 10 minutes — the classic case is a picker/AskUserQuestion blocking the firing turn. Look at its screen (pane or transcript) and unblock it (POST /api/sessions/<name>/select with {\"option\": N})."
        echo "$msg"
        deliver_alarm stuck "$msg" "stuck alarm" && avisou_travado="$par_estados"
      fi
      ;;
  esac

  # A blown quota in the pair waits neither for all three to stop nor for the minutes limit: the
  # arbiter must switch the session's account, and every waiting minute is a stalled queue
  # minute.
  case "$par_estados" in
    *noquota*)
      if [ "$avisou_cota" != "$par_estados" ]; then
        msg="[vigia] Account out of quota: $resumo. The session will not come back on its own — open the substitute on an account ALLOWED by the contract and send the same kick-off, with the open Task."
        echo "$msg"
        deliver_alarm quota "$msg" "quota alarm" && avisou_cota="$par_estados"
      fi
      ;;
  esac

  if [ "$quieto" -eq 1 ]; then parados=$((parados+1)); else parados=0; fi

  if [ "$parados" -ge "$LIMITE" ]; then
    case "$(coverage)" in all|owners) parados=0 ;; esac   # aguardam um prazo registrado
  fi
  if [ "$parados" -ge "$LIMITE" ]; then
    msg="[vigia] Nobody has had the ball for ${LIMITE} min: $resumo (minute $i). If you fell (an API error), this is what brings you back. Check whether someone delivered while you were out — a report stuck in the queue and a stalled verdict are the two ways the pipeline locks up with nobody noticing."
    echo "$msg"
    deliver_alarm nobody "$msg" "nobody-has-the-ball alarm" && parados=0
  fi
done
echo "1440min over; last state: ${resumo:-}"
