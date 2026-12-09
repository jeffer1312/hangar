"""Servidor sintético para conferir a janela flutuante dos plugins externos (`ui.float.v1`) no nativo isolado.

Não abre agentes nem lê configuração real. O estado da janela troca por /control/<estado>: one, many, absent,
restarting, fixing, resolved, news, clear e reset. Os cliques do app chegam em /api/ext-floats/* e ficam em
/control/log; "Agora não" recolhe o alerta para a marca, e a marca o reabre, como faz o servidor. No aviso de PPC
parado, "Corrigir com o agente" só marca a sessão de ajuda como aberta.
Use EXT_FLOAT_PROOF_PORT para repetir a prova na mesma porta e o token sintético TOKEN no cliente.
"""

import json
import os
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse

TOKEN = "ext-float-fixture"
CHANGED = threading.Condition()
STATE = {"version": 0, "scene": "one", "dismissed": False, "news_gone": False, "helped": False}
LOG = []
STARTED = time.time()

ACTIONS = [
    {"id": "fix", "label": "Corrigir com o agente", "variant": "primary"},
    {"id": "panel", "label": "Abrir painel", "variant": "ghost"},
]


def alert(**spec):
    base = {"plugin": "ppc", "id": "health", "kind": "alert", "label": "PPC", "dismissible": True, "busy": False,
            "items": [], "actions": [], "updated_at": STARTED, "dismissed": STATE["dismissed"]}
    return {**base, **spec}


def board():
    scene = STATE["scene"]
    floats, absent = [], []
    if scene == "one":
        floats.append(alert(severity="warn", title="O PPC precisa de atenção", meta="v0.41.2",
                            items=[{"title": "O Jira não responde", "detail": "O token venceu há 2 dias; as PMs não atualizam.", "severity": "warn"}],
                            actions=ACTIONS))
    elif scene == "many":
        floats.append(alert(severity="err", title="2 problemas no PPC", meta="v0.41.2", actions=ACTIONS, items=[
            {"title": "Playwright não instalou", "detail": "npm saiu com erro (código 1) ao baixar os navegadores.", "severity": "err"},
            {"title": "O Jira não responde", "detail": "O token venceu há 2 dias; as PMs não atualizam.", "severity": "warn"}]))
    elif scene in ("absent", "restarting"):
        absent.append({"plugin": "ppc", "label": "PPC", "title": "O PPC parou", "since": time.time() - 240,
                       "detail": "Os avisos do plugin não chegam enquanto ele estiver parado.", "restart": True,
                       "restart_label": "Reiniciar PPC", "restarting": scene == "restarting", "restart_error": None,
                       "help_session": "ppc-ajuda" if STATE["helped"] else None})
    elif scene == "fixing":
        floats.append(alert(severity="warn", title="Corrigindo com o agente", busy=True, dismissible=False,
                            body="A sessão pmedico-ajuda está tratando o token do Jira.",
                            actions=[{"id": "go", "label": "Ir para a sessão", "variant": "primary"}]))
    elif scene == "resolved":
        floats.append(alert(severity="ok", title="Tudo certo de novo", body="O Jira voltou a responder.", dismissible=True))
    if scene in ("news", "one") and not STATE["news_gone"]:
        floats.append({"plugin": "ppc", "id": "news-0.42", "kind": "news", "severity": "info", "label": "PPC",
                       "title": "Painel de PMs com filtro por versão",
                       "body": "Filtre as PMs da sprint pela versão de entrega, direto no painel.",
                       "items": [], "actions": [{"id": "open", "label": "Ver no PPC", "variant": "primary"}],
                       "dismissible": True, "busy": False, "dismissed": False, "updated_at": STARTED})
    return {"floats": floats, "absent": absent}


