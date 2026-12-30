#!/usr/bin/env python3
"""Fixture SINTÉTICA da lista de sessões e do editor das linhas, para a galeria do nativo. Nenhuma sessão, conta ou máquina
daqui existe de verdade; nada sai deste processo e nenhuma escrita é aceita, fora o Medir da cena `models-measuring`, que não
guarda nada.

`--look <pasta>` copia a aparência de outra configuração do app (tema e cores). Cada pasta `--dir/config-<nome>` é um XDG_CONFIG_HOME pronto; a senha dela diz ao servidor que cena mostrar. `live` anda
sozinha a partir da primeira conexão: uma sessão pergunta, é respondida, outra termina e chega uma nova.
"""
import argparse
import json
import os
import secrets
import shutil
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit

NOW = time.time()
GROUP = {"pair_gid": "grupo-loja", "pair_task": "ABC-12 telas novas da loja"}
MEMBERS = ["ABC-12-coordenadora", "ABC-12-site", "ABC-12-api"]
QUESTION = "Posso criar a tabela no banco de teste?"
MIX = {name: True for name in ("group_colors", "machine_remote_only", "group_rows_trim", "row_ask_fill", "collapsed_summary", "collapse_all", "current_tool")}
FULL = [["Line1", ["Number", "Name", "NoTerminal", "Badges", "Review", "Questions", "Spacer", {"Account": "DotAndName"}, {"Time": "Short"}]],
        ["Line2", [{"Summary": "OneLine"}]],
        ["Line3", [{"Machine": "IconAndName"}, {"Folder": "IconAndName"}, {"Branch": "IconAndName"}, "Sync", "Diff", "Dirty"]],
        ["Line4", ["Model", "ContextPercent", "Cost", "Plan", "WorkingTime", "Waiting", "Queue"]],
        ["Line5", ["Group", "Engine", "Orphan", "Children", "Loop", "Ports", "Limit"]], ["Hidden", []]]


def session(name, state="idle", minutes=1, provider="claude", folder="loja", **extra):
    return {"name": name, "cwd": f"/fixture/{folder}", "jsonl": f"/fixture/{name}.jsonl", "provider": provider, "headless": True, "tracked": True,
            "state": state, "last_activity": NOW - 60 * minutes, "last_reply_at": NOW - 60 * minutes, "conta": f"{provider}:/fixture/.{provider}-Pessoal",
            "model": "claude-opus-5-5", "effort": "high", **extra}


def member(name, state, minutes, **extra):
    return session(name, state, minutes, branch="ABC-12", pair_peers=[m for m in MEMBERS if m != name], **GROUP, **extra)


def tool(family, name, target):
    return {"label": "Pensando…", "current_tool": {"family": family, "name": name, "target": target}}


def context(percent):
    return {"context": {"used": percent * 2000, "window": 200_000}}


def home(step="base"):
    """A lista desta máquina em cada passo da cena."""
    api = member("ABC-12-api", "working", 1, provider="codex", folder="api-loja", git_added=18, git_removed=2, queue_waiting=1, **context(17), **tool("read", "Read", "tabelas.sql"))
    if step == "asking":
        api.update(state="awaiting_input", question=QUESTION, options=["Pode", "Agora não"], pending_questions=1, current_tool=None, label=None)
    bun = session("migrar-npm-para-bun", "working", 4, branch="chore/bun", git_ahead=3, git_behind=4, git_added=212, git_removed=480, git_dirty=3,
                  plan_done=3, plan_total=7, **context(46), **tool("edit", "Edit", "package.json"))
    if step in ("finished", "arrived"):
        bun.update(state="idle", last_reply="Troquei o npm pelo bun", last_reply_at=time.time(), current_tool=None, label=None)
    rows = [
        session("conferir-ci-e-pacotes-da-main", minutes=44, branch="fix/macos-server-tests", git_ahead=1, git_added=34, git_removed=9, **context(20),
                last_reply="Tudo verde na main, falta só o pacote do Windows", scheduled={"task": "t1", "name": "Conferir de novo", "next_run_at": "2026-12-24T04:00:00-03:00"}),
        bun,
        member("ABC-12-coordenadora", "idle", 2, last_reply="Contrato pronto, esperando as duas partes", **context(38)),
        member("ABC-12-site", "working", 3, folder="site-loja", git_added=96, git_removed=12, ports=[{"port": 5173, "process": "node", "pid": 1}], **context(29), **tool("run", "Bash", "npm test")),
        api,
        session("voz-natural-colab", minutes=8, provider="antigravity", branch="main", last_reply="Gerei as três vozes para comparar", **context(33)),
    ]
    rows += [session(f"guardada-{n}", minutes=600 + n, hidden_from_list=True) for n in range(3)]
    rows.append(session("revisar-textos-do-site", minutes=95, provider="codex", folder="site-loja", branch="fix/textos", git_added=12, git_removed=5, **context(24), last_reply="Troquei os três títulos que faltavam"))
    if step == "arrived":
        rows.append(session("ajustar-tela-de-login", "working", 0, branch="main", **context(2), **tool("read", "Read", "README.md")))
    return rows


