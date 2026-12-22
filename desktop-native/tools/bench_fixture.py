#!/usr/bin/env python3
"""Fixture SINTÉTICA da página Bancada de agentes, para a galeria do nativo. Nenhuma conta, tarefa, sessão ou modelo
daqui existe de verdade; nada sai deste processo.

Uma configuração por cenário, cada uma com o próprio token: --dir/{parada,andando,pausada}/config.

- parada: sem comparação em andamento; a lista, os resultados, as tarefas e a Nova comparação.
- andando: uma comparação na metade, com um agente trabalhando e a conversa dele.
- pausada: a mesma, com um agente que não conseguiu iniciar.

Trocar um agente, gravar o rascunho e pedir a estimativa respondem de verdade, só na memória deste processo.
"""
import argparse
import json
import os
import secrets
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit

NOW = time.time()
SUITE = "/exemplo/bancada/loja"
CASES = [
    ("LOJA-1", "Somar o frete no total do pedido", "back"),
    ("LOJA-2", "Recusar cupom vencido", "back"),
    ("LOJA-3", "Guardar o histórico de preços", "back"),
    ("LOJA-4", "Mostrar o estoque na vitrine", "front"),
    ("LOJA-5", "Filtro de categorias no catálogo", "front"),
    ("LOJA-6", "Botão de favoritar produto", "front"),
]
ACCOUNTS = {"/exemplo/contas/trabalho": "trabalho", "/exemplo/contas/pessoal": "pessoal"}
WORK, HOME = ACCOUNTS
MODELS = {
    "claude": [("claude-opus-5-6", "Opus 5.6"), ("claude-sonnet-5-6", "Sonnet 5.6"), ("claude-haiku-5-5", "Haiku 5.5"), ("claude-opus-5-5", "Opus 5.5")],
    "codex": [("gpt-6.2-sol", "GPT-6.2-Sol"), ("gpt-6.2-luna", "GPT-6.2-Luna")],
    "antigravity": [("gemini-4-pro", "Gemini 4 Pro")],
}
EFFORTS = ["low", "medium", "high", "xhigh", "max"]


def competitor(cid, name, harness, model, effort, account=None):
    return {"id": cid, "name": name, "harness": harness, "model": model, "effort": effort, "account": account, "engine": None,
            "envs": ["clean", "user_no_memory", "user"], "ran_suite": True, "ran": True}


ROSTER = [
    competitor("opus", "Claude Code · Opus 5.6", "claude", "claude-opus-5-6", "high", WORK),
    competitor("sol", "Codex · GPT-6.2-Sol", "codex", "gpt-6.2-sol", "high"),
    competitor("sonnet", "Claude Code · Sonnet 5.6", "claude", "claude-sonnet-5-6", "medium", HOME),
]
GRADES = {
    "opus": [100, 75, 50, 100, 75, 100],
    "sol": [100, 100, 25, 50, 25, 75],
    "sonnet": [75, 100, 25, 100, 50, 50],
}
COSTS = {"opus": 0.62, "sol": 0.41, "sonnet": 0.22}
TIMES = {"opus": 310, "sol": 265, "sonnet": 190}


def mean(values):
    return round(sum(values) / len(values), 1) if values else None


def verdict(a, b, picked):
    pairs = [(GRADES[a][i], GRADES[b][i]) for i in picked]
    if not pairs:
        return {"kind": "none"}
    diffs = [x - y for x, y in pairs]
    diff = sum(diffs) / len(diffs)
    spread = (sum((d - diff) ** 2 for d in diffs) / max(1, len(diffs) - 1)) ** 0.5
    margin = 1.96 * spread / len(diffs) ** 0.5
    differ = sum(1 for d in diffs if d)
    if diff < 0:
        a, b, diff = b, a, -diff
    n = len(picked)
    return {"kind": "exact" if not differ else "win" if diff > margin else "tie", "a": a, "b": b,
            "mean_a": mean([GRADES[a][i] for i in picked]), "mean_b": mean([GRADES[b][i] for i in picked]),
            "diff": round(diff, 1), "margin": round(margin, 1), "n_paired": n, "differ": differ,
            "graded_a": n, "total_a": n, "graded_b": n, "total_b": n,
            "cost_a": COSTS[a] * n, "cost_b": COSTS[b] * n, "time_a": TIMES[a], "time_b": TIMES[b],
            "repeat_cost_usd": round(2 * differ * (COSTS[a] + COSTS[b]), 2)}


