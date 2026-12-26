"""Synthetic backend for the native Task 5 checks: side panel, per-session controls and plan flows.

Nothing here talks to a real session. Every mutation is recorded (GET /control/log) and printed.
GET /control/mode?next=<ok|409|503|drop|slow> changes how the NEXT mutation answers
(`only=<route>` limits it to one route, e.g. only=input; a GET route such as only=git/files
takes next=503|409|empty).
GET /control/set?name=<s>&field=<state field>&value=<json> changes a live state field.
GET /control/reset restores the initial sessions.
GET /control/palette?status=<200|403|404>&escuro=<true|false>&delay=<s> sets what GET /api/desktop/palette answers;
each request keeps the values it saw on arrival, so a slow old answer can land after a fast new one.
GET /control/wallpaper?status=<200|403|404>&path=<image file> sets what GET /api/desktop/wallpaper answers.
GET /control/r4?rate=<n|none>&rate_status=<200|500>&rate_delay=<s>&diag=<ok|empty|404|500>&diag_delay=<s>
&update=<ok|fail|avisos|409|drop>&behind=<n>&about_delay=<s>&diag_file=<200|500> sets the Geral/Diário/Sobre routes (only the given keys change).
POST /api/atualizacao/iniciar is FAKE: it only walks a synthetic state (5 steps, a 4 s "restart" in which
GET /api/atualizacao drops the connection, then the outcome with `pid` 0, the one the start answers; update=avisos ends
ok with the warnings the real engine leaves in `avisos`). Nothing is updated or restarted anywhere.
Contas e modelos (Task 12 R5) moram em parity_accounts_fixture.py; GET /control/r5 muda como elas respondem.
GET /control/r6?load=<ok|500|drop>&load_delay=<s>&save=<ok|422|500|drop>&save_delay=<s>&shortcuts=<fixture|json|>
muda a config de atalhos (Task 12 R6): POST /api/config {"shortcuts"} grava na memória, null apaga o override.
GET /control/r7?load=<ok|500|drop>&load_delay=<s>&save=<ok|422|500|drop>&save_delay=<s>&quiet_load=<ok|500>&quiet_save=<ok|422|500>
&quiet_delay=<s>&quiet=<HH:MM-HH:MM|> muda os campos de Notificações/Anexos e as horas silenciosas (Task 12 R7a);
env=<fixture|none> tira as variáveis do .env da leitura, como um servidor antigo (R7b).
Voz (R8a) usa as mesmas rotas e modos da R7; null num campo apaga o override e ele volta ao valor do ambiente.
GET /control/r8?voices=<ok|empty|500>&usage=<ok|500>&delay=<s> muda o que GET /api/tts/voices e /api/tts/saldo respondem
(Task 12 R8b). As vozes e o consumo são SINTÉTICOS: nenhum provedor de voz é chamado, e não há POST /api/tts.
GET /control/r9?reach=<ok|isolated|500>&reach_delay=<s>&id=<valor|>&id_load=<ok|500>&id_save=<ok|500>&restart=<ok|fail|409|never|drop>
muda Máquinas (Task 12 R9a): GET /api/alcance, GET/PUT /api/peers/identificador e POST /api/atualizacao/reiniciar. O reinício é
FALSO: só anda o estado sintético (a leitura cai por 3 s, depois `fase: pronto` com o pid do pedido); nada reinicia em lugar nenhum.
GET /control/r9b?peers=<fixture|none>&load=<ok|500>&save=<ok|500|404>&remove=<ok|500|404>&load_delay=<s>&check_delay=<s>&save_delay=<s>
&check_<id>=<ok|falhou|recusou|estranho|nao_configurado|500> muda as outras máquinas (Task 12 R9b): GET /api/peers, GET /api/peers/check,
PUT /api/peers/<id>/enabled e DELETE /api/peers/<id>. As máquinas são SINTÉTICAS e o check não abre conexão nenhuma.
save/remove=drop derruba a conexão sem resposta.
GET /control/r9c?discover=<ok|empty|500|drop>&candidate=<url>&register=<ok|500|drop>&pair=<ok|500|drop>&<x>_delay=<s> muda Adicionar e
Parear (Task 12 R9c): GET /api/peers/descobrir (candidatos SINTÉTICOS; `candidate` aponta para outra fixture), POST /api/peers e
GET /api/alcance/pareamento (QR sintético, não codifica nada). O token do POST não é guardado nem registrado.
"""

import parity_accounts_fixture as accounts
import json
import os
import re
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlparse

# Sintético pela regra das provas (prefixo "sintetica-"); nunca impresso nem logado.
TOKEN = "sintetica-fixture-sessao-0000"
LOCK = threading.Lock()
LOG = []
MODE = {"next": "ok", "only": None}
VERSION = {"n": 0}
# Paleta Material You sintética, no formato de backend/app/desktop_palette.py.
PALETTE = {"status": 200, "escuro": True, "delay": 0.0}
WALLPAPER = {"status": 404, "path": None}
# Task 12 R4: cotação, diário de uso e atualização, todos sintéticos.
R4 = {"rate": 5.43, "rate_status": 200, "rate_delay": 0.0, "diag": "ok", "diag_delay": 0.0, "update": "ok", "behind": 3,
      "about_delay": 0.0, "offline_until": 0.0, "diag_file": 200}
UPDATE = {"backend": "2026.09.20-abc1234", "repo": "2026.09.20-abc1234",
          "estado": {"fase": "pronto", "ok": True, "texto": "Atualizado", "ts": "2026-09-20T09:00:00-03:00"}}
UPDATE_STEPS = ["Guardando o estado", "Baixando o código", "Aplicando os passos", "Instalando dependências", "Reiniciando"]
DIAG_LINES = [
    {"ts": "2026-09-24T17:42:10-03:00", "evento": "http", "nivel": "erro", "detalhe": "POST /api/sessions/hangar/input", "codigo": 503, "ms": 812,
     "tela": "chat", "sessao": "hangar"},
    {"ts": "2026-09-24T17:41:58-03:00", "evento": "sse.reconectou", "nivel": "aviso", "detalhe": "lista caiu por 4 s e voltou",
     "so": "Linux", "navegador": "Chromium 140", "vista": "desktop", "tela_px": "1536x864"},
    {"ts": "2026-09-24T17:40:02-03:00", "evento": "abriu", "detalhe": "app nativo", "tela": "config"},
    {"ts": "2026-09-23T22:15:47-03:00", "evento": "atualizacao.tique", "detalhe": "fase=rodando 3/5 " + "x" * 120, "ms": 40},
] + [{"ts": f"2026-09-23T21:{m:02d}:00-03:00", "evento": "http", "detalhe": f"GET /api/sessions/s{m}/history", "codigo": 200, "ms": m}
     for m in range(59, 43, -1)]


def update_walk(fail, warnings=False):
    """Estado sintético da atualização; o "reinício" derruba as leituras por 4 s."""
    for n, text in enumerate(UPDATE_STEPS, 1):
        with LOCK:
            UPDATE["estado"] = {"fase": "rodando", "passo": n, "total": len(UPDATE_STEPS), "texto": text, "pid": 0,
                                "ts": time.strftime("%Y-%m-%dT%H:%M:%S-03:00")}
        time.sleep(1.2)
    with LOCK:
        R4["offline_until"] = time.time() + 4
    time.sleep(4)
    with LOCK:
        now = time.strftime("%Y-%m-%dT%H:%M:%S-03:00")
        if fail:
            UPDATE["estado"] = {"fase": "pronto", "ok": False, "erro": "npm ci falhou (sintético)", "voltou": True, "pid": 0, "ts": now}
        else:
            UPDATE["backend"] = UPDATE["repo"] = "2026.09.24-def5678"
            R4["behind"] = 0
            UPDATE["estado"] = {"fase": "pronto", "ok": True, "texto": "Atualizado", "pid": 0, "ts": now,
                                "avisos": ["versão mais nova ainda sem binário do Rust para este sistema (compilando, ou o "
                                           "build falhou); atualizado até 63c42f8f"] if warnings else []}
PALETTE_DARK = {"background": "#15121b", "surface": "#15121b", "surfaceContainerLow": "#1d1a24", "surfaceContainer": "#221e28",
                "surfaceContainerHigh": "#2c2833", "onSurface": "#e8e0ec", "onSurfaceVariant": "#cbc3d1", "outline": "#958e9b",
                "outlineVariant": "#4a4550", "primary": "#d4bbff", "onPrimary": "#3b255f"}
PALETTE_LIGHT = {"background": "#fef7ff", "surface": "#fef7ff", "surfaceContainerLow": "#f8f1fa", "surfaceContainer": "#f2ebf4",
                 "surfaceContainerHigh": "#ece6ee", "onSurface": "#1e1a22", "onSurfaceVariant": "#4a4550", "outline": "#7b7581",
                 "outlineVariant": "#cbc3d1", "primary": "#6b4ea0", "onPrimary": "#ffffff"}
