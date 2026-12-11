"""Fixture SINTÉTICA dos prints de antes e depois (#771): a da Task 22 com uma sessão cuja conversa tem um turno que editou
o front, e as rotas /visual servidas de uma pasta de pares montada pelo exemplo `pair` do crate hangar-visual. Nenhuma
sessão, pasta ou conta daqui existe de verdade; nada sai deste processo.

VISUAL_FIXTURE_ROOT: a raiz dos pares (<raiz>/sintetica-visual/<id>/{before,after,diff}.png e pair.json).
VISUAL_PAIR_BIN: o binário do exemplo `pair` (máscaras: `pair mask <raiz> <sessão> <id> <json>`).
VISUAL_TURN_T0: segundos epoch do começo do turno (os pares nasceram dentro dele).
"""
import json
import os
import pathlib
import subprocess
import time
from urllib.parse import unquote, urlparse

HERE = pathlib.Path(__file__).resolve().parent
SOURCE = (HERE / "task22_perf_fixture.py").read_text(encoding="utf-8")
T22NS = {"__name__": "task22_base", "__file__": str(HERE / "task22_perf_fixture.py")}
exec(compile(SOURCE[:SOURCE.index("\nserver = BASE[")], "task22_perf_fixture.py", "exec"), T22NS)

BASE = T22NS["BASE"]
SESSIONS, bump, info, state, msg, call, result = (BASE[k] for k in ("SESSIONS", "bump", "info", "state", "msg", "call", "result"))

NAME = "sintetica-visual"
ROOT = pathlib.Path(os.environ["VISUAL_FIXTURE_ROOT"])
PAIR_BIN = os.environ.get("VISUAL_PAIR_BIN", "")
T0 = float(os.environ.get("VISUAL_TURN_T0", time.time() - 600))
CHOICE = {"session": None, "global": True}


def at(event, seconds):
    event["ts"] = T0 + seconds
    return event


def add_session():
    data = info(NAME, "claude", state="idle", branch="feat/pedidos")
    data["cwd"] = "/sintetica/projetos/loja-aurora"
    events = [at(msg("user_msg", "v-u1", "Deixa o botão de novo pedido mais visível e dá mais respiro nos cards."), 20),
              at(call("v-c1", "tv1", "Edit", {"file_path": "/sintetica/projetos/loja-aurora/src/pedidos.css"}), 25),
              at(result("v-r1", "tv1", "ok"), 26),
              at(call("v-c2", "tv2", "Edit", {"file_path": "/sintetica/projetos/loja-aurora/src/novo.css"}), 27),
              at(result("v-r2", "tv2", "ok"), 28),
              at(msg("assistant_msg", "v-a1", "O botão \"Novo pedido\" ficou maior e verde, os cards de resumo ganharam espaço interno e entrou a fileira de filtros acima da tabela."), 40)]
    SESSIONS[NAME] = {"info": data, "state": state("idle"), "events": events, "stats": None, "modes": []}
    bump()


BASE_FILL = T22NS["T14NS"]["fill"]


def fill():
    BASE_FILL()
    add_session()


T22NS["T14NS"]["fill"] = fill
add_session()


def pairs():
    out = []
    for p in sorted((ROOT / NAME).glob("*/pair.json")):
        out.append(json.loads(p.read_text(encoding="utf-8")))
    out.sort(key=lambda p: p["created_at"], reverse=True)
    return out


def listing():
    enabled = CHOICE["session"] if CHOICE["session"] is not None else CHOICE["global"]
    return {"enabled": enabled, "session": CHOICE["session"], "global": CHOICE["global"], "pairs": pairs()}


class Handler(T22NS["Handler"]):
    def body_json(self):
        n = int(self.headers.get("Content-Length") or 0)
        return json.loads(self.rfile.read(n) or b"{}")

    def visual_parts(self):
        return [unquote(p) for p in urlparse(self.path).path.strip("/").split("/")]

    def do_GET(self):
        parts = self.visual_parts()
        if parts == ["api", "visual", "settings"]:
            if self.authorized():
                self.send_json({"enabled": CHOICE["global"]})
            return
        if parts[:4] == ["api", "sessions", NAME, "visual"]:
            if not self.authorized():
                return
            if len(parts) == 4:
                self.send_json(listing())
                return
            if len(parts) == 6 and parts[5] in ("before.png", "after.png", "diff.png") and parts[4].replace("-", "").isdigit():
                f = ROOT / NAME / parts[4] / parts[5]
                if not f.is_file():
                    self.send_json({"detail": "nao achado"}, 404)
                    return
                data = f.read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            # A comparação em HTML: uma página já montada pelo servidor real, guardada como compare.html no par.
            if len(parts) == 6 and parts[5] == "compare" and parts[4].replace("-", "").isdigit():
                f = ROOT / NAME / parts[4] / "compare.html"
                if not f.is_file():
                    self.send_json({"detail": "nao achado"}, 404)
                    return
                data = f.read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
        super().do_GET()

    def do_PUT(self):
        parts = self.visual_parts()
        if parts == ["api", "visual", "settings"]:
            if self.authorized():
                CHOICE["global"] = bool(self.body_json().get("enabled"))
                self.send_json({"enabled": CHOICE["global"]})
            return
        if parts[:4] == ["api", "sessions", NAME, "visual"]:
            if not self.authorized():
                return
            if len(parts) == 4:
                CHOICE["session"] = self.body_json().get("enabled")
                self.send_json(listing())
                return
            if len(parts) == 6 and parts[5] == "masks" and PAIR_BIN:
                masks = json.dumps(self.body_json().get("masks", []))
                out = subprocess.run([PAIR_BIN, "mask", str(ROOT), NAME, parts[4], masks], capture_output=True, text=True, check=False)
                if out.returncode != 0:
                    self.send_json({"detail": out.stderr[-300:]}, 500)
                    return
                self.send_json(json.loads(out.stdout))
                return
        super().do_PUT()


server = BASE["ThreadingHTTPServer"](("127.0.0.1", 0), Handler)
print(f"Fixture URL: http://127.0.0.1:{server.server_port}", flush=True)
try:
    server.serve_forever()
except KeyboardInterrupt:
    pass