AWAY = [session("relatorio-de-dezembro", minutes=120, folder="estudos", branch="main", last_reply="Relatório de dezembro pronto", **context(11))]
RECENT = [{"project": "p", "session_id": f"recente-{n}", "cwd": "/fixture/loja", "mtime": NOW - 3600 * hours, "preview": title, "provider": provider, "conta": "Pessoal"}
          for n, (provider, title, hours) in enumerate([("claude", "Alteração na skill de preparar as sessões", 1), ("codex", "Revisar o PR dos pacotes", 2),
              ("antigravity", "Comparar as telas de escala", 3), ("omp", "Melhorar as ferramentas do navegador", 3), ("kimi", "Traduzir o guia de instalação", 5),
              ("pi", "Organizar as notas da semana", 7)])]
MACHINES = ("notebook", "casa")
CONFIG = {"jev_api_key": "", "jev_padrao": False, "notify_finished": False, "notify_dead": False, "finish_min_seconds": 45}
DICTATION = {"dictation_organization_mode": "external_api", "ditado_estilo": "limpar", "dictation_max_minutes": 10}
# A página Voz com a lista de modelos: nome, id, sugerido, US$ por hora e ms da medida.
MODELS = [("Cohere Transcribe 2", "cohere/transcribe-2", True, 0.09, 1100), ("Voxtral Mini Transcribe 3.1", "mistralai/voxtral-mini-transcribe-3-1", True, 0.21, 1100),
          ("Whisper Large V3 Turbo", "openai/whisper-large-v3-turbo", True, 0.012, 1200), ("Voxtral Mini Transcribe", "mistralai/voxtral-mini-transcribe", True, 0.18, 1200),
          ("Fish Audio Transcribe 2 Pro", "fish-audio/transcribe-2-pro:free", False, 0, None), ("Deepgram Nova-3", "deepgram/nova-3", False, 0.258, None),
          ("Whisper Large V3", "openai/whisper-large-v3", False, 0.111, None)]
VOICE = {"groq_api_key": "sk-o••••7K4M", "transcription_base_url": "https://openrouter.ai/api/v1", "transcription_model": "cohere/transcribe-2"}
LIVE_STEPS = [(4, "asking"), (9, "base"), (11.5, "finished"), (14, "arrived")]
EVENTS = [{"kind": "user_msg", "id": "u1", "text": "Compara as três vozes para mim."}, {"kind": "assistant_msg", "id": "a1", "text": "Gerei as três vozes para comparar."}]


def transcription_models(scene):
    service = {"id": "groq_api_key", "kind": "openai", "name": "OpenRouter"}
    if scene == "models-no-list":
        return {"provider": {**service, "name": "Empresa"}, "selected": "whisper-large-v3", "listed": False, "stale": False,
                "models": [{"id": "whisper-large-v3", "name": "whisper-large-v3", "suggested": False, "price_per_hour": None, "measured": None}]}
    models = [{"id": id, "name": name, "suggested": suggested, "price_per_hour": price,
               "measured": {"ms": ms, "at": int(NOW)} if ms and scene != "models-measuring" else None} for name, id, suggested, price, ms in MODELS]
    stale = {"stale": True, "stale_code": "network"} if scene == "models-offline" else {"stale": False}
    return {"provider": service, "selected": "cohere/transcribe-2", "listed": True, **stale, "models": models}


def api_keys(scene):
    provider, name, tail = ("custom", "Empresa", "C201") if scene == "models-no-list" else ("openrouter", "OpenRouter", "7K4M")
    entry = {"id": "k1", "provider": provider, "name": name, "base_url": "https://voz.example/v1" if provider == "custom" else "", "tail": tail, "usages": ["voice_transcription"]}
    return {"keys": [entry], "bindings": {"voice_transcription": "k1"},
            "compatibility": {"voice_transcription": ["openrouter", "groq", "openai", "elevenlabs", "custom"]}}