CLAUDE_CYCLE = ["manual", "acceptEdits", "plan", "auto"]
KIMI_MODELS = [("k3", "apikey", "K3", 1000000, ["low", "high"]), ("k3-256k", "apikey", "K3-256k", 262144, ["high"]),
               ("kimi-for-coding", "kimi-code", "K2.7 Coding", 262144, ["high"]),
               ("kimi-for-coding-highspeed", "kimi-code", "K2.7 Coding Highspeed", 262144, ["high"])]

SHORTCUTS = json.dumps([
    {"id": "rel", "type": "send_text", "label": "Status", "text": "Resuma o estado atual em 3 linhas."},
    {"id": "pre", "type": "send_text", "label": "Revisar", "text": "/revisar ", "send_direct": False},
    {"id": "build", "type": "shell", "label": "Build", "command": "echo sintetico", "confirm": True},
    {"id": "anexos", "type": "internal", "action": "anexos"},
    {"id": "term", "type": "internal", "action": "terminal"},
])
# Task 12 R6: a config de atalhos gravada aqui e como GET/POST /api/config respondem.
R6 = {"shortcuts": SHORTCUTS, "load": "ok", "load_delay": 0.0, "save": "ok", "save_delay": 0.0}
# Task 12 R7: campos do runtime_config das páginas Notificações e Anexos (tipo do backend), e as horas silenciosas.
R7_TYPES = {"notify_finished": bool, "finish_min_seconds": int, "notify_dead": bool, "stall_seconds": int, "upload_retention_days": int,
            "automations": bool, "mostrar_pensamento": bool, "traduzir_pensamento": bool, "editor": str, "jev_api_key": str,
            "jev_padrao": bool, "jev_texto_base_url": str, "jev_texto_api_key": str, "jev_texto_modelo": str, "jev_texto_cmd": str,
            "scan_roots": str,
            # Task 12 R9a: origens que podem abrir o terminal (Máquinas → detalhe → Avançado).
            "term_origins": str,
            # Task 12 R8a: Voz (transcrever, estilo e palavras do ditado, organizar o texto).
            "groq_api_key": str, "transcription_base_url": str, "transcription_model": str, "ditado_vocabulario": str,
            "ditado_estilo": str, "llm_base_url": str, "llm_api_key": str, "llm_model": str, "llm_reasoning_effort": str,
            "llm_briefing_base_url": str, "llm_briefing_api_key": str, "llm_briefing_model": str,
            # Task 12 R8b: ler em voz alta.
            "elevenlabs_api_key": str, "elevenlabs_voice_id": str, "tts_local_cmd": str, "tts_max_chars": int,
            "tts_stability": int, "tts_similarity_boost": int, "tts_style": int, "tts_speed": int}
# Segredo volta mascarado, como runtime_config.mascarar; a chave sintética daqui nunca vai para registro nem tela.
R7_SECRETS = {"jev_api_key", "jev_texto_api_key", "groq_api_key", "llm_api_key", "llm_briefing_api_key", "elevenlabs_api_key"}
R7 = {"values": {"notify_finished": True, "finish_min_seconds": 60, "notify_dead": True, "stall_seconds": 900, "upload_retention_days": 30,
                 "automations": True, "mostrar_pensamento": False, "traduzir_pensamento": True, "editor": "code", "jev_api_key": "",
                 "jev_padrao": False, "jev_texto_base_url": "", "jev_texto_api_key": "sintetica-fixture-0000abcd", "jev_texto_modelo": "",
                 "jev_texto_cmd": "", "scan_roots": "/synthetic/projetos,/synthetic/pessoal/um-caminho-bem-comprido/que-nao-cabe-inteiro/na-linha",
                 "groq_api_key": "sintetica-fixture-voz-0000wxyz", "transcription_base_url": "", "transcription_model": "",
                 "ditado_vocabulario": "Hangar, tmux, Zeron", "ditado_estilo": "prosa", "llm_base_url": "", "llm_api_key": "",
                 "llm_model": "", "llm_reasoning_effort": "", "llm_briefing_base_url": "", "llm_briefing_api_key": "", "llm_briefing_model": "",
                 "elevenlabs_api_key": "sintetica-fixture-leitura-0000efgh", "elevenlabs_voice_id": "voz-sintetica-2", "tts_local_cmd": "",
                 "tts_max_chars": 0, "tts_stability": 50, "tts_similarity_boost": 75, "tts_style": 0, "tts_speed": 110,
                 "term_origins": ""},
      "edited": {"stall_seconds", "scan_roots", "groq_api_key", "ditado_vocabulario", "elevenlabs_api_key", "elevenlabs_voice_id", "tts_speed"},
      "load": "ok", "load_delay": 0.0, "save": "ok", "save_delay": 0.0,
      "quiet": {"start": "22:00", "end": "07:00"}, "quiet_load": "ok", "quiet_save": "ok", "quiet_delay": 0.0, "env": "fixture"}
# Avançado: o bloco só leitura (os 5 primeiros são de Máquinas e a tela não repete) e as variáveis do .env, no formato do backend.
# Valor do ambiente de cada campo: o que volta quando o override é removido (POST com null, como patch_config).
R7_ENV_VALUES = {"stall_seconds": 900, "scan_roots": "/synthetic/projetos", "ditado_estilo": "prosa", "tts_max_chars": 0,
                 "tts_stability": 50, "tts_similarity_boost": 75, "tts_style": 0, "tts_speed": 100}
# Task 12 R8b: vozes e consumo da conta de voz, sintéticos; nada daqui sai para um provedor.
R8 = {"voices": "ok", "usage": "ok", "delay": 0.0}
R8_VOICES = [{"id": "voz-sintetica-1", "nome": "Sintética Aurora"}, {"id": "voz-sintetica-2", "nome": "Sintética Bento"},
             {"id": "voz-sintetica-3", "nome": "Sintética Clara"}]
# Task 12 R9a: Máquinas. Endereços sintéticos no formato de backend/app/alcance.py; nenhum é testado de verdade.
R9 = {"reach": "ok", "reach_delay": 0.0, "id": "fixture", "id_load": "ok", "id_save": "ok", "restart": "ok", "pid": 4100}
R9_REACH = {
    "ok": {"loopback": False, "bind": "0.0.0.0", "enderecos": [
        {"tipo": "rede_local", "url": "http://192.0.2.10:8765", "estado": "ok", "tempo_ms": 4, "motivo": ""},
        {"tipo": "tailscale", "url": "https://fixture.sintetico.ts.net", "estado": "ok", "tempo_ms": 12, "motivo": ""},
        {"tipo": "publico", "url": "", "estado": "nao_configurado", "tempo_ms": None, "motivo": ""}]},
    "isolated": {"loopback": True, "bind": "127.0.0.1", "enderecos": [
        {"tipo": "nesta_maquina", "url": "http://127.0.0.1:8765", "estado": "ok", "tempo_ms": 1, "motivo": ""},
        {"tipo": "rede_local", "url": "http://192.0.2.10:8765", "estado": "falhou", "tempo_ms": 2, "motivo": "recusou"},
        {"tipo": "publico", "url": "", "estado": "nao_configurado", "tempo_ms": None, "motivo": ""}]},
}
R9_ID = re.compile(r"[a-z0-9][a-z0-9_-]{0,31}")


def r9b_peers():
    """Outras máquinas SINTÉTICAS do peers.json (Task 12 R9b): endereços de documentação, nenhum é testado de verdade."""
    return [{"id": "antigo", "base_url": "http://192.0.2.30:8765", "enabled": False},
            {"id": "casa", "base_url": "https://casa.sintetico.test"},
            {"id": "notebook", "base_url": "http://192.0.2.21:8765"},
            {"id": "trabalho", "base_url": "https://trabalho.sintetico.test"}]


# O check responde o estado pedido por máquina (ok|falhou|recusou|estranho|nao_configurado|500); sem pedido, ok.
R9B = {"peers": r9b_peers(), "load": "ok", "load_delay": 0.0, "check": {"notebook": "falhou", "trabalho": "estranho"},
       "check_delay": 0.0, "save": "ok", "remove": "ok", "save_delay": 0.0}
# Task 12 R9c: Adicionar servidor e Parear. `candidate` é o endereço da OUTRA fixture, que a busca sintética devolve; nenhuma
# máquina de verdade é procurada. O POST /api/peers guarda só id e endereço: o token recebido é descartado e não vai ao registro.
R9C = {"discover": "ok", "discover_delay": 0.0, "candidate": "", "register": "ok", "register_delay": 0.0, "pair": "ok", "pair_delay": 0.0}


