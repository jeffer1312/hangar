#!/usr/bin/env python3
"""Fixture SINTÉTICA da página Custos com o limite semanal, para a galeria do nativo. Nenhuma conta, sessão ou projeto
daqui existe de verdade; nada sai deste processo.

- GET /api/costs/week: duas contas com a janela de 7 dias, cada uma com o início da semana, o uso e as quatro semanas
  anteriores até o mesmo ponto (a mais antiga sem a %, como antes de o histórico existir).
- GET /api/costs: relatório do período pedido; com period=renovacao&inicio=..&identidade=.., só aquela conta a partir
  do dia da renovação, ecoando os dois em `applied`.
- GET /api/uso: as áreas do mesmo recorte.
- GET /api/sessions (+ SSE): uma sessão viva, para o app conectar.

App com XDG_CONFIG_HOME=--dir/config.
"""
import argparse
import json
import os
import secrets
import time
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

TZ = timezone(timedelta(hours=-3))
NOW = time.time()
TODAY = datetime.fromtimestamp(NOW, TZ).date()
# Renovações fora da hora cheia, como as de verdade.
WORK_START = (datetime.fromtimestamp(NOW - 3.4 * 86400, TZ).replace(hour=21, minute=4, second=32, microsecond=0)).timestamp()
HOME_START = (datetime.fromtimestamp(NOW - 5.6 * 86400, TZ).replace(hour=9, minute=50, second=0, microsecond=0)).timestamp()
WORK, HOME = "anthropic:u-trabalho", "anthropic:u-pessoal"
LABELS = {WORK: "trabalho@exemplo", HOME: "pessoal@exemplo", "codex:fixture": "Codex · fixture"}
RATES = {
    "claude-opus-5": ("anthropic", 5, 25, 0.5, 6.25),
    "claude-sonnet-5": ("anthropic", 3, 15, 0.3, 3.75),
    "gpt-5.6-sol": ("openai", 2.5, 15, 0.25, 0),
}
PROJECTS = ["/fixture/hangar", "/fixture/site", "/fixture/api", "/fixture/scripts"]
AREAS = ["back", "front", "conversa", "testes", "docs"]


def build_combos():
    combos, n = [], 0
    for back in range(0, 30):
        day = TODAY - timedelta(days=back)
        for i, (provider, source, model) in enumerate([
            (WORK, "claude", "claude-opus-5"), (WORK, "claude", "claude-sonnet-5"),
            (HOME, "claude", "claude-opus-5"), ("codex:fixture", "codex", "gpt-5.6-sol"),
        ]):
            weight = ((back * 7 + i * 13) % 11 + 2) * (1.6 if provider == WORK else 1.0)
            for sub in (False, True):
                n += 1
                k = weight * (0.35 if sub else 1.0)
                combos.append({
                    "dia": day.isoformat(), "provider": provider, "source": source,
                    "project": PROJECTS[(back + i + sub) % len(PROJECTS)], "model": model, "subagente": sub,
                    "session_id": f"s{n}", "area": AREAS[(back + i * 2 + sub) % len(AREAS)],
                    "input": int(9_000 * k), "output": int(42_000 * k), "cache_write": int(310_000 * k),
                    "cache_read": int(4_800_000 * k),
                })
    return combos


COMBOS = build_combos()
FIELDS = ("input", "output", "cache_write", "cache_read")


def priced(c):
    _, i, o, r, w = RATES[c["model"]]
    cost = {"cost_input": c["input"] * i / 1e6, "cost_output": c["output"] * o / 1e6,
            "cost_cache_write": c["cache_write"] * w / 1e6, "cost_cache_read": c["cache_read"] * r / 1e6}
    cost["cost"] = sum(cost.values())
    return cost


def group(rows, key, label=lambda k: None):
    out = {}
    for c in rows:
        k = key(c)
        g = out.setdefault(k, {"key": k, "label": label(k), "sessions": set(), **{f: 0 for f in FIELDS},
                               "cost": 0, "cost_input": 0, "cost_output": 0, "cost_cache_write": 0, "cost_cache_read": 0,
                               "cache_write_1h": 0, "regravado": 0, "custo_regravado": 0})
        g["sessions"].add(c["session_id"])
        for f in FIELDS: g[f] += c[f]
        for f, v in priced(c).items(): g[f] += v
    for g in out.values(): g["sessions"] = len(g["sessions"])
    return sorted(out.values(), key=lambda g: -g["cost"])