def music():
    """O que toca no computador: a primeira leitura vale para a cena toda, e o app anda a posição sozinho."""
    everything = {name: True for name in ("control", "play", "pause", "next", "previous", "seek", "volume")}
    song = {"id": "spotify", "name": "Spotify", "playback": "playing", "position_ms": 72_000, "volume": 70, "can": everything, "art_key": None,
            "track": {"title": "Estrada de terra depois da chuva", "artist": "Quarteto Aurora", "album": None, "duration_ms": 225_000, "has_art": False}}
    video = {**song, "id": "firefox", "name": "Firefox", "playback": "paused", "volume": None, "can": {**everything, "volume": False},
             "track": {**song["track"], "title": "Entrevista com a banda ao vivo", "artist": ""}}
    return {"active": "spotify", "players": [video, song], "at_ms": int(time.time() * 1000)}


def config_fields(scene):
    if scene == "dictation":
        return {**CONFIG, **DICTATION}
    if scene == "models-no-list":
        return {**CONFIG, **VOICE, "transcription_base_url": "https://voz.example/v1", "transcription_model": "whisper-large-v3"}
    return {**CONFIG, **VOICE} if scene.startswith("models") else CONFIG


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

    def rows(self, scene):
        if self.server.away:
            return AWAY
        if scene != "live":
            return home(scene)
        since = time.time() - self.server.started.setdefault(scene, time.time())
        return home(next((step for at, step in reversed(LIVE_STEPS) if since >= at), "base"))

    def stream(self, event, read, first=()):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        sent = None
        try:
            for name, body in first:
                self.wfile.write(f"event: {name}\ndata: {json.dumps(body)}\n\n".encode())
            while True:
                data = json.dumps(read())
                if data != sent:
                    self.wfile.write(f"event: {event}\ndata: {data}\n\n".encode())
                    self.wfile.flush()
                    sent = data
                time.sleep(0.2)
        except (BrokenPipeError, ConnectionResetError):
            return

    def do_GET(self):
        path = urlsplit(self.path).path
        scene = self.server.scenes.get(self.headers.get("Authorization", "").removeprefix("Bearer "))
        if scene is None:
            return self.respond({"detail": "Not authenticated"}, 401)
        if path == "/api/sessions/events":
            first = [("tags", {"machine_id": MACHINES[self.server.away]})]
            if scene == "music" and not self.server.away:
                first.append(("music", music()))
            return self.stream("sessions", lambda: self.rows(scene), first)
        parts = [unquote(p) for p in path.strip("/").split("/")]
        if len(parts) == 4 and parts[:2] == ["api", "sessions"]:
            if parts[3] == "events":
                return self.stream("state", lambda: {"session": parts[2], "state": "idle", "headless": True})
            if parts[3] in ("history", "subagents", "commands"):
                return self.respond(EVENTS if parts[3] == "history" else [])
        bodies = {
            "/api/sessions": self.rows(scene), "/api/client-api": {"api": 10_000}, "/api/peers": [], "/api/archive/recent": RECENT, "/api/archive-por-cwd": [],
            "/api/fs/roots": [], "/api/worktrees": {"repos": []}, "/api/cotas": [], "/api/push/settings": {"muted": [], "quiet_hours": None},
            "/api/claude-configs": [{"path": "/fixture/.claude-Pessoal", "label": "Pessoal", "active": True}],
            "/api/providers": {p: {"disponivel": True, "motivo": None} for p in ("claude", "codex", "antigravity")},
            "/api/config": {"campos": {key: {"valor": value, "definido": bool(value), "origem": "env"} for key, value in config_fields(scene).items()},
                            "somente_leitura": {"server_id": MACHINES[self.server.away], "terminal_origem_ok": True, "versao": "fixture"},
                            "variaveis_env": []},
        }
        if scene.startswith("models"):
            bodies |= {"/api/transcription/models": transcription_models(scene), "/api/api-keys": api_keys(scene)}
        self.respond(bodies[path]) if path in bodies else self.respond({"detail": "Not Found"}, 404)

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
        scene = self.server.scenes.get(self.headers.get("Authorization", "").removeprefix("Bearer "))
        if scene == "models-key-rejected" and self.path == "/api/api-keys":
            return self.respond({"code": "api_key_rejected", "detail": "o provedor recusou esta chave"}, 400)
        if scene == "models-measuring" and self.path == "/api/transcription/models/measure":
            # Os dois primeiros da ordem de preço respondem; o terceiro fica medindo enquanto a foto é tirada.
            ms = {"openai/whisper-large-v3-turbo": 1200, "cohere/transcribe-2": 1100}.get(body.get("model"))
            if ms is None:
                time.sleep(60)
            return self.respond({"model": body.get("model"), "ms": ms or 1200, "at": int(NOW)})
        self.no_write()

    def no_write(self):
        self.respond({"detail": "Method Not Allowed"}, 405)

    do_PUT = do_PATCH = do_DELETE = no_write