def synthetic_qr(seed):
    """Um quadriculado com cara de QR, SINTÉTICO: não codifica nada."""
    n, cells = 21, []
    finders = ((0, 0), (n - 7, 0), (0, n - 7))
    for y in range(n):
        for x in range(n):
            finder = next(((x - fx, y - fy) for fx, fy in finders if fx <= x < fx + 7 and fy <= y < fy + 7), None)
            if finder:
                ring = max(abs(finder[0] - 3), abs(finder[1] - 3))
                on = ring != 2
            else:
                on = (x * 7 + y * 13 + x * y + len(seed) * 5) % 3 == 0
            if on:
                cells.append(f'<rect x="{x}" y="{y}" width="1" height="1"/>')
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="210" height="210" viewBox="0 0 {n} {n}">'
            f'<rect width="{n}" height="{n}" fill="#fff"/><g fill="#000">{"".join(cells)}</g></svg>')


def restart_walk(pid, fail):
    """Reinício sintético: a leitura do estado cai por 3 s e volta com o desfecho casado pelo pid."""
    with LOCK:
        UPDATE["estado"] = {"fase": "rodando", "texto": "Reiniciando", "pid": pid, "ts": time.strftime("%Y-%m-%dT%H:%M:%S-03:00")}
        R4["offline_until"] = time.time() + 3
    time.sleep(3)
    with LOCK:
        now = time.strftime("%Y-%m-%dT%H:%M:%S-03:00")
        UPDATE["estado"] = ({"fase": "pronto", "ok": False, "reinicio_erro": "o serviço não subiu de volta (sintético)", "pid": pid, "ts": now}
                            if fail else {"fase": "pronto", "ok": True, "texto": "Reiniciado", "pid": pid, "ts": now})


R7_READ = {"port": 8765, "lan_bind_ip": "127.0.0.1", "server_id": "fixture", "public_url": "", "terminal_origem_ok": True,
           "terminal_panel": True, "traducao_pensamento": False, "versao": "2026.09.24-sintetico"}
R7_ENV = [
    {"nome": "CP_AUTH_TOKEN", "valor": None, "definida": True, "segredo": True, "descricao": "auth_token", "alerta": None},
    {"nome": "CP_VAPID_PRIVATE", "valor": None, "definida": False, "segredo": True, "descricao": "vapid_private", "alerta": None},
    {"nome": "CP_PORT", "valor": 8765, "definida": True, "segredo": False, "descricao": "port", "alerta": None},
    {"nome": "CP_RELOAD", "valor": False, "definida": True, "segredo": False, "descricao": "reload", "alerta": None},
    {"nome": "CP_PUBLIC_URL", "valor": "", "definida": False, "segredo": False, "descricao": "public_url", "alerta": None},
    {"nome": "CLAUDE_CONFIG_DIRS", "valor": "/synthetic/.claude,/synthetic/.claude-outra-conta,/synthetic/.claude-mais-uma-conta-longa",
     "definida": True, "segredo": False, "descricao": "claude_config_dirs", "alerta": None},
    {"nome": "CP_CODEX_SYNC_ENABLED", "valor": "0", "definida": True, "segredo": False, "descricao": "codex_sync_enabled",
     "alerta": "codex_sync_desligado"},
    {"nome": "CP_CODIGO_NOVO", "valor": "x", "definida": True, "segredo": False, "descricao": "codigo_que_a_tela_nao_conhece", "alerta": None},
]


def r7_mask(value):
    if not value:
        return ""
    return "•" * len(value) if len(value) <= 8 else f"{value[:4]}{'•' * 8}{value[-4:]}"


def r7_fields():
    return {k: {"valor": r7_mask(v) if k in R7_SECRETS else v, "definido": bool(v) if k in R7_SECRETS else True,
                "origem": "app" if k in R7["edited"] else "env"} for k, v in R7["values"].items()}


def r7_config(fields, shortcuts):
    body = {"campos": {"shortcuts": {"valor": shortcuts}, **fields}, "somente_leitura": R7_READ}
    if R7["env"] == "fixture":
        body["variaveis_env"] = R7_ENV
    return body


def msg(kind, eid, text, **extra):
    return {"kind": kind, "id": eid, "text": text, **extra}


def info(name, provider, headless=False, state="idle", jsonl=True, **extra):
    return {"name": name, "cwd": f"/synthetic/{name}", "jsonl": f"/synthetic/{name}.jsonl" if jsonl else None,
            "provider": provider, "headless": headless, "state": state, "tracked": True,
            "last_activity": time.time() - 420, **extra}


def state(value="idle", **extra):
    base = {"state": value, "label": None, "question": None, "options": None, "status_line": None, "codex_mode": None,
            "claude_permission_mode": None, "claude_previous_non_plan": None, "claude_plan_pending": None,
            "recarregar_motivo": None, "limited": False, "limit_reset": None, "loop_status": None, "loop_iter": None,
            "loop_max": None, "problema": None, "problema_detalhe": None, "login": False}
    base.update(extra)
    return base


PLAN = "# Plano sintético\n\n1. Ler o módulo.\n2. Trocar a função.\n3. Rodar o check."


def call(eid, tid, name, tool_input):
    return {"kind": "tool_use", "id": eid, "text": None, "tool_name": name, "tool_use_id": tid, "tool_input": tool_input}


def result(eid, tid, text, error=False):
    return {"kind": "tool_result", "id": eid, "text": None, "tool_use_id": tid, "result": text, "is_error": error}


# Conversa da Task 12 R3a: ferramentas (soltas e em grupo), pensamento com busca e comando, lista de
# tarefas incremental (TaskCreate/TaskUpdate) e uma resposta com tabela numérica.
TOOLS_EVENTS = [
    msg("user_msg", "t-u1", "Revise o parser e me mostre o custo por conta."),
    msg("thinking", "t-th1", "Preciso ver a documentação do formato antes de mexer. Depois confiro o parser atual."),
    call("t-ts", "ts", "ToolSearch", {"query": "select:WebSearch"}), result("t-ts-r", "ts", "WebSearch"),
    call("t-ws", "ws", "WebSearch", {"query": "formato jsonl claude code transcript"}), result("t-ws-r", "ws", "5 resultados\nformato jsonl"),
    call("t-grep", "gr", "Grep", {"pattern": "fn parse", "path": "src"}), result("t-grep-r", "gr", "src/parser.rs:12\nsrc/parser.rs:88"),
    msg("thinking", "t-th2", "O parser está em src/parser.rs. Vou dividir o trabalho em passos."),
    call("t-c1", "c1", "TaskCreate", {"subject": "Ler o parser atual", "description": "Entender como cada linha do jsonl vira evento.", "activeForm": "Lendo o parser atual"}),
    result("t-c1-r", "c1", "Task #1 created successfully: Ler o parser atual"),
    call("t-c2", "c2", "TaskCreate", {"subject": "Trocar a leitura por streaming", "description": "Ler o arquivo em pedaços em vez de carregar tudo.", "activeForm": "Trocando a leitura por streaming"}),
    result("t-c2-r", "c2", "Task #2 created successfully: Trocar a leitura por streaming"),
    call("t-c3", "c3", "TaskCreate", {"subject": "Rodar o check", "activeForm": "Rodando o check"}),
    result("t-c3-r", "c3", "Task #3 created successfully: Rodar o check"),
    call("t-up1", "up1", "TaskUpdate", {"taskId": "1", "status": "in_progress"}), result("t-up1-r", "up1", "Updated task #1 status"),
    call("t-r1", "r1", "Read", {"file_path": "/synthetic/hangar/src/parser.rs"}), result("t-r1-r", "r1", "\n".join(f"linha {i}" for i in range(212))),
    call("t-r2", "r2", "Read", {"file_path": "/synthetic/hangar/src/transcript.rs"}), result("t-r2-r", "r2", "\n".join(f"linha {i}" for i in range(88))),
    call("t-e1", "e1", "Edit", {"file_path": "/synthetic/hangar/src/parser.rs", "old_string": "let text = read_all(path)?;\nfor line in text.lines() {",
                                "new_string": "let file = File::open(path)?;\nlet reader = BufReader::new(file);\nfor line in reader.lines() {\n    let line = line?;"}),
    result("t-e1-r", "e1", "The file /synthetic/hangar/src/parser.rs has been updated."),
    call("t-b1", "b1", "Bash", {"command": "cargo check -p hangar-desktop", "description": "Checar o crate"}), result("t-b1-r", "b1", "Checking hangar-desktop\nFinished dev profile"),
    call("t-up2", "up2", "TaskUpdate", {"taskId": "1", "status": "completed"}), result("t-up2-r", "up2", "Updated task #1 status"),
    call("t-up3", "up3", "TaskUpdate", {"taskId": "2", "status": "in_progress"}), result("t-up3-r", "up3", "Updated task #2 status"),
    msg("assistant_msg", "t-a1", "Troquei a leitura por streaming no parser. Falta rodar o check completo."),
    call("t-b2", "b2", "Bash", {"command": "npm run check", "description": "Rodar o check do front"}),
    result("t-b2-r", "b2", "error TS2339: Property 'pendingGate' does not exist on type 'SessionState'.", True),
    msg("assistant_msg", "t-a2", "O custo por conta nesta semana:\n\n| Conta | Chamadas | Bruto |\n|---|--:|--:|\n| Kimi Code | 327 | 46,9M |\n| Claude 200 | 120 | 5,3M |\n| Codex | 48 | 1,2M |\n| OpenCode | 12 | 380k |\n\nA Kimi Code concentra a maior parte do volume."),
    # Tabela sem as bordas externas, com barra escapada no rótulo, porcentagem e milhar pt ("1.234").
    msg("assistant_msg", "t-a3", "Uso da cota por conta:\n\nConta | Uso | Custo\n--- | ---: | ---:\nKimi Code | 62% | 1.234\nCodex \\| nuvem | 25% | 980\nClaude 200 | 13% | 2.450"),
]


