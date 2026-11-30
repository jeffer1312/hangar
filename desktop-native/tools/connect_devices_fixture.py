"""Fixture SINTÉTICA da página do Hangar Connect: a da Task 14 (sessões, contas, lista) com as rotas /api/connect* que a
página lê e as escritas dela. Nenhum aparelho, máquina ou conta daqui existe de verdade; nada sai deste processo.

Rotas daqui: GET /api/connect, /api/connect/account-devices, /api/connect/devices, /api/connect/machines,
/api/connect/peers, /api/connect/preview e /api/connect/email; POST /api/connect/account-devices/<id>/approve,
DELETE /api/connect/account-devices/<id> e DELETE /api/connect/machines/<id> mudam a lista em memória.

GET /control/connect muda as próximas respostas (só as chaves dadas): devices=<ok|empty|500> machines=<ok|500>.
GET /control/connectreset volta ao começo. Porta em CONNECT_FIXTURE_PORT (padrão 0); o endereço sai na primeira linha.
"""
import copy
import os
import pathlib
import time
from urllib.parse import parse_qs, unquote, urlparse

HERE = pathlib.Path(__file__).resolve().parent
SOURCE = (HERE / "task14_sidebar_fixture.py").read_text(encoding="utf-8")
T14NS = {"__name__": "task14_base", "__file__": str(HERE / "task14_sidebar_fixture.py")}
exec(compile(SOURCE[:SOURCE.index("\nserver = BASE[")], "task14_sidebar_fixture.py", "exec"), T14NS)

BASE = T14NS["BASE"]
LOCK, fail = BASE["LOCK"], BASE["fail"]
NOW = time.time()
MIN, HOUR, DAY = 60, 3600, 86400
HOST = "notebook.exemplo.hangar.dev.br"


def device(device_id, name, status, created, **extra):
    row = {"device_id": device_id, "name": name, "status": status, "created_at": NOW - created, "approved_at": None, "revoked_at": None,
           "kind": "device", "install_code": None, "last_used": None, "city": None, "test": False}
    row.update(extra)
    return row


DEVICES = [
    device("d-pedido", "Galaxy S24", "pending", 20, install_code="482 913", city="São Paulo, SP"),
    device("m-pedido", "servidor-escritorio", "pending", 2 * MIN, kind="machine", city="Belo Horizonte, MG"),
    device("d-15", "iPhone 15", "approved", 4 * DAY, approved_at=NOW - 3 * DAY, last_used=NOW - 5 * MIN, city="Uberlândia, MG"),
    device("d-13", "iPhone 13", "approved", 3 * DAY, approved_at=NOW - 2 * DAY, last_used=NOW - 2 * DAY, city="Uberlândia, MG"),
    # Celular de serviço antigo: sem uso, cidade nem teste; a legenda fica só com a liberação.
    device("d-antigo", "Pixel 7", "approved", 30 * DAY, approved_at=NOW - 30 * DAY),
    device("e-1", "sdk_gphone64_x86_64", "approved", HOUR, approved_at=NOW - 2 * HOUR, last_used=NOW - 53 * MIN, city="Uberlândia, MG", test=True),
    device("e-2", "sdk_gphone64_x86_64", "approved", 3 * HOUR, approved_at=NOW - 3 * HOUR, last_used=NOW - 2 * HOUR, city="Uberlândia, MG", test=True),
    device("e-3", "sdk_gphone64_x86_64", "approved", 4 * HOUR, approved_at=NOW - 4 * HOUR, last_used=NOW - 4 * HOUR, city="Uberlândia, MG", test=True),
    # Computadores liberados na conta: ficam em "Computadores da conta", nunca em "Celulares".
    device("m-casa", "casa", "approved", 40 * DAY, kind="machine", approved_at=NOW - 40 * DAY, city="Uberlândia, MG"),
    device("m-notebook", "notebook", "approved", 40 * DAY, kind="machine", approved_at=NOW - 40 * DAY, city="Uberlândia, MG"),
    device("d-velho", "iPhone velho", "revoked", 90 * DAY, revoked_at=NOW - 60 * DAY),
]