def sessions():
    return [{"name": "ext-float-proof", "cwd": "/synthetic/ext-float", "jsonl": "/synthetic/ext-float.jsonl",
             "provider": "claude", "tracked": True, "headless": True, "state": "idle"}]


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format, *args):
        pass

    def send_json(self, body, status=200):
        raw = json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def frame(self, event, body):
        self.wfile.write(f"event: {event}\ndata: {json.dumps(body, ensure_ascii=False)}\n\n".encode())
        self.wfile.flush()

    def stream(self, listing):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        seen = -1
        try:
            while True:
                with CHANGED:
                    CHANGED.wait_for(lambda: STATE["version"] != seen, timeout=1)
                    if STATE["version"] != seen:
                        seen = STATE["version"]
                        frames = [("sessions", sessions()), ("floats", board())] if listing else [("state", {"state": "idle"})]
                    else:
                        frames = [("ping", {})]
                for event, body in frames:
                    self.frame(event, body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_GET(self):
        path = urlparse(self.path).path
        if path.startswith("/control/"):
            action = path.rsplit("/", 1)[-1]
            with CHANGED:
                if action == "reset":
                    STATE.update(scene="one", dismissed=False, news_gone=False, helped=False)
                elif action != "log":
                    STATE.update(scene=action, dismissed=False)
                if action != "log":
                    STATE["version"] += 1
                    CHANGED.notify_all()
                self.send_json(LOG if action == "log" else STATE)
            return
        if self.headers.get("Authorization") != f"Bearer {TOKEN}":
            self.send_json({"detail": "unauthorized"}, 401)
        elif path == "/api/config":
            self.send_json({"campos": {"dictation_organization_mode": {"valor": "none"},
                                      "notify_finished": {"valor": False}, "finish_min_seconds": {"valor": 0},
                                      "shortcuts": {"valor": "[]"}}})
        elif path == "/api/push/settings":
            self.send_json({"muted": [], "quiet_hours": None})
        elif path == "/api/sessions":
            self.send_json(sessions())
        elif path.endswith("/events"):
            self.stream(path == "/api/sessions/events")
        elif path.endswith("/history"):
            self.send_json([{"kind": "assistant_msg", "id": "proof-intro", "text": "Conversa de exemplo para a prova da janela flutuante."}])
        else:
            self.send_json({"detail": "not found"}, 404)

    def do_POST(self):
        path = urlparse(self.path).path
        try:
            length = int(self.headers.get("Content-Length", "0"))
            body = json.loads(self.rfile.read(max(length, 0)) or b"{}")
        except (ValueError, UnicodeDecodeError):
            self.send_json({"detail": "Corpo JSON ou Content-Length inválido."}, 400)
            return
        if self.headers.get("Authorization") != f"Bearer {TOKEN}":
            self.send_json({"detail": "unauthorized"}, 401)
            return
        with CHANGED:
            LOG.append({"path": path, "body": body})
            op = path.rsplit("/", 1)[-1] if path.startswith("/api/ext-floats/") else None
            if op == "dismiss" and body.get("id") == "news-0.42":
                STATE["news_gone"] = True
            elif op == "dismiss" and STATE["scene"] == "resolved":
                STATE["scene"] = "clear"
            elif op == "dismiss":
                STATE["dismissed"] = True
            elif op == "reopen":
                STATE["dismissed"] = False
            elif op == "help":
                STATE["helped"] = True
            elif op == "restart":
                STATE["scene"] = "restarting"
            elif op == "action" and body.get("action") == "fix":
                STATE["scene"] = "fixing"
            elif op == "action" and body.get("action") == "open":
                STATE["news_gone"] = True
            elif op != "action":
                self.send_json({"detail": "Ação inesperada na prova."}, 400)
                return
            STATE["version"] += 1
            CHANGED.notify_all()
        self.send_json({"ok": True})


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", int(os.environ.get("EXT_FLOAT_PROOF_PORT", "0"))), Handler)
    print(json.dumps({"url": f"http://127.0.0.1:{server.server_port}"}), flush=True)
    try:
        server.serve_forever()
    finally:
        server.server_close()