def long_events(rounds=60):
    """Transcript longo para a prova de rolagem: a conversa de TOOLS_EVENTS repetida, com ids e tarefas únicos por volta."""
    out = []
    for r in range(rounds):
        for ev in TOOLS_EVENTS:
            ev = dict(ev, id=f"L{r}-{ev['id']}")
            if ev.get("tool_use_id"):
                ev["tool_use_id"] = f"L{r}-{ev['tool_use_id']}"
            if ev.get("tool_name") == "TaskUpdate":
                ev["tool_input"] = dict(ev["tool_input"], taskId=str(int(ev["tool_input"]["taskId"]) + 3 * r))
            if ev["kind"] == "tool_result" and (ev.get("result") or "").startswith("Task #"):
                n = int(ev["result"].split("#")[1].split()[0]) + 3 * r
                ev["result"] = f"Task #{n} created successfully"
            out.append(ev)
    return out


def build():
    return {
        "p5-claude": {
            "info": info("p5-claude", "claude", git_added=42, git_removed=7, git_dirty=3, branch="main"),
            "state": state("idle", status_line="🤖 Opus5.5·1M (high✦) │ 📁 hangar [main*] │ 💬 12k/900 720k/1M │ ⚡5h:46% ↺34m 📅7d:57% ↺sab 18h │ 💵 $3.42 │ ⏱ 1h12m",
                           claude_permission_mode="manual"),
            "events": [msg("user_msg", "u1", "Planeje a troca do parser."), msg("assistant_msg", "a1", "Escrevi o plano no arquivo.")],
            "stats": {"turns": 4, "steps": 19, "in_tok": 812000, "out_tok": 9400, "llm_ms": 48200, "tool_ms": 12900, "tok_s": 61, "cache_pct": 93, "ttft_ms": 2100},
            "modes": [],
        },
        "p5-tools": {
            "info": info("p5-tools", "claude", git_added=5, git_removed=2, git_dirty=2, branch="main"),
            "state": state("idle", status_line="🤖 Opus5.5·1M (high✦) │ 📁 hangar [main*] │ 💬 8k/600 110k/1M │ 💵 $1.23", claude_permission_mode="manual"),
            "events": TOOLS_EVENTS, "stats": None, "modes": [],
        },
        "p5-long": {
            "info": info("p5-long", "claude", branch="main"),
            "state": state("idle", status_line="🤖 Opus5.5·1M (high✦) │ 📁 hangar [main] │ 💬 8k/600 610k/1M │ 💵 $9.80", claude_permission_mode="manual"),
            "events": long_events(), "stats": None, "modes": [],
        },
        "p5-headless": {
            "info": info("p5-headless", "claude", headless=True, git_added=0, git_removed=0, git_dirty=0, branch="feature/x"),
            "state": state("idle", status_line="🤖 Sonnet5 (medium) │ 💬 3k/400 178k/200k │ 💵 $0.81",
                           claude_permission_mode="plan", claude_previous_non_plan="acceptEdits", recarregar_motivo="config"),
            "events": [msg("user_msg", "h1", "Proponha um plano."), msg("assistant_msg", "h2", PLAN)],
            "stats": None, "modes": ["acceptEdits", "auto", "bypassPermissions", "manual", "dontAsk", "plan"],
        },
        "p5-codex": {
            # Duas perguntas assíncronas do Codex pendentes: a aba mostra "? 2".
            "info": info("p5-codex", "codex", branch="fix/cost", git_added=5, git_removed=2, git_dirty=1, limited=True, limit_reset="15:30",
                         pending_questions=2),
            "state": state("idle", status_line="🤖 gpt-6-astra (high) │ 💬 ctx 41k/400k │ ⚡5h:98% ↺12m", codex_mode="default", codex_service_tier="default", limited=True, limit_reset="15:30"),
            "events": [msg("user_msg", "c1", "Quanto custou?"), msg("assistant_msg", "c2", "Veja o painel.")],
            "stats": {"turns": 1, "steps": 1, "in_tok": 41000, "out_tok": 700}, "permission": "Full Access",
            "codex": {"model": "gpt-6-astra", "effort": "high", "mode": "default", "service_tier": "default"},
        },
        "p5-pre": {
            "info": info("p5-pre", "codex", jsonl=False, state="awaiting_input", question="Aprovar os hooks deste projeto?",
                         options=["Sim, aprovar", "Não, sair"]),
            "state": state("awaiting_input"), "events": [], "stats": None,
        },
        "p5-pi": {
            "info": info("p5-pi", "pi"),
            "state": state("idle", status_line="🤖 cline-pass/kimi-k3 (high) │ 💬 sessão 251kin/10kout ctx 97k/1M │ ⚡5h:9% 📅7d:4% 🗓30d:2% │ 💵 $1.29"),
            "events": [msg("assistant_msg", "p1", "Pronto.")], "stats": None,
            "pi": {"provider": "cline-pass", "id": "kimi-k3", "thinking": "high"},
        },
        "p5-kimi": {
            "info": info("p5-kimi", "kimi", loop_status="running", loop_iter=3, loop_max=10),
            "state": state("working", label="Rodando check", status_line="🤖 K3 (high✦) │ 📁 hangar [main] │ 💬 ctx 480k/1M",
                           loop_status="running", loop_iter=3, loop_max=10),
            "events": [msg("assistant_msg", "k1", "Iteração 3.")], "stats": None, "kimi": {"model": "K3", "effort": "high"},
        },
    }


SESSIONS = build()


def bump():
    VERSION["n"] += 1


def later(seconds, change):
    def run():
        time.sleep(seconds)
        with LOCK:
            change()
            bump()
    threading.Thread(target=run, daemon=True).start()


SECRETS = ("api_key", "auth_cookie", "workspace_id", "codigo", "token", *R7_SECRETS)


def record(method, path, body):
    # Chave, cookie e código nunca vão para o registro, nem sintéticos: só se vieram.
    if isinstance(body, dict):
        body = {k: ("…" if k in SECRETS and v else v) for k, v in body.items()}
    entry = {"t": round(time.time(), 3), "method": method, "path": path, "body": body}
    LOG.append(entry)
    print("REQ", json.dumps(entry, ensure_ascii=False), flush=True)