def summary(run_id, age, agents, state="done", done=None, running=(), paused=(), estimate=None, suite="loja de exemplo"):
    known = {c["id"]: c for c in ROSTER}
    total = len(CASES) * len(agents)
    done = total if done is None else done
    return {"run_id": run_id, "created_ts": NOW - age, "suite_name": suite, "suite_path": SUITE, "state": state, "total": total,
            "done": done, "failed": 0, "running": list(running), "cost_usd": round(sum(COSTS[a] for a in agents) * done / len(agents), 2),
            "estimate_usd": estimate, "competitors": [{k: known[a][k] for k in ("id", "name", "harness", "effort")} | {"mean_pct": mean(GRADES[a])} for a in agents],
            "cases": [c[0] for c in CASES], "env": "clean", "error": None, "max_usd": 20.0, "capped": False, "paused": list(paused),
            "dropped": [], "verdict": verdict(agents[0], agents[1], range(6)) if state == "done" else None}


DONE = [
    summary("exemplo-3", 3 * 3600, ["opus", "sol"]),
    summary("exemplo-2", 28 * 3600, ["opus", "sonnet"]),
    summary("exemplo-1", 76 * 3600, ["sol", "sonnet", "opus"]),
]
RUNNING = [{"exec_id": "LOJA-3__opus", "case": "LOJA-3", "competitor": "opus", "since_ts": NOW - 95, "session": "bench-exemplo-opus"}]
PAUSED = [{"competitor": "sol", "reason": "a conta não tem login neste computador", "since_ts": NOW - 240}]


def active(scenario):
    if scenario == "andando":
        both = RUNNING + [{"exec_id": "LOJA-3__sol", "case": "LOJA-3", "competitor": "sol", "since_ts": NOW - 60, "session": "bench-exemplo-sol"}]
        return summary("exemplo-4", 900, ["opus", "sol"], "running", 4, both, estimate=6.2)
    if scenario == "pausada":
        return summary("exemplo-4", 900, ["opus", "sol"], "running", 2, RUNNING, PAUSED, estimate=6.2)
    return None


def detail(run):
    agents = [c["id"] for c in run["competitors"]]
    busy = {r["exec_id"]: r for r in run["running"]}
    stuck = {p["competitor"] for p in run["paused"]}
    execs = []
    for ix, (case, _, _) in enumerate(CASES):
        for agent in agents:
            eid = f"{case}__{agent}"
            ready = run["state"] == "done" or (ix < 2 and agent not in stuck)
            grade = GRADES[agent][ix] if ready else None
            execs.append({"exec_id": eid, "case": case, "competitor": agent, "state": "done" if ready else "running" if eid in busy else "queue",
                          "pct": grade, "ok": round(grade / 25) if ready else None, "total": 4 if ready else None, "regressions": 0,
                          "cost_usd": COSTS[agent] if ready else None, "agent_s": TIMES[agent] if ready else None,
                          "tokens": 184000 if ready else None, "leak": False, "since_ts": busy.get(eid, {}).get("since_ts")})
    cut = {"all": range(6), "back": range(3), "front": range(3, 6)}
    return {"summary": run, "execs": execs,
            "report": {"quota": {"accounts": [{"label": "trabalho", "competitors": ["opus"], "start": {"pct": 22.0}, "end": {"pct": 31.0}}]},
                       "suspect_tests": [{"case": "LOJA-3", "tests": ["loja.precos::guarda_a_data"]}] if run["state"] == "done" else []},
            "verdict": {k: verdict(agents[0], agents[1], v) for k, v in cut.items()} if run["state"] == "done" else {},
            "cases": [{"case": c, "title": t, "repo": "loja", "category": k} for c, t, k in CASES], "holdout": None}