def machine(machine_id, online, added, city=None, seen=None):
    return {"machine_id": machine_id, "name": machine_id, "host": f"{machine_id}.exemplo.hangar.dev.br", "online": online, "added": added,
            "last_seen": None if seen is None else NOW - seen, "city": city}


MACHINES = [
    machine("macbook", False, True, "São Paulo, SP", 6 * DAY),
    machine("casa", True, True, "Uberlândia, MG", 30),
    machine("delphi-02", True, True, "Uberlândia, MG", 30),
    machine("notebook-lhais", False, False, "Campinas, SP", DAY + HOUR),
]
FIRST = {"devices": "ok", "machines": "ok"}
STATE = {"devices": copy.deepcopy(DEVICES), "machines": copy.deepcopy(MACHINES), "modes": dict(FIRST)}


class Handler(T14NS["Handler"]):
    def connect_parts(self):
        parts = [unquote(p) for p in urlparse(self.path).path.strip("/").split("/")]
        return parts if parts[:2] == ["api", "connect"] else None

    def do_GET(self):
        url = urlparse(self.path)
        if url.path == "/control/connect":
            with LOCK:
                for key, values in parse_qs(url.query).items():
                    if key in FIRST:
                        STATE["modes"][key] = values[0]
                self.send_json(dict(STATE["modes"]))
            return
        if url.path == "/control/connectreset":
            with LOCK:
                STATE.update(devices=copy.deepcopy(DEVICES), machines=copy.deepcopy(MACHINES), modes=dict(FIRST))
            self.send_json({"ok": True})
            return
        parts = self.connect_parts()
        if parts is None:
            return super().do_GET()
        if not self.authorized():
            return
        rest = parts[2:]
        with LOCK:
            modes = STATE["modes"]
            if rest == []:
                self.send_json({"enabled": True, "running": True, "host": HOST, "error": None})
            elif rest == ["account-devices"]:
                if modes["devices"] == "500":
                    self.send_json(fail("connect_service_unreachable", "serviço sintético fora do ar"), 502)
                else:
                    self.send_json([] if modes["devices"] == "empty" else STATE["devices"])
            elif rest == ["devices"]:
                self.send_json([])
            elif rest == ["machines"]:
                if modes["machines"] == "500":
                    self.send_json(fail("connect_service_unreachable", "serviço sintético fora do ar"), 502)
                else:
                    self.send_json({"this": {"machine_id": "notebook", "host": HOST, "city": "Uberlândia, MG"}, "machines": STATE["machines"]})
            elif rest == ["peers"]:
                self.send_json([])
            elif rest == ["preview"]:
                self.send_json({"preview": None})
            elif rest == ["email"]:
                self.send_json({"email": "dono@exemplo.com", "pending": None})
            else:
                self.send_json(fail("not_found", "rota sintética inexistente"), 404)

    def do_POST(self):
        parts = self.connect_parts()
        if parts is None or len(parts) != 5 or parts[2] != "account-devices" or parts[4] != "approve":
            return super().do_POST()
        if not self.authorized():
            return
        with LOCK:
            for row in STATE["devices"]:
                if row["device_id"] == parts[3]:
                    row.update(status="approved", approved_at=time.time())
        self.send_json({"ok": True})

    def do_DELETE(self):
        parts = self.connect_parts()
        if parts is None or len(parts) != 4:
            return super().do_DELETE()
        if not self.authorized():
            return
        with LOCK:
            if parts[2] == "account-devices":
                STATE["devices"] = [row for row in STATE["devices"] if row["device_id"] != parts[3]]
            elif parts[2] == "machines":
                STATE["machines"] = [row for row in STATE["machines"] if row["machine_id"] != parts[3]]
        self.send_json({"ok": True})


server = BASE["ThreadingHTTPServer"](("127.0.0.1", int(os.environ.get("CONNECT_FIXTURE_PORT", "0"))), Handler)
print(f"Fixture URL: http://127.0.0.1:{server.server_port}", flush=True)
try:
    server.serve_forever()
except KeyboardInterrupt:
    pass