def costs_report(rows, applied, usd_brl=5.2):
    totals = group(rows, lambda c: "totals")
    totals = totals[0] if totals else group([dict(COMBOS[0], **{f: 0 for f in FIELDS})], lambda c: "totals")[0]
    by_day = sorted(group(rows, lambda c: c["dia"]), key=lambda g: g["key"], reverse=True)
    combos = []
    for c in rows:
        p = priced(c)
        combos.append({k: c[k] for k in ("dia", "provider", "source", "project", "model", "subagente")} | {
            "sessions": 1, "session_ids": [json.dumps([c["source"], c["provider"], c["session_id"], c["subagente"]])],
            "custo_sem_cache": p["cost"] * 3.1, "equivalente_cobrado": c["input"] + c["output"],
            **{f: c[f] for f in FIELDS}, **p, "cache_write_1h": 0, "regravado": 0, "custo_regravado": 0})
    sessoes = [{"session_id": c["session_id"], "source": c["source"], "provider": c["provider"], "project": c["project"],
                "model": c["model"], "inicio": c["dia"], "fim": c["dia"], "subagentes": 1 if c["subagente"] else 0,
                **{f: c[f] for f in FIELDS}, **priced(c), "custo_regravado": 0} for c in rows if not c["subagente"]]
    return {
        "totals": totals, "by_day": by_day,
        "by_provider": group(rows, lambda c: c["provider"], LABELS.get),
        "by_source": group(rows, lambda c: c["source"]), "by_project": group(rows, lambda c: c["project"]),
        "by_model": group(rows, lambda c: c["model"]),
        "by_kind": [{"kind": f, "tokens": totals[f], "cost": totals[f"cost_{f}"]} for f in FIELDS],
        "rates": [{"model": m, "provider": p, "input": i, "output": o, "cache_read": r, "cache_write": w,
                   "origin": "models.dev", "cache_estimado": False} for m, (p, i, o, r, w) in RATES.items()],
        "sem_tarifa": [], "custo_sem_cache": totals["cost"] * 3.1, "equivalente_cobrado": totals["input"] + totals["output"],
        "anterior": None, "applied": applied, "usd_brl": usd_brl, "combos": combos, "sessoes": sessoes,
    }


def uso_report(rows, applied):
    areas = []
    for g in group(rows, lambda c: c["area"]):
        areas.append({"key": g["key"], "label": None, "plugin": "", "sessions": g["sessions"], "subagentes": 0,
                      "chamadas": g["sessions"] * 3, "pedidas": 0, "ctx_chars": 0, "ctx_tokens_est": 0,
                      **{f: g[f] for f in FIELDS}, "cost": g["cost"], "cost_input": 0, "cost_output": 0,
                      "cost_cache_write": 0, "cost_cache_read": 0, "ocupados_tokens_est": 0, "ocupados_eq_tokens_est": 0,
                      "respostas": 0})
    return {"by_area": areas, "by_area_dia": [], "applied": applied, "usd_brl": 5.2}


def cut(query):
    period = query.get("period", "7d")
    if period == "renovacao":
        start, identity = float(query["inicio"]), query["identidade"]
        day = datetime.fromtimestamp(start, TZ).date().isoformat()
        rows = [c for c in COMBOS if c["provider"] == identity and c["dia"] >= day]
        return rows, {"period": period, "inicio": start, "identidade": identity}
    days = {"1d": 1, "7d": 7, "30d": 30, "90d": 90}.get(period)
    first = (TODAY - timedelta(days=days - 1)).isoformat() if days else ""
    return [c for c in COMBOS if c["dia"] >= first], {"period": period}


def spent_between(identity, start, end=None):
    first = datetime.fromtimestamp(start, TZ).date().isoformat()
    last = datetime.fromtimestamp(end, TZ).date().isoformat() if end else "9999"
    rows = [c for c in COMBOS if c["provider"] == identity and first <= c["dia"] <= last]
    spent = {f: sum(c[f] for c in rows) for f in FIELDS}
    for f in FIELDS: spent[f"cost_{f}"] = sum(priced(c)[f"cost_{f}"] for c in rows)
    spent["unpriced"] = 0
    spent["sessions"] = len({c["session_id"] for c in rows if not c["subagente"]})
    spent["subagents"] = len({c["session_id"] for c in rows if c["subagente"]})
    return spent


def curve(start, end, pct):
    """Leituras a cada 6 h, crescendo até `pct` em `end` e seguindo no mesmo ritmo até o fim da janela."""
    step = 6 * 3600
    return [[start + i * step, round(pct * i * step / (end - start), 1)] for i in range(1, int(7 * 86400 / step) + 1)
            if pct * i * step / (end - start) <= 100]