def exec_detail(run, exec_id):
    row = next(e for e in detail(run)["execs"] if e["exec_id"] == exec_id)
    names = ["loja.total::mantem_o_desconto", "loja.total::aceita_pedido_vazio", "loja.precos::guarda_a_data"]
    diff = ("--- a/src/total.ts\n+++ b/src/total.ts\n@@ -4,3 +4,4 @@\n export function total(pedido) {\n-  return soma(pedido.itens)\n"
            "+  const itens = soma(pedido.itens)\n+  return itens + (pedido.frete ?? 0)\n }\n")
    return {"failed": names[:(row["total"] or 0) - (row["ok"] or 0)], "files": ["src/total.ts", "tests/total.test.ts"], "diff": diff,
            "reply": "O total agora soma o frete, e a tela mostra as duas linhas.", "turns": 14, "tokens": row["tokens"],
            "cost_usd": row["cost_usd"], "agent_s": row["agent_s"], "status": row["state"]}


def suite_cases():
    run = DONE[0]
    agents = [c["id"] for c in run["competitors"]]
    return {"suite": {"path": SUITE, "name": "loja de exemplo"}, "repos": ["loja"], "clones": {"loja": "/exemplo/projetos/loja"},
            "run": {"run_id": run["run_id"], "created_ts": run["created_ts"]}, "competitors": run["competitors"],
            "cases": [{"id": c, "title": t, "repo": "loja", "category": k, "new_tests": 4, "state": "approved",
                       "scores": {a: GRADES[a][ix] for a in agents}, "hidden": False} for ix, (c, t, k) in enumerate(CASES)],
            "review": [{"case": "LOJA-3", "test": "loja.precos::guarda_a_data", "title": CASES[2][1], "repo": "loja", "category": "back",
                        "failed_by": [c["name"] for c in run["competitors"]], "run_id": run["run_id"]}], "generator": []}


def estimate(body):
    known = {c["id"]: c for c in ROSTER}
    cut = body.get("category")
    cases = [c for c in CASES if (not cut or c[2] == cut) and (not body.get("cases") or c[0] in body["cases"])]
    n = len(cases) * body.get("repeat", 1)
    rows = [{"id": a, "name": known[a]["name"], "usd": round(COSTS.get(a, 0) * n, 2), "unestimated": 0 if a in COSTS else n,
             "agent_s": TIMES.get(a, 0) * n, "time_unestimated": 0 if a in TIMES else n, "account": known[a]["account"]} for a in body["competitors"]]
    total = round(sum(r["usd"] for r in rows), 2)
    accounts = []
    for path, now in ((WORK, 31.0), (HOME, 12.0)):
        who = [a for a in body["competitors"] if known[a]["account"] == path]
        if who:
            accounts.append({"account": path, "label": ACCOUNTS[path], "provider": "claude", "default": path == WORK, "competitors": who,
                             "pct_now": now, "pct_after": now + 1.5 * n, "reset_ts": NOW + 3 * 86400})
    return {"cases": len(cases), "executions": n * len(rows), "parallel": body.get("parallel", 1), "holdout_cases": None, "total_usd": total,
            "unestimated": sum(r["unestimated"] for r in rows), "max_usd": max(5.0, round(total * 1.5)), "competitors": rows, "accounts": accounts,
            "time_s": max((r["agent_s"] for r in rows), default=0), "time_unestimated": 0, "quota_error": None}


def variant(body):
    keys = ("harness", "model", "effort", "account")
    found = next((c for c in ROSTER if all(c[k] == body.get(k) for k in keys)), None)
    if found:
        return {"id": found["id"], "name": found["name"], "created": False}
    label = dict(HARNESS_NAMES)[body["harness"]]
    made = competitor(f"novo-{len(ROSTER)}", f"{label} · {body.get('model_label') or body['model']}", *(body.get(k) for k in keys))
    ROSTER.append(made | {"ran": False, "ran_suite": False})
    return {"id": made["id"], "name": made["name"], "created": True}


