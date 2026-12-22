#!/usr/bin/env python3
"""Fixture SINTÉTICA da caixa de nova conversa da Central, para a galeria do nativo. Nenhuma pasta, conta ou sessão daqui
existe de verdade; nada sai deste processo e nenhuma escrita é aceita.

App com XDG_CONFIG_HOME=--dir/config. `--look <pasta>` copia a aparência de outra configuração do app (tema e fundo).
"""
import argparse
import json
import os
import secrets
import shutil
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

NOW = time.time()
FOLDERS = ["loja-web", "api-frete", "site"]
ACCOUNTS = [("Pessoal", 36), ("Trabalho", 88), ("Reserva", 100)]
SESSIONS = [{"name": f"conversa-{name}", "cwd": f"/fixture/{name}", "jsonl": f"/fixture/{name}.jsonl", "provider": "claude",
             "headless": True, "tracked": True, "state": "idle", "last_activity": NOW - 60 * (n + 1)} for n, name in enumerate(FOLDERS)]
# A branch da pasta é a mesma que o estado `taken` pede para a cópia nova.
CHECKOUT = {"current": "fix/frete", "branches": ["fix/frete", "develop", "main"], "remotes": [], "dirty": False, "elsewhere": {},
            "worktree_parent": "/fixture/copias/loja-web"}
CONFIG = {"jev_api_key": "", "jev_padrao": False, "notify_finished": False, "notify_dead": False, "finish_min_seconds": 45}

BODIES = {
    "/api/sessions": SESSIONS,
    "/api/client-api": {"api": 10_000},
    "/api/peers": [],
    "/api/archive-por-cwd": [],
    "/api/fs/roots": [{"name": name, "path": f"/fixture/{name}"} for name in FOLDERS],
    "/api/fs/scan": {"entries": [], "error": None},
    "/api/fs/branches": CHECKOUT,
    "/api/worktrees": {"repos": []},
    "/api/claude-configs": [{"path": f"/fixture/.claude-{label}", "label": label, "active": n == 0} for n, (label, _) in enumerate(ACCOUNTS)],
    "/api/cotas": [{"id": f"claude:/fixture/.claude-{label}", "estado": "lida", "janelas": [
        {"rotulo": "5h", "pct": pct * 0.6 if pct < 100 else 100, "reset_ts": NOW + 7200}, {"rotulo": "7d", "pct": pct, "reset_ts": NOW + 3 * 86400}]}
        for label, pct in ACCOUNTS],
    "/api/model-options": {"kind": "claude", "engine": None, "reduced": False, "models": [
        {"id": key, "name": name, "desc": "", "active": key == "default"}
        for key, name in (("default", "Default"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku"))]},
    "/api/providers": {p: {"disponivel": p in ("claude", "codex"), "motivo": None if p in ("claude", "codex") else "nao_encontrado"}
                       for p in ("claude", "codex", "pi", "kimi", "omp", "antigravity")},
    "/api/engines": {"motores": {}, "arquivo_corrompido": False, "arquivo_caminho": "/fixture/engines.json"},
    "/api/push/settings": {"muted": [], "quiet_hours": None},
    "/api/config": {"campos": {key: {"valor": value, "definido": bool(value), "origem": "env"} for key, value in CONFIG.items()},
                    "somente_leitura": {"server_id": "fixture", "terminal_origem_ok": True, "versao": "fixture"}, "variaveis_env": []},
}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def respond(self, body, status=200):
        with self.server.log.open("a") as out:
            out.write(json.dumps({"method": self.command, "path": self.path, "status": status}) + "\n")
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
        url = urlsplit(self.path)
        if self.headers.get("Authorization") != f"Bearer {self.server.token}":
            return self.respond({"detail": "Not authenticated"}, 401)
        if url.path == "/api/sessions/events":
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
        if url.path == "/api/fs/scan" and not parse_qs(url.query).get("root", [""])[0].startswith("/fixture/"):
            return self.respond({"detail": "root not allowed"}, 403)
        if url.path in BODIES:
            return self.respond(BODIES[url.path])
        self.respond({"detail": "Not Found"}, 404)

    def do_POST(self):
        self.respond({"detail": "Method Not Allowed"}, 405)

    do_PUT = do_PATCH = do_DELETE = do_POST


def appearance(look, config):
    """A aparência da captura: a do kit ou a de `look`, sempre com a Central ligada e só os cartões que a fixture responde."""
    chosen = {"theme": "dark", "language": "pt", "before_themes": False, "new_look_asked": True}
    if look:
        chosen = json.loads((look / "appearance.json").read_text())
        for name in ("background-image", "background-name"):
            if (look / name).is_file():
                shutil.copy(look / name, config / name)
        if (look / "themes").is_dir():
            shutil.copytree(look / "themes", config / "themes", dirs_exist_ok=True)
    widgets = ("machine", "attention_inbox", "usage", "usage_breakdown", "git_worktrees", "docker_ports", "ci_pipelines", "fleet", "scheduled",
               "github_trending", "github_activity", "gitlab_activity", "kubernetes")
    return {**chosen, "central_beta": True, "central_widgets": {"quotas": True, **{name: False for name in widgets}}}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, required=True)
    parser.add_argument("--look", type=Path)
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
    (config / "appearance.json").write_text(json.dumps(appearance(args.look, config)))
    print(json.dumps({"pid": os.getpid(), "address": address, "config": str(config.parent), "log": str(server.log)}), flush=True)
    server.serve_forever()