def week():
    def account(identity, start, pct, past_pcts, limits):
        elapsed = NOW - start
        history = [p for p in curve(start, NOW, pct) if p[0] < NOW]
        weeks = []
        for k, past in enumerate(past_pcts, start=1):
            s = start - k * 7 * 86400
            weeks.append({"inicio_ts": s, "ate_ts": s + elapsed, "uso": spent_between(identity, s, s + elapsed),
                          "pct": past, "history": curve(s, s + elapsed, past) if past is not None else []})
        return {"id": identity, "label": LABELS[identity], "provedor": "anthropic", "pct": pct, "inicio_ts": start,
                "reset_ts": start + 7 * 86400, "lido_ts": NOW - 300, "uso": spent_between(identity, start), "history": history,
                "comparar": {"atual": spent_between(identity, start, NOW), "semanas": weeks},
                "limite": [{"inicio_ts": start, "ate_ts": NOW, "bateu_ts": None, "pct": pct, "uso": spent_between(identity, start, NOW)}]
                + [limit(identity, start - k * 7 * 86400, *hit) for k, hit in enumerate(limits, start=1)]}

    def limit(identity, s, days, final):
        """Semana renovada até bater 100% em `days` dias; sem `days`, a semana inteira chegando a `final`."""
        end = s + (days if days else 7) * 86400
        return {"inicio_ts": s, "ate_ts": end, "bateu_ts": end if days else None, "pct": 100.0 if days else final,
                "uso": spent_between(identity, s, end)}
    return {"contas": [account(WORK, WORK_START, 58.0, [44.0, 39.0, 41.0, None], [(4.2, None), (5.0, None), (None, 88.0), (None, None)]),
                       account(HOME, HOME_START, 81.0, [70.0, 66.0, None, None], [(3.1, None), (None, 95.0), (None, None), (None, None)])],
            "maquinas": [{"id": "fixture", "local": True, "estado": "ok"}], "comparar_fora": [], "usd_brl": 5.2}


SESSIONS = [{"name": "custos-fixture", "cwd": "/fixture/hangar", "jsonl": "/fixture/viva.jsonl", "provider": "claude",
             "headless": True, "state": "idle", "tracked": True, "last_activity": NOW - 120}]


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def respond(self, body, status=200):
        with self.server.log.open("a") as out:
            out.write(json.dumps({"time": time.time(), "method": self.command, "path": self.path, "status": status}) + "\n")
        raw = json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        try:
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_GET(self):
        parsed = urlsplit(self.path)
        route, query = parsed.path, {k: v[-1] for k, v in parse_qs(parsed.query).items()}
        if self.headers.get("Authorization") != f"Bearer {self.server.token}":
            return self.respond({"detail": "Not authenticated"}, 401)
        if route.endswith("/events"):
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            try:
                while True:
                    self.wfile.write(f"event: sessions\ndata: {json.dumps(SESSIONS)}\n\n".encode())
                    self.wfile.flush()
                    time.sleep(2)
            except (BrokenPipeError, ConnectionResetError):
                return
        if route == "/api/sessions": return self.respond(SESSIONS)
        if route == "/api/config":
            return self.respond({"campos": {"notify_finished": {"valor": False}, "finish_min_seconds": {"valor": 60}},
                                 "somente_leitura": {}, "variaveis_env": []})
        if route == "/api/push/settings": return self.respond({"muted": [], "quiet_hours": None})
        # API alta o bastante para o app não avisar servidor desatualizado.
        if route == "/api/client-api": return self.respond({"api": 10_000})
        if route == "/api/cotacao": return self.respond({"usd_brl": 5.2})
        if route == "/api/costs/week": return self.respond(week())
        if route == "/api/costs": return self.respond(costs_report(*cut(query)))
        if route == "/api/uso": return self.respond(uso_report(*cut(query)))
        self.respond({"detail": "fixture: rota não configurada"}, 404)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, required=True)
    args = parser.parse_args()
    args.dir = args.dir.resolve()
    os.umask(0o077)
    config = args.dir / "config" / "hangar-native"
    config.mkdir(parents=True, exist_ok=True)
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.token = secrets.token_hex(24)
    server.log = args.dir / f"fixture-{server.server_port}.log"
    address = f"http://127.0.0.1:{server.server_port}"
    (config / "connection.json").write_text(json.dumps({"address": address, "token": server.token}))
    (config / "appearance.json").write_text(json.dumps({"theme": "dark", "language": "pt", "before_themes": False, "new_look_asked": True}))
    print(json.dumps({"pid": os.getpid(), "address": address, "config": str(config.parent), "log": str(server.log)}), flush=True)
    server.serve_forever()