HARNESS_NAMES = [("claude", "Claude Code"), ("codex", "Codex"), ("antigravity", "Antigravity")]
HISTORY = [
    {"kind": "user_msg", "id": "u1", "text": "# Guardar o histórico de preços\n\nQuando o preço de um produto mudar, guarde o valor antigo com a data."},
    {"kind": "assistant_msg", "id": "a1", "text": "Vou começar por onde o preço é gravado hoje."},
    {"kind": "tool_use", "id": "t1", "tool_use_id": "toolu_1", "tool_name": "Read", "tool_input": {"file_path": "/exemplo/copia/loja/src/precos.ts"}},
    {"kind": "tool_result", "id": "r1", "tool_use_id": "toolu_1", "text": "export function trocarPreco(produto, valor) {}"},
    {"kind": "tool_use", "id": "t2", "tool_use_id": "toolu_2", "tool_name": "Grep", "tool_input": {"pattern": "trocarPreco"}},
    {"kind": "tool_result", "id": "r2", "tool_use_id": "toolu_2", "text": "src/precos.ts\nsrc/painel.ts"},
    {"kind": "assistant_msg", "id": "a2", "text": "Achei onde o preço é gravado. Vou guardar o valor antigo com a data antes de trocar."},
    {"kind": "tool_use", "id": "t3", "tool_use_id": "toolu_3", "tool_name": "Edit", "tool_input": {"file_path": "/exemplo/copia/loja/src/precos.ts", "old_string": "produto.preco = valor", "new_string": "historico.push({ valor: produto.preco, em: agora })\nproduto.preco = valor"}},
]


def session(name, reply):
    return {"name": name, "cwd": "/exemplo/copia/loja", "jsonl": f"/exemplo/{name}.jsonl", "provider": "claude", "headless": True, "state": "working",
            "tracked": True, "last_activity": NOW - 4, "bench_env": "clean", "last_reply": reply}