def fail(code, text):
    return {"detail": {"code": code, "params": {}, "msg": text}}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def send_json(self, body, status=200):
        data = json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def frame(self, event, data, eid=None):
        chunk = f"event: {event}\n" + (f"id: {eid}\n" if eid else "") + f"data: {json.dumps(data, ensure_ascii=False)}\n\n"
        self.wfile.write(chunk.encode())
        self.wfile.flush()

    def authorized(self):
        if self.headers.get("Authorization") == f"Bearer {TOKEN}":
            return True
        self.send_json({"detail": "token"}, 401)
        return False

    def control(self, path, query):
        with LOCK:
            if path == "/control/mode":
                MODE["next"] = query.get("next", ["ok"])[0]
                MODE["only"] = query.get("only", [None])[0]
            elif path == "/control/set":
                s = SESSIONS[query["name"][0]]
                field, value = query["field"][0], json.loads(query["value"][0])
                s["state"][field] = value
                if field in ("state", "question", "options", "loop_status", "limited", "limit_reset", "label"):
                    s["info"][field] = value
                bump()
            elif path == "/control/palette":
                PALETTE["status"] = int(query.get("status", ["200"])[0])
                PALETTE["escuro"] = query.get("escuro", ["true"])[0] != "false"
                PALETTE["delay"] = float(query.get("delay", ["0"])[0])
            elif path == "/control/wallpaper":
                WALLPAPER["status"] = int(query.get("status", ["200"])[0])
                WALLPAPER["path"] = query.get("path", [None])[0]
            elif path == "/control/r4":
                for key, raw in ((k, v[0]) for k, v in query.items()):
                    if key == "rate":
                        R4["rate"] = None if raw == "none" else float(raw)
                    elif key in ("rate_status", "behind", "diag_file"):
                        R4[key] = int(raw)
                    elif key in ("rate_delay", "diag_delay", "about_delay"):
                        R4[key] = float(raw)
                    elif key in ("diag", "update"):
                        R4[key] = raw
            elif path == "/control/r5":
                accounts.control(query)
            elif path == "/control/r6":
                for key, raw in ((k, v[0]) for k, v in query.items()):
                    if key in ("load_delay", "save_delay"):
                        R6[key] = float(raw)
                    elif key in ("load", "save"):
                        R6[key] = raw
                    elif key == "shortcuts":
                        R6["shortcuts"] = SHORTCUTS if raw == "fixture" else raw
            elif path == "/control/r7":
                for key, raw in ((k, v[0]) for k, v in query.items()):
                    if key in ("load_delay", "save_delay", "quiet_delay"):
                        R7[key] = float(raw)
                    elif key in ("load", "save", "quiet_load", "quiet_save", "env"):
                        R7[key] = raw
                    elif key == "quiet":
                        R7["quiet"] = dict(zip(("start", "end"), raw.split("-"))) if raw else None
            elif path == "/control/r8":
                for key, raw in ((k, v[0]) for k, v in query.items()):
                    if key == "delay":
                        R8["delay"] = float(raw)
                    elif key in ("voices", "usage"):
                        R8[key] = raw
            elif path == "/control/r9":
                for key, raw in ((k, v[0]) for k, v in query.items()):
                    if key == "reach_delay":
                        R9[key] = float(raw)
                    elif key in ("reach", "id", "id_load", "id_save", "restart"):
                        R9[key] = raw
            elif path == "/control/r9b":
                for key, raw in ((k, v[0]) for k, v in query.items()):
                    if key == "peers":
                        R9B["peers"] = r9b_peers() if raw == "fixture" else []
                    elif key in ("load_delay", "check_delay", "save_delay"):
                        R9B[key] = float(raw)
                    elif key in ("load", "save", "remove"):
                        R9B[key] = raw
                    elif key.startswith("check_"):
                        R9B["check"][key[len("check_"):]] = raw
            elif path == "/control/r9c":
                for key, raw in ((k, v[0]) for k, v in query.items()):
                    if key in ("discover_delay", "register_delay", "pair_delay"):
                        # Até 8 s: o app desiste em 15.
                        R9C[key] = min(float(raw), 8.0)
                    elif key in ("discover", "candidate", "register", "pair"):
                        R9C[key] = raw
            elif path == "/control/remove":
                # Sessão encerrada: some da lista ao vivo (prova do foco da aba que some).
                SESSIONS.pop(query["name"][0], None)
                bump()
            elif path == "/control/reset":
                SESSIONS.clear()
                SESSIONS.update(build())
                LOG.clear()
                bump()
            self.send_json({"mode": MODE, "log": LOG if path == "/control/log" else len(LOG)})

    def do_GET(self):
        url = urlparse(self.path)
        path, query = url.path, parse_qs(url.query)
        if path.startswith("/control/"):
            self.control(path, query)
            return
        if not self.authorized():
            return
        if path in ("/api/credenciais", "/api/engines", "/api/harness/codex/integracao", "/api/fs/roots") \
                or path.startswith(("/api/conta-estado/", "/api/codex-contas")):
            record("GET", self.path, None)
            if not accounts.handle_get(self, path, query):
                self.send_json({"detail": "not found"}, 404)
            return
        if path in ("/api/tts/voices", "/api/tts/saldo"):
            record("GET", self.path, None)
            voices = path.endswith("voices")
            with LOCK:
                mode, delay = R8["voices" if voices else "usage"], R8["delay"]
            time.sleep(delay)
            if mode == "500":
                what = "as vozes" if voices else "o consumo"
                self.send_json({"detail": f"ElevenLabs recusou ler {what} (sintético)"}, 502)
            elif voices:
                self.send_json({"voices": [] if mode == "empty" else R8_VOICES})
            else:
                self.send_json({"usados": 12345, "limite": 100000})
            return
        if path == "/api/alcance":
            record("GET", self.path, None)
            with LOCK:
                mode, delay = R9["reach"], R9["reach_delay"]
            time.sleep(delay)
            if mode == "500":
                self.send_json(fail("erro_sintetico", "não consegui medir os endereços (sintético)"), 500)
            else:
                self.send_json(R9_REACH[mode])
            return
        if path == "/api/peers/descobrir":
            record("GET", self.path, None)
            with LOCK:
                mode, delay, candidate = R9C["discover"], R9C["discover_delay"], R9C["candidate"]
            time.sleep(delay)
            if mode == "drop":
                self.close_connection = True
                self.connection.shutdown(2)
            elif mode == "500":
                self.send_json(fail("descoberta_sem_tailscale", "tailscale não respondeu (sintético)"), 503)
            else:
                # A segunda já está no peers.json: a tela não a oferece de novo.
                self.send_json([] if mode == "empty" else [
                    {"nome": "vizinho", "base_url": candidate or "http://192.0.2.40:8765", "hosts": ["vizinho", "192.0.2.40"]},
                    {"nome": "casa", "base_url": "https://casa.sintetico.test", "hosts": ["casa"]}])
            return
        if path == "/api/alcance/pareamento":
            record("GET", self.path, None)
            kind = query.get("endereco", [""])[0]
            with LOCK:
                mode, delay = R9C["pair"], R9C["pair_delay"]
                address = next((e["url"] for e in R9_REACH.get(R9["reach"], {}).get("enderecos", [])
                                if e["tipo"] == kind and e["estado"] == "ok"), None)
            time.sleep(delay)
            if mode == "drop":
                self.close_connection = True
                self.connection.shutdown(2)
            elif mode == "500":
                self.send_json(fail("erro_sintetico", "não consegui gerar o pareamento (sintético)"), 500)
            elif address is None:
                self.send_json(fail("alcance_endereco_desconhecido", "candidato de pareamento desconhecido"), 404)
            else:
                self.send_json({"url": f"{address}/?codigo=sintetico-{kind}", "qr_svg": synthetic_qr(kind)})
            return
        if path == "/api/peers/identificador":
            record("GET", self.path, None)
            with LOCK:
                mode, value = R9["id_load"], R9["id"]
            if mode == "500":
                self.send_json(fail("erro_sintetico", "não consegui ler o identificador (sintético)"), 500)
            else:
                self.send_json({"identificador": value})
            return
        if path == "/api/peers":
            record("GET", self.path, None)
            with LOCK:
                mode, delay = R9B["load"], R9B["load_delay"]
            time.sleep(delay)
            if mode == "500":
                self.send_json(fail("erro_sintetico", "não consegui ler o peers.json (sintético)"), 500)
            else:
                self.send_json(self.r9b_list())
            return
        if path == "/api/peers/check":
            record("GET", self.path, None)
            pid = query.get("id", [""])[0]
            with LOCK:
                mode, delay = R9B["check"].get(pid, "ok"), R9B["check_delay"]
            time.sleep(delay)
            if mode == "500":
                self.send_json(fail("erro_sintetico", "o teste da máquina falhou (sintético)"), 500)
            else:
                self.send_json({"estado": mode, "identificador": "vizinho" if mode == "estranho" else (pid if mode == "ok" else ""),
                                "motivo": "" if mode == "ok" else "sintético", "tempo_ms": 18.4 if mode == "ok" else None})
            return
        if path == "/api/config":
            record("GET", self.path, None)
            with LOCK:
                mode, delay, value = R6["load"], R6["load_delay"], R6["shortcuts"]
                if mode == "ok":
                    mode, delay = R7["load"], max(delay, R7["load_delay"])
                fields = r7_fields()
            time.sleep(delay)
            if mode == "drop":
                self.close_connection = True
                self.connection.shutdown(2)
            elif mode == "500":
                self.send_json(fail("erro_sintetico", "leitura da config falhou (sintético)"), 500)
            else:
                self.send_json(r7_config(fields, value))
            return
        if path == "/api/push/settings":
            record("GET", self.path, None)
            with LOCK:
                mode, delay, quiet = R7["quiet_load"], R7["quiet_delay"], R7["quiet"]
            time.sleep(delay)
            if mode == "500":
                self.send_json(fail("erro_sintetico", "leitura das horas silenciosas falhou (sintético)"), 500)
            else:
                self.send_json({"muted": [], "quiet_hours": quiet})
            return
        if path == "/api/cotacao":
            record("GET", self.path, None)
            with LOCK:
                rate, status, delay = R4["rate"], R4["rate_status"], R4["rate_delay"]
            time.sleep(delay)
            if status != 200:
                self.send_json(fail("erro_sintetico", "cotação indisponível"), status)
            else:
                self.send_json({"usd_brl": rate})
            return
        if path == "/api/diag":
            record("GET", self.path, None)
            with LOCK:
                mode, delay = R4["diag"], R4["diag_delay"]
            time.sleep(delay)
            if mode in ("404", "500"):
                self.send_json({"detail": "Not Found" if mode == "404" else "diário ilegível (sintético)"}, int(mode))
            elif mode == "empty":
                self.send_json({"dias": 0, "bytes": 0, "arquivos": [], "dias_guardados": 7, "ultimas": []})
            else:
                self.send_json({"dias": 2, "bytes": 184_320, "arquivos": ["uso-2026-09-23.jsonl", "uso-2026-09-24.jsonl"],
                                "dias_guardados": 7, "ultimas": DIAG_LINES})
            return
        if path == "/api/diag/arquivo":
            record("GET", self.path, None)
            with LOCK:
                file_status = R4["diag_file"]
            if file_status != 200:
                self.send_json(fail("erro_sintetico", "não consegui ler o diário (sintético)"), file_status)
                return
            data = ("# diário SINTÉTICO da fixture parity_session_fixture\n"
                    + "".join(json.dumps(line, ensure_ascii=False) + "\n" for line in reversed(DIAG_LINES))).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/x-ndjson")
            self.send_header("Content-Disposition", 'attachment; filename="hangar-uso.jsonl"')
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if path == "/api/atualizacao":
            record("GET", self.path, None)
            with LOCK:
                offline, delay = time.time() < R4["offline_until"], R4["about_delay"]
                behind = R4["behind"]
                body = {"versoes": {"repo": UPDATE["repo"], "backend": UPDATE["backend"]},
                        "versao_legivel": {"repo": UPDATE["repo"], "backend": UPDATE["backend"], "remoto": "2026.09.24-def5678"},
                        "atras": behind, "atualizacao_disponivel": behind > 0, "mudancas": [], "passos": [], "pre_voo": {"pode": True},
                        "estado": dict(UPDATE["estado"])}
            if offline:
                # Servidor "reiniciando": a conexão cai sem resposta.
                self.close_connection = True
                self.connection.shutdown(2)
                return
            time.sleep(delay if "procurar" not in query else max(delay, 1.5))
            self.send_json(body)
            return
        if path == "/api/desktop/palette":
            record("GET", self.path, None)
            with LOCK:
                status, dark, delay = PALETTE["status"], PALETTE["escuro"], PALETTE["delay"]
            time.sleep(delay)
            if status != 200:
                self.send_json({"detail": {"code": "erro_sem_paleta", "msg": "sem paleta"}}, status)
            else:
                self.send_json({"escuro": dark, "cores": PALETTE_DARK if dark else PALETTE_LIGHT})
            return
        if path == "/api/desktop/wallpaper":
            record("GET", self.path, None)
            with LOCK:
                status, file = WALLPAPER["status"], WALLPAPER["path"]
            if status != 200 or not file:
                self.send_json({"detail": {"code": "erro_sem_papel_de_parede", "msg": "sem papel de parede"}}, status if status != 200 else 404)
                return
            with open(file, "rb") as f:
                data = f.read()
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)
            return
        parts = [unquote(p) for p in path.strip("/").split("/")]
        name = parts[2] if len(parts) > 2 else None
        action = "/".join(parts[3:])
        if path == "/api/providers":
            self.send_json({p: {"disponivel": True, "motivo": None} for p in ("claude", "codex", "pi", "kimi", "omp")})
            return
        if path == "/api/model-options" and query.get("provider", [""])[0] == "codex":
            # Catálogo como o de criação: só o Astra anuncia o tier priority.
            self.send_json({"kind": "codex", "reduced": False, "models": [
                {"id": "gpt-6-astra", "name": "GPT-6-Astra", "desc": "", "efforts": ["low", "medium", "high"], "default_effort": "medium",
                 "service_tiers": [{"id": "priority", "name": "Fast"}], "default_service_tier": None, "additional_speed_tiers": []},
                {"id": "gpt-6-luna", "name": "GPT-6-Luna", "desc": "", "efforts": ["low", "medium"], "default_effort": "low",
                 "service_tiers": [], "default_service_tier": None, "additional_speed_tiers": []}]})
            return
        if path == "/api/sessions":
            with LOCK:
                self.send_json([s["info"] for s in SESSIONS.values()])
            return
        if path == "/api/sessions/events":
            self.stream_list()
            return
        s = SESSIONS.get(name)
        if s is None:
            self.send_json({"detail": "not found"}, 404)
            return
        if action in ("history", "events") and not s["info"]["jsonl"]:
            self.send_json(fail("erro_sem_transcript", "sessão sem transcript"), 404)
            return
        if action == "history":
            with LOCK:
                self.send_json(s["events"])
        elif action == "events":
            self.stream_session(name)
        elif action == "commands":
            self.send_json([{"name": "compact", "display": "/compact", "description": "Compacta", "argumentHint": "[instruções]", "source": "builtin", "destructive": False}])
        else:
            record("GET", self.path, None)
            self.read(s, action, query)

    def read(self, s, action, query):
        provider = s["info"]["provider"]
        if MODE["only"] == action and action != "cost":
            mode, MODE["next"], MODE["only"] = MODE["next"], "ok", None
            if mode == "empty":
                return self.send_json({"files": [], "models": [], "modes": []})
            if mode in ("409", "503"):
                return self.send_json(fail("erro_sintetico", "leitura recusada"), int(mode))
        if action == "cost":
            if provider != "codex":
                return self.send_json({"detail": "not found"}, 404)
            if MODE["next"] == "503" and MODE["only"] == "cost":
                MODE["next"] = "ok"
                return self.send_json(fail("erro_sintetico", "custo indisponível agora"), 503)
            return self.send_json({"cost_usd": 1.2345, "missing_models": [], "has_usage": True})
        if action == "git/files":
            return self.send_json({"files": [
                {"path": "src/status.rs", "code": "A ", "staged": False, "added": 30, "removed": 0},
                {"path": "src/app.rs", "code": " M", "staged": False, "added": 10, "removed": 6},
                {"path": "docs/nota.md", "code": " M", "staged": False, "added": 2, "removed": 1}], "sequencer": None})
        if action == "plan-preview":
            if provider != "claude" or s["info"]["headless"]:
                return self.send_json(None)
            if query.get("content", ["false"])[0] == "true":
                return self.send_json({"name": "troca-do-parser", "path": "/synthetic/plans/troca-do-parser.md", "markdown": PLAN})
            return self.send_json({"name": "troca-do-parser", "path": "/synthetic/plans/troca-do-parser.md"})
        if action == "model/options":
            # `active` do picker real envelhece: fica no Opus mesmo depois da troca.
            models = [("opus", "Opus 5.5", "Mais capaz"), ("sonnet", "Sonnet 5", "Equilíbrio"), ("haiku", "Haiku 4.5", "Rápido")]
            return self.send_json({"kind": "claude", "engine": None, "effort": "high",
                                   "models": [{"id": i, "name": n, "desc": d, "active": i == "opus"} for i, n, d in models]})
        if action == "permission-modes":
            if query.get("sondar", ["0"])[0] == "1":
                s["modes"] = list(CLAUDE_CYCLE)
                return self.send_json({"current": s["state"]["claude_permission_mode"], "modes": s["modes"], "sondavel": True,
                                       "previous_non_plan": s["state"]["claude_previous_non_plan"], "restaurado": True})
            return self.send_json({"current": s["state"]["claude_permission_mode"], "modes": s["modes"],
                                   "sondavel": not s["info"]["headless"], "previous_non_plan": s["state"]["claude_previous_non_plan"]})
        if action == "models":
            c = s["codex"]
            return self.send_json({"models": [
                {"model": "gpt-6-astra", "displayName": "GPT-6 Astra", "description": "Padrão", "defaultEffort": "medium",
                 "serviceTiers": [{"id": "priority", "name": "Fast"}], "defaultServiceTier": "default",
                 "efforts": [{"value": v, "description": ""} for v in ("low", "medium", "high")]},
                {"model": "gpt-6-luna", "displayName": "GPT-6 Luna", "description": "Rápido", "defaultEffort": "low",
                 "efforts": [{"value": v, "description": ""} for v in ("low", "medium")]}], "current": dict(c)})
        if action == "codex-permissions":
            names = ["Ask for approval", "Approve for me", "Full Access"]
            return self.send_json({"modes": [{"numero": i + 1, "nome": n, "desc": "", "cursor": False, "atual": n == s["permission"]} for i, n in enumerate(names)],
                                   "current": s["permission"]})
        if action == "pi/models":
            p = s["pi"]
            return self.send_json({"models": [{"provider": "cline-pass", "id": "kimi-k3", "name": "Kimi K3"}, {"provider": "cline-pass", "id": "glm-5", "name": "GLM 5"}],
                                   "current": {"provider": p["provider"], "id": p["id"]}, "thinking": p["thinking"], "levels": ["off", "low", "medium", "high"]})
        if action == "kimi/models":
            # Nomes do ~/.kimi-code/config.toml real, inclusive os que contêm outro nome.
            return self.send_json({"models": [{"alias": a, "provider": pr, "id": a, "name": n, "context_length": c, "efforts": e, "default_effort": "high"}
                                              for a, pr, n, c, e in KIMI_MODELS],
                                   "default": "k3"})
        self.send_json({"detail": "not found"}, 404)

    def stream_list(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        try:
            seen = -1
            while True:
                with LOCK:
                    if VERSION["n"] != seen:
                        seen = VERSION["n"]
                        self.frame("sessions", [s["info"] for s in SESSIONS.values()])
                    else:
                        self.frame("ping", {})
                time.sleep(1)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def stream_session(self, name):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        seen, sent = -1, set()
        try:
            while True:
                with LOCK:
                    s = SESSIONS.get(name)
                    frames = [("ping", {}, None)]
                    if s is not None and VERSION["n"] != seen:
                        seen = VERSION["n"]
                        frames = [("state", {"session": name, **s["state"]}, None), ("ask_question", None, None)]
                        if s.get("stats"):
                            frames.append(("stats", s["stats"], None))
                        for event in s["events"]:
                            if event["id"].startswith("live-") and event["id"] not in sent:
                                sent.add(event["id"])
                                frames.append(("message", event, f"fixture:{event['id']}"))
                for kind, body, eid in frames:
                    self.frame(kind, body, eid)
                time.sleep(0.3)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_PUT(self):
        url = urlparse(self.path)
        length = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(length)) if length else None
        record("PUT", self.path, body)
        if not self.authorized():
            return
        if url.path == "/api/peers/identificador":
            value = (body or {}).get("identificador") or ""
            with LOCK:
                mode = R9["id_save"]
            if mode == "500":
                self.send_json(fail("erro_sintetico", "não consegui gravar o .env (sintético)"), 500)
            elif value and not R9_ID.fullmatch(value):
                self.send_json(fail("peers_id_invalido", f"identificador invalido: {value!r} (use minusculas, numeros e hifen)"), 400)
            else:
                with LOCK:
                    R9["id"] = value
                self.send_json({"identificador": value})
            return
        match = re.fullmatch(r"/api/peers/([^/]+)/enabled", url.path)
        if match:
            self.r9b_write("save", match.group(1), lambda p: p.update(enabled=(body or {}).get("enabled") is not False))
            return
        if not accounts.handle_put(self, url.path, body):
            self.send_json({"detail": "not found"}, 404)

    def do_DELETE(self):
        url = urlparse(self.path)
        record("DELETE", self.path, None)
        if not self.authorized():
            return
        match = re.fullmatch(r"/api/peers/([^/]+)", url.path)
        if match:
            self.r9b_write("remove", match.group(1), lambda p: R9B["peers"].remove(p))
            return
        if not accounts.handle_delete(self, url.path):
            self.send_json({"detail": "not found"}, 404)

    def r9b_list(self):
        """A lista como o backend devolve: token só mascarado (nenhum token de outra máquina existe aqui)."""
        return [{**p, "token": "••••0000"} for p in sorted(R9B["peers"], key=lambda p: p["id"])]

    def r9b_write(self, kind, pid, change):
        """PUT enabled / DELETE de um peer sintético: falha pelo modo (500 ou 404) ou muda a lista e a devolve, como o backend."""
        with LOCK:
            mode, delay = R9B[kind], R9B["save_delay"]
        time.sleep(delay)
        with LOCK:
            peer = next((p for p in R9B["peers"] if p["id"] == pid), None)
            if mode == "drop":
                self.close_connection = True
                self.connection.shutdown(2)
            elif mode == "500":
                what = "gravar" if kind == "save" else "remover"
                self.send_json(fail("erro_sintetico", f"não consegui {what} no peers.json (sintético)"), 500)
            elif mode == "404" or peer is None:
                self.send_json(fail("peers_desconhecido", f"peer {pid!r} desconhecido"), 404)
            else:
                change(peer)
                self.send_json(self.r9b_list())

    def register_peer(self, body):
        """POST /api/peers (upsert, como o backend): falha pelo modo ou grava id e endereço e devolve a lista mascarada."""
        with LOCK:
            mode, delay = R9C["register"], R9C["register_delay"]
        time.sleep(delay)
        pid, base = body.get("id") or "", body.get("base_url") or ""
        if mode == "drop":
            self.close_connection = True
            self.connection.shutdown(2)
        elif mode == "500":
            self.send_json(fail("erro_sintetico", "não consegui gravar no peers.json (sintético)"), 500)
        elif not R9_ID.fullmatch(pid) or not base:
            self.send_json(fail("peers_registro_invalido", "identificador ou endereço inválido"), 400)
        else:
            with LOCK:
                R9B["peers"] = [p for p in R9B["peers"] if p["id"] != pid] + [{"id": pid, "base_url": base}]
            self.send_json(self.r9b_list())

    def save_shortcuts(self, value):
        """POST /api/config {"shortcuts": <json|null>}: grava na memória (null apaga o override) ou falha pelo modo."""
        with LOCK:
            mode, delay = R6["save"], R6["save_delay"]
        time.sleep(delay)
        if mode == "422" or (value is not None and not isinstance(value, str)):
            self.send_json({"detail": "shortcuts: item 2 sem rótulo (sintético)"}, 422)
            return
        if mode == "500":
            self.send_json(fail("erro_sintetico", "gravação da config falhou (sintético)"), 500)
            return
        with LOCK:
            R6["shortcuts"] = value or ""
        if mode == "drop":
            self.close_connection = True
            self.connection.shutdown(2)
            return
        self.send_json({"campos": {"shortcuts": {"valor": value or ""}}})

    def save_r7(self, body):
        """POST /api/config com campos da R7: coage como o backend (texto de número vira int), grava e devolve os campos."""
        with LOCK:
            mode, delay = R7["save"], R7["save_delay"]
        time.sleep(delay)
        changes, removed = {}, set()
        for key, value in body.items():
            if key not in R7_TYPES:
                continue
            if value is None:
                removed.add(key)
                continue
            if key == "ditado_estilo" and value not in ("limpar", "prosa", "briefing"):
                self.send_json({"detail": f"ditado_estilo: '{value}' nao existe. Use um de: limpar, prosa, briefing."}, 400)
                return
            if R7_TYPES[key] is int:
                try:
                    value = int(str(value).strip())
                except ValueError:
                    self.send_json({"detail": f"{key}: esperado número (sintético)"}, 400)
                    return
            # Como runtime_config.aplicar: a máscara (ou vazio) devolvida sobre uma chave guardada não a troca.
            if key in R7_SECRETS and str(value).strip() in {r7_mask(R7["values"][key]), ""} and R7["values"][key]:
                continue
            # As recusas do _coagir do backend, com o mesmo texto.
            if key == "editor" and any(c in str(value) for c in "/\\"):
                self.send_json({"detail": "editor: use o nome do binario (ex: code), sem caminho"}, 400)
                return
            bad = [p.strip() for p in str(value).split(",") if p.strip() and not (p.strip().startswith("/synthetic/") or os.path.isdir(p.strip()))]
            if key == "scan_roots" and bad:
                self.send_json({"detail": f"scan_roots: '{bad[0]}' nao e um diretorio nesta maquina"}, 400)
                return
            loose = [p.strip() for p in str(value).split(",") if p.strip() and not p.strip().startswith(("http://", "https://"))]
            if key == "term_origins" and loose:
                self.send_json({"detail": f"term_origins: '{loose[0]}' precisa comecar com http:// ou https://"}, 400)
                return
            changes[key] = value
        # O backend recusa validação com 400 (`patch_config`); o modo mantém o nome da R6.
        if mode == "422":
            self.send_json({"detail": "stall_seconds: valor recusado (sintético)"}, 400)
            return
        if mode == "500":
            self.send_json(fail("erro_sintetico", "gravação da config falhou (sintético)"), 500)
            return
        with LOCK:
            R7["values"].update(changes)
            R7["edited"].update(changes)
            for key in removed:
                R7["values"][key] = R7_ENV_VALUES.get(key, "" if R7_TYPES[key] is str else R7["values"][key])
                R7["edited"].discard(key)
            fields = r7_fields()
        if mode == "drop":
            self.close_connection = True
            self.connection.shutdown(2)
            return
        # Como o backend: o POST devolve campos e só leitura, sem as variáveis do .env.
        self.send_json({k: v for k, v in r7_config(fields, R6["shortcuts"]).items() if k != "variaveis_env"})

    def save_quiet(self, body):
        """POST /api/push/quiet-hours: HH:MM nos dois liga a janela; qualquer um vazio desliga (como push.set_quiet_hours)."""
        with LOCK:
            mode, delay = R7["quiet_save"], R7["quiet_delay"]
        time.sleep(delay)
        start, end = (body or {}).get("start"), (body or {}).get("end")
        valid = re.compile(r"^([01]\d|2[0-3]):[0-5]\d$")
        if mode == "422" or (start and end and not (valid.match(start) and valid.match(end))):
            self.send_json({"detail": "horario invalido (use HH:MM)"}, 422)
            return
        if mode == "500":
            self.send_json(fail("erro_sintetico", "gravação das horas silenciosas falhou (sintético)"), 500)
            return
        with LOCK:
            R7["quiet"] = {"start": start, "end": end} if start and end else None
        self.send_json({"ok": True})

    def do_POST(self):
        url = urlparse(self.path)
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b""
        parts = [unquote(p) for p in url.path.strip("/").split("/")]
        action = "/".join(parts[3:])
        body = json.loads(raw) if raw else None
        # O código do login não vai para o registro: só o tamanho, no log da fixture de contas.
        record("POST", self.path, {"codigo": "…"} if url.path.endswith("/login/codigo") else body)
        if not self.authorized():
            return
        if accounts.handle_post(self, url.path, body):
            return
        if url.path == "/api/sessions":
            self.create_session(body or {})
            return
        if url.path == "/api/peers":
            self.register_peer(body or {})
            return
        if url.path == "/api/config" and "shortcuts" in (body or {}):
            self.save_shortcuts(body["shortcuts"])
            return
        if url.path == "/api/config":
            self.save_r7(body or {})
            return
        if url.path == "/api/push/quiet-hours":
            self.save_quiet(body)
            return
        if url.path == "/api/atualizacao/reiniciar":
            with LOCK:
                mode = R9["restart"]
                R9["pid"] += 1
                pid = R9["pid"]
            if mode == "409":
                self.send_json(fail("erro_reinicio_indisponivel", "esta maquina nao reinicia sozinha (topologia manual)"), 409)
                return
            if mode == "drop":
                self.close_connection = True
                self.connection.shutdown(2)
                return
            # "never": aceita e nunca chega a `pronto` com este pid (o app desiste em 2 minutos).
            if mode != "never":
                threading.Thread(target=restart_walk, args=(pid, mode == "fail"), daemon=True).start()
            self.send_json({"ok": True, "pid": pid})
            return
        if url.path == "/api/atualizacao/iniciar":
            with LOCK:
                mode = R4["update"]
                running = UPDATE["estado"].get("fase") == "rodando"
            if mode == "409" or running:
                self.send_json(fail("erro_atualizacao_branch", "este checkout esta na branch mobile-expo, nao na main"), 409)
                return
            with LOCK:
                UPDATE["estado"] = {"fase": "rodando", "passo": 0, "total": len(UPDATE_STEPS), "texto": "Preparando",
                                    "ts": time.strftime("%Y-%m-%dT%H:%M:%S-03:00")}
            threading.Thread(target=update_walk, args=(mode == "fail", mode == "avisos"), daemon=True).start()
            if mode == "drop":
                # Pedido aceito, resposta perdida: o app não sabe se começou.
                self.close_connection = True
                self.connection.shutdown(2)
                return
            self.send_json({"ok": True, "pid": 0})
            return
        with LOCK:
            if MODE["only"] and MODE["only"] != action:
                mode = "ok"
            else:
                mode, MODE["next"], MODE["only"] = MODE["next"], "ok", None
        if mode == "drop":
            self.close_connection = True
            self.connection.shutdown(2)
            return
        if mode == "slow":
            time.sleep(6)
        if mode in ("409", "503"):
            detail = {"409": "a sessão recusou agora", "503": "serviço indisponível"}[mode]
            self.send_json(fail("erro_sintetico", detail), int(mode))
            return
        with LOCK:
            s = SESSIONS.get(parts[2])
            if s is None:
                self.send_json({"detail": "sessão não encontrada"}, 404)
                return
            status, reply = self.apply(s, action, body)
            bump()
        self.send_json(reply, status)

    def create_session(self, body):
        """Sessão Codex nova (R5c2, "Abrir sessão e aprovar"): nasce perguntando pelos hooks, como o Codex faz."""
        name, mode = body.get("name", ""), accounts.MODE["session"]
        if mode == "500":
            self.send_json(fail("erro_sintetico", "não consegui criar a sessão (sintético)"), 500)
            return
        with LOCK:
            exists = name in SESSIONS
            if not exists:
                SESSIONS[name] = {
                    "info": info(name, body.get("provider", "codex"), jsonl=False, state="awaiting_input",
                                 question="Aprovar os hooks desta conta?", options=["Sim, aprovar", "Não, sair"]),
                    "state": state("awaiting_input"), "events": [], "stats": None,
                }
                SESSIONS[name]["info"]["cwd"] = body.get("cwd")
                bump()
        if exists or mode == "409":
            self.send_json(fail("erro_sessao_existe", "409: sessão já existe"), 409)
        else:
            self.send_json({"ok": True, "name": name})

    def apply(self, s, action, body):
        st = s["state"]
        if action == "input":
            later(1.0, lambda: s["events"].append(msg("user_msg", f"live-{len(LOG)}", body["text"])))
            return 200, {"ok": True, "delivered": True}
        if action == "permission-mode":
            mode = body.get("mode")
            st["claude_permission_mode"] = mode
            if mode != "plan":
                st["claude_previous_non_plan"] = mode
            return 200, {"mode": mode, "current": mode, "previous_non_plan": st["claude_previous_non_plan"]}
        if action == "model-effort":
            if body.get("model"):
                name = {"opus": "Opus 5.5", "sonnet": "Sonnet 5", "haiku": "Haiku 4.5"}[body["model"]]
                # A linha de status alcança a troca um pouco depois, como no pane real.
                later(2.0, lambda: st.update(status_line=re.sub(r"🤖 [^(│]+", "🤖 " + name.replace(" ", "") + " ", st["status_line"], count=1)))
            if body.get("effort"):
                later(2.0, lambda: st.update(status_line=re.sub(r"\([^)]*\)", f"({body['effort']})", st["status_line"], count=1)))
            return 200, {"ok": True, "scope": "session", "result": None}
        if action == "model":
            s["codex"].update(model=body["model"], effort=body.get("effort", s["codex"]["effort"]))
            return 200, {"ok": True}
        if action == "service-tier":
            tier = body.get("service_tier")
            if tier not in ("default", "priority") or (tier == "priority" and s["codex"]["model"] != "gpt-6-astra"):
                return 409, fail("erro_codex_controle", "Fast indisponível")
            s["codex"]["service_tier"] = st["codex_service_tier"] = tier
            s["info"]["codex_service_tier"] = tier
            return 200, {"ok": True, "service_tier": tier}
        if action == "codex/mode":
            s["codex"]["mode"] = body["mode"]
            st["codex_mode"] = body["mode"]
            return 200, dict(s["codex"])
        if action == "codex-permissions":
            s["permission"] = body["mode"]
            return 200, {"current": body["mode"]}
        if action == "pi/model":
            p = s["pi"]
            if body.get("model"):
                p.update(provider=body["provider"], id=body["model"])
            if body.get("effort"):
                p["thinking"] = body["effort"]
            names = {"kimi-k3": "Kimi K3", "glm-5": "GLM 5"}
            return 200, {"ok": True, "current": {"provider": p["provider"], "id": p["id"], "name": names[p["id"]]}, "thinking": p["thinking"], "levels": ["off", "low", "medium", "high"]}
        if action == "kimi/model":
            if body.get("model"):
                name = {a: n for a, _, n, _, _ in KIMI_MODELS}[body["model"]]
                s["kimi"]["model"] = name
                later(2.0, lambda: st.update(status_line=re.sub(r"🤖 [^(│]+", "🤖 " + name + " ", st["status_line"], count=1)))
            if body.get("effort"):
                s["kimi"]["effort"] = body["effort"]
            return 200, {"ok": True, "current": {"alias": body.get("model"), "name": s["kimi"]["model"]}, "effort": s["kimi"]["effort"], "result": None}
        if action == "git/diff":
            return 200, {"path": body["path"], "diff": f"--- a/{body['path']}\n+++ b/{body['path']}\n@@ -1,2 +1,3 @@\n linha\n-velha\n+nova\n+outra", "truncated": False}
        if action == "shortcut-shell":
            return 202, {"ok": True}
        if action == "recarregar":
            if st["state"] != "idle":
                return 409, fail("erro_sessao_trabalhando", "a sessão está trabalhando")
            st["recarregar_motivo"] = None
            return 200, {"ok": True}
        if action == "select":
            if st["state"] != "awaiting_input":
                return 409, fail("erro_sem_menu", "nenhum menu aberto")
            s["info"].update(state="working", question=None, options=None, label="Abrindo a conversa")
            st["state"] = "working"
            later(3.0, lambda: s["info"].update(jsonl=f"/synthetic/{s['info']['name']}.jsonl", state="idle", label=None))
            return 200, {"ok": True}
        return 404, {"detail": "rota sintética desconhecida"}


server = ThreadingHTTPServer(("127.0.0.1", int(os.environ.get("PARITY_SESSION_PORT", "0"))), Handler)
print(f"Fixture URL: http://127.0.0.1:{server.server_port}", flush=True)
try:
    server.serve_forever()
except KeyboardInterrupt:
    pass
finally:
    server.server_close()
