"""Fixture SINTÉTICA da #714 (navegador da sessão remota): a de parity_session_fixture.py com o canal anfitrião.

Nenhuma sessão, pasta ou conta daqui existe de verdade; nada sai deste processo.

Carrega o código de parity_session_fixture.py sem o bloco que sobe o servidor e estende o Handler:
- GET /api/browser-host: WebSocket (RFC 6455 à mão). Ao `focus` com `browser_pin` no `caps`, responde o estado da troca
  (`pin`); cada `use` recebido vai ao log (`USE {...}`) e é ecoado como o servidor real faria.
- GET /control/pin?where=<here|session>&auto=<0|1>&local_app=<0|1>: muda o estado e o empurra aos apps ligados.

Sobe no endereço de TASK714_HOST (padrão 127.0.0.1): o app só trata a sessão como de outra máquina fora do loopback.
"""
import base64
import hashlib
import json
import os
import pathlib
import struct
import sys
import threading
from urllib.parse import parse_qs, urlparse

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
SOURCE = (HERE / "parity_session_fixture.py").read_text(encoding="utf-8")
BASE = {"__name__": "parity_session_base", "__file__": str(HERE / "parity_session_fixture.py")}
exec(compile(SOURCE[:SOURCE.index("\nserver = ThreadingHTTPServer(")], "parity_session_fixture.py", "exec"), BASE)

PIN = {"where": "here", "auto": False, "local_app": True}
HOSTS = []  # (socket file, lock, sessões em foco)
HOSTS_LOCK = threading.Lock()


def ws_send(wfile, lock, opcode, data):
    head = bytes([0x80 | opcode])
    n = len(data)
    head += bytes([n]) if n < 126 else (bytes([126]) + struct.pack(">H", n) if n < 65536 else bytes([127]) + struct.pack(">Q", n))
    with lock:
        wfile.write(head + data)
        wfile.flush()


def ws_read(rfile):
    b0, b1 = rfile.read(2)
    n = b1 & 0x7F
    if n == 126:
        n = struct.unpack(">H", rfile.read(2))[0]
    elif n == 127:
        n = struct.unpack(">Q", rfile.read(8))[0]
    mask = rfile.read(4) if b1 & 0x80 else b"\0\0\0\0"
    data = bytes(c ^ mask[i % 4] for i, c in enumerate(rfile.read(n)))
    return b0 & 0x0F, data


def pin_frame(session):
    return json.dumps({"type": "pin", "session": session, **PIN}).encode()


class Handler(BASE["Handler"]):
    def do_GET(self):
        url = urlparse(self.path)
        if url.path == "/control/pin":
            q = parse_qs(url.query)
            PIN["where"] = q.get("where", [PIN["where"]])[0]
            PIN["auto"] = q.get("auto", ["0"])[0] == "1"
            PIN["local_app"] = q.get("local_app", ["1"])[0] == "1"
            with HOSTS_LOCK:
                targets = [(wfile, lock, list(sessions)) for wfile, lock, sessions in HOSTS]
            for wfile, lock, sessions in targets:
                for s in sessions:
                    try:
                        ws_send(wfile, lock, 1, pin_frame(s))
                    except OSError:
                        break  # o app caiu depois da cópia da lista
            self.send_json(PIN)
            return
        if url.path == "/api/browser-host":
            return self.host()
        super().do_GET()

    def host(self):
        key = self.headers.get("Sec-WebSocket-Key", "")
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", accept)
        self.end_headers()
        self.wfile.flush()
        print("HOST ligado", flush=True)
        entry = (self.wfile, threading.Lock(), set())
        with HOSTS_LOCK:
            HOSTS.append(entry)
        try:
            while True:
                opcode, data = ws_read(self.rfile)
                if opcode == 8:
                    break
                if opcode == 9:
                    ws_send(self.wfile, entry[1], 10, data)
                    continue
                if opcode != 1:
                    continue
                msg = json.loads(data)
                print("HOST", json.dumps(msg, ensure_ascii=False), flush=True)
                session = msg.get("session")
                if msg.get("type") == "focus" and "browser_pin" in (msg.get("caps") or []):
                    with HOSTS_LOCK:
                        entry[2].add(session)
                    ws_send(self.wfile, entry[1], 1, pin_frame(session))
                elif msg.get("type") == "use":
                    print("USE", json.dumps(msg, ensure_ascii=False), flush=True)
                    PIN.update({"where": msg.get("where"), "auto": False})
                    ws_send(self.wfile, entry[1], 1, pin_frame(session))
        except (ValueError, OSError):
            pass
        finally:
            with HOSTS_LOCK:
                HOSTS.remove(entry)
            self.close_connection = True
            print("HOST caiu", flush=True)


server = BASE["ThreadingHTTPServer"]((os.environ.get("TASK714_HOST", "127.0.0.1"), int(os.environ.get("TASK714_PORT", "0"))), Handler)
print(f"Fixture URL: http://{server.server_address[0]}:{server.server_port}", flush=True)
try:
    server.serve_forever()
except KeyboardInterrupt:
    pass
finally:
    server.server_close()