# (pasta, cena, navegação, compacta, faixas da vista): sem as faixas vale o desenho de fábrica.
CONFIGS = [
    ("conversas-padrao", "base", "conversations", False, None),
    ("conversas", "base", "conversations", False, {"options": MIX}),
    ("conversas-esperando", "asking", "conversations", False, {"options": MIX}),
    ("conversas-compacta", "base", "conversations", True, {"options": {**MIX, "row_compact": True}}),
    ("conversas-faixa", "base", "conversations", False, {"options": MIX, "group_lines": "Strip"}),
    ("conversas-completa", "base", "conversations", False, {"options": MIX, "slots": FULL, "ring": True}),
    ("lateral-padrao", "base", "sidebar", False, None),
    ("lateral", "base", "sidebar", False, {"options": MIX}),
    ("lateral-esperando", "asking", "sidebar", False, {"options": MIX}),
    ("abas", "base", "tabs", False, None),
    ("ditado", "dictation", "tabs", False, None),
    *[(name, name, "tabs", False, None) for name in ("models-list", "models-measuring", "models-key-rejected", "models-no-list", "models-offline")],
    ("ao-vivo", "live", "conversations", False, {"options": MIX}),
    *[(f"musica-{look}", "music", "conversations", False, {"options": MIX}) for look in ("card", "strip", "hidden")],
]


def music_look(name):
    """O player na largura de fábrica da barra, que é onde a faixa aperta."""
    return {"music_player": name.removeprefix("musica-"), "sidebar_width": 256} if name.startswith("musica-") else {}


def write_config(root, look, name, navigation, compact, rows, token, notebook, away):
    config = root / f"config-{name}" / "hangar-native"
    config.mkdir(parents=True, exist_ok=True)
    servers = [{"id": "notebook", "label": "Notebook", "address": notebook, "token": token}, {"id": "casa", "label": "Casa", "address": away, "token": token}]
    (config / "connection.json").write_text(json.dumps({"address": notebook, "token": token, "servers": servers}))
    chosen = {"theme": "dark", "before_themes": False}
    if look:
        # Sem transparência: o que estiver atrás da janela não entra no print.
        chosen = {**json.loads((look / "appearance.json").read_text()), "transparency": 0, "solidity": 100, "background": "plain", "background_effect": "none"}
        if (look / "themes").is_dir():
            shutil.copytree(look / "themes", config / "themes", dirs_exist_ok=True)
    (config / "appearance.json").write_text(json.dumps({**chosen, "language": "pt", "new_look_asked": True, "navigation": navigation,
        "sidebar_compact": compact, "sidebar_width": 400, "manual_order": False, **music_look(name)}))
    # O tour e as dicas cobririam a tela fotografada.
    (config / "tour.json").write_text(json.dumps({"tour": "done", "tips": ["tour-version:99"], "tips_off": {"on": True, "at": "2026-01-01T00:00:00+00:00"}}))
    if rows:
        (config / "row-layout.json").write_text(json.dumps({"sidebar": rows, "conversations": rows}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, required=True)
    parser.add_argument("--look", type=Path)
    args = parser.parse_args()
    root = args.dir.resolve()
    os.umask(0o077)
    servers = [ThreadingHTTPServer(("127.0.0.1", 0), Handler) for _ in range(2)]
    addresses = [f"http://127.0.0.1:{s.server_port}" for s in servers]
    scenes = {}
    for name, scene, navigation, compact, rows in CONFIGS:
        token = secrets.token_hex(24)
        scenes[token] = scene
        write_config(root, args.look, name, navigation, compact, rows, token, *addresses)
    for server, away in zip(servers, (False, True)):
        server.away, server.scenes, server.started = away, scenes, {}
        server.log = root / f"fixture-{server.server_port}.log"
    print(json.dumps({"pid": os.getpid(), "address": addresses[0]}), flush=True)
    threading.Thread(target=servers[1].serve_forever, daemon=True).start()
    servers[0].serve_forever()