def sessions(scenario):
    mine = [{"name": "ajustes-da-loja", "cwd": "/exemplo/projetos/loja", "jsonl": "/exemplo/viva.jsonl", "provider": "claude", "headless": True,
             "state": "idle", "tracked": True, "last_activity": NOW - 120}]
    if scenario == "parada":
        return mine
    bench = [session("bench-exemplo-opus", "Achei onde o preço é gravado. Vou guardar o valor antigo com a data antes de trocar.")]
    if scenario == "andando":
        bench.append(session("bench-exemplo-sol", "Os testes de preço passaram; falta o caso do produto sem preço anterior."))
    return mine + bench


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def respond(self, body, status=200):
        raw = json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        try:
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def body(self):
        return json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")

    def scenario(self):
        return self.server.tokens.get((self.headers.get("Authorization") or "").removeprefix("Bearer "))

    def do_GET(self):
        route, scenario = unquote(urlsplit(self.path).path), self.scenario()
        if scenario is None:
            return self.respond({"detail": "Not authenticated"}, 401)
        live = active(scenario)
        if route.endswith("/events"):
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            try:
                while True:
                    self.wfile.write(f"event: sessions\ndata: {json.dumps(sessions(scenario))}\n\n".encode())
                    self.wfile.flush()
                    time.sleep(2)
            except (BrokenPipeError, ConnectionResetError):
                return
        if route.startswith("/api/bench/runs/"):
            run = next((r for r in [live, *DONE] if r and r["run_id"] == route.split("/")[4]), None)
            if run and "/execs/" in route:
                return self.respond(exec_detail(run, route.rsplit("/", 1)[1]))
            return self.respond(detail(run)) if run else self.respond({"detail": {"code": "bench_run_not_found", "msg": "", "params": {}}}, 404)
        if route.endswith("/history"):
            return self.respond(HISTORY)
        if route == "/api/model-options":
            provider = dict(p.split("=", 1) for p in urlsplit(self.path).query.split("&"))["provider"]
            return self.respond({"models": [{"id": i, "name": n, "efforts": EFFORTS if provider == "claude" else EFFORTS[:4]} for i, n in MODELS[provider]]})
        fixed = {
            "/api/sessions": sessions(scenario),
            "/api/config": {"campos": {"notify_finished": {"valor": False}, "finish_min_seconds": {"valor": 60}}, "somente_leitura": {}, "variaveis_env": []},
            "/api/push/settings": {"muted": [], "quiet_hours": None},
            # API alta o bastante para o app não avisar servidor desatualizado.
            "/api/client-api": {"api": 10_000},
            "/api/bench/overview": {"active": live, "interrupted": None, "runs": DONE, "available": True,
                                    "suites": [{"path": SUITE, "name": "loja de exemplo", "cases": 6, "front": 3, "back": 3}]},
            "/api/bench/draft": self.server.draft,
            "/api/bench/competitors": {"file": "/exemplo/competitors.toml", "competitors": ROSTER, "error": None},
            "/api/bench/suites/cases": suite_cases(),
            "/api/bench/suites/case": {"id": "LOJA-1", "state": "approved", "prompt": "# Somar o frete no total do pedido\n\nO total mostrado no carrinho ignora o frete. Some o frete ao total e mostre as duas linhas.",
                                       "interface": None, "hidden": [{"path": "tests/total.test.ts", "text": "test('soma o frete', () => {\n  expect(total(pedido)).toBe(120)\n})\n", "truncated": False}],
                                       "new": ["loja.total::soma_o_frete"], "passing": ["loja.total::sem_frete"]},
            "/api/bench/cases/check": None,
            "/api/claude-configs": [{"path": p, "label": n, "active": p == WORK} for p, n in ACCOUNTS.items()],
            "/api/codex-contas": [{"id": "default", "name": "padrão", "is_default": True, "credential_id": "codex:exemplo"}],
            "/api/antigravity-contas": {"instalado": True, "contas": [{"id": "default", "pasta": "/exemplo/antigravity", "padrao": True, "credencial": "antigravity:/exemplo/antigravity"}]},
            "/api/cotas": [{"id": f"claude:{p}", "estado": "lida", "janelas": [{"rotulo": "7d", "pct": pct, "reset_ts": NOW + 3 * 86400}]}
                           for p, pct in ((WORK, 31.0), (HOME, 12.0))] + [{"id": "codex:exemplo", "estado": "lida", "janelas": [{"rotulo": "7d", "pct": 100.0, "reset_ts": NOW + 86400}]}],
        }
        if route in fixed:
            return self.respond(fixed[route])
        self.respond({"detail": "fixture: rota não configurada"}, 404)

    def do_PUT(self):
        if self.scenario() is None:
            return self.respond({"detail": "Not authenticated"}, 401)
        body = self.body()
        self.server.draft = self.server.draft | {k: body[k] for k in ("new_run", "case") if k in body} | {"revision": self.server.draft["revision"] + 1}
        self.respond(self.server.draft)

    def do_POST(self):
        if self.scenario() is None:
            return self.respond({"detail": "Not authenticated"}, 401)
        body = self.body()
        if self.path == "/api/bench/estimate":
            return self.respond(estimate(body))
        if self.path == "/api/bench/competitors/variant":
            return self.respond(variant(body))
        self.respond({"detail": "fixture: rota não configurada"}, 404)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, required=True)
    args = parser.parse_args()
    args.dir = args.dir.resolve()
    os.umask(0o077)
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.tokens = {secrets.token_hex(24): name for name in ("parada", "andando", "pausada")}
    server.draft = {"revision": 1, "request_id": "req-exemplo", "new_run": None, "case": None}
    address = f"http://127.0.0.1:{server.server_port}"
    for token, name in server.tokens.items():
        config = args.dir / name / "config" / "hangar-native"
        config.mkdir(parents=True, exist_ok=True)
        (config / "connection.json").write_text(json.dumps({"address": address, "token": token}))
        (config / "appearance.json").write_text(json.dumps({"theme": "dark", "language": "pt", "before_themes": False, "new_look_asked": True}))
        # Sem o tour e as dicas por cima da tela fotografada.
        (config / "tour.json").write_text(json.dumps({"tour": "done", "tips": ["tour-version:255"], "tips_off": {"on": True, "at": "2026-01-01T00:00:00+00:00"}}))
    print(json.dumps({"pid": os.getpid(), "address": address}), flush=True)
    server.serve_forever()
