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
import re
import secrets
import shutil
import struct
import threading
import time
import zlib
from datetime import datetime, timedelta, timezone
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


def footer_rows(scene):
    """A lista das cenas do rodapé: a conversa com cota lida; na completa, em grupo de três; na sem git, só com a pasta."""
    rows = home()
    for row in rows:
        if row["name"] == TALK_SESSION:
            row["status_line"] = FOOTER_LINE if scene in ("talk-full", "talk-plain") else FOOTER_LINE.replace(" 172k/200k", "")
            row["context"] = {"used": 418_000, "window": 1_000_000, "compact_at": 187_000 if scene in ("talk-full", "talk-plain") else 517_000}
            if scene == "talk-plain":
                row.update(cwd="/fixture/anotacoes", branch=None, git_ahead=None, git_added=None, git_removed=None)
        if scene == "talk-full" and row["name"] in FOOTER_TEAM:
            row.update(pair_gid="grupo-pacote", pair_task="Pacote do Windows", pair_peers=[m for m in FOOTER_TEAM if m != row["name"]])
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


# A folha única: tema, painéis e navegação de cada cena; as duas de conversa mostram a moldura em volta dela.
REPO = Path(__file__).resolve().parents[2]
SHEET = {"folha-colada": ("claro", "attached", "sidebar"), "folha-solta": ("claro", "floating", "sidebar"), "folha-abas": ("claro", "attached", "bottom_tabs"),
         "folha-conversa": ("claro", "attached", "sidebar"), "folha-conversa-solta": ("claro", "floating", "sidebar"),
         "folha-claude": ("claude", "attached", "bottom_tabs"), "folha-escuro": ("dark", "attached", "sidebar"),
         "divisorias": ("claro", "attached", "sidebar"), "divisorias-solta": ("claro", "floating", "sidebar"),
         "divisorias-conversa": ("claro", "attached", "sidebar"), "divisorias-escuro": ("dark", "attached", "sidebar")}
# A conversa com blocos de trabalho: tema, modo e painéis de cada cena.
TALK = {"claro": ("claro", "light", "attached"), "escuro": ("classic", "dark", "attached"), "claude": ("claude", "light", "attached"), "dark": ("dark", "dark", "attached"),
        "solta": ("claro", "light", "floating"), "rodando": ("claro", "light", "attached"), "grupo": ("claro", "light", "attached")}
TALK_SESSION = "conferir-ci-e-pacotes-da-main"
# O rodapé da conversa e a caixa de mensagem: a cena, o tema e, na estreita, a coluna de leitura mais curta.
FOOTER = {"normal": ("talk-quiet", "claro", "light", {}), "tudo": ("talk-full", "claro", "light", {}), "estreito": ("talk-full", "claro", "light", {"column": 60}),
          "sem-git": ("talk-plain", "claro", "light", {}), "escuro": ("talk-full", "classic", "dark", {}),
          "contexto": ("talk-quiet", "claro", "light", {}), "contexto-acabando": ("talk-full", "claro", "light", {}), "contexto-vencido": ("talk-stale", "claro", "light", {}),
          "contexto-escuro": ("talk-quiet", "classic", "dark", {})}
FOOTER_SCENES = ("talk-quiet", "talk-full", "talk-plain", "talk-stale")
FOOTER_AGE = {"talk-full": 3150, "talk-stale": 4000}
FOOTER_STATS = {"turns": 19, "steps": 1889, "in_tok": 60_300_000, "out_tok": 367_000, "llm_ms": 2_964_000, "tool_ms": 8_940_000, "tok_s": 124, "cache_pct": 96,
                "cache_read_tok": 57_800_000, "ttft_ms": 5700, "tok_s_now": 127, "tok_s_recent": 132, "tok_s_exact": True}
FOOTER_LINE = "🤖 Opus5 (high✦) │ 💬 20k/1k 172k/200k │ ⚡5h:34% ↺54m 📅7d:12% ↺seg 14h │ 💵 $4.20"
FOOTER_TEAM = [TALK_SESSION, "migrar-npm-para-bun", "revisar-textos-do-site"]
FOOTER_REVIEW = {"provider": "github", "host": "github.com", "repo": "loja/site", "number": 88, "url": "https://github.com/loja/site/pull/88", "title": "Assinar o pacote do Windows",
                 "author": "loja", "mine": True, "state": "open", "source": "fix/macos-server-tests", "target": "main", "pipeline": "success", "open_threads": 2}
FOOTER_ARTIFACTS = [{"id": f"loja{n}", "url": f"https://claude.ai/artifact/loja{n}", "title": title, "version": "1"} for n, title in enumerate(["Relatório do pacote", "Tabela dos testes"])]
FOOTER_ALERT = {"plugin": "ppc", "id": "servico", "kind": "alert", "severity": "warn", "label": "PPC", "title": "Um serviço parou", "dismissed": True, "updated_at": NOW - 300,
                "items": [{"title": "O índice da busca não responde", "severity": "warn"}]}
# O painel lateral: a cena, o tema e a largura dele.
PANEL = {"pr": ("panel-pr", "claro", "light", 516), "bloqueado": ("panel-blocked", "claro", "light", 516), "ticket": ("panel-ticket", "claro", "light", 516),
         "parada": ("panel-idle", "claro", "light", 516), "estreito": ("panel-pr", "claro", "light", 300), "estreito-bloqueado": ("panel-blocked", "claro", "light", 300),
         "escuro": ("panel-pr", "classic", "dark", 516), "escuro-bloqueado": ("panel-blocked", "classic", "dark", 516), "claude": ("panel-ticket", "claude", "light", 516),
         "falha": ("panel-fail", "claro", "light", 516), "acoes": ("panel-pr", "claro", "light", 516), "acoes-estreito": ("panel-pr", "classic", "dark", 300),
         "minimo": ("panel-pr", "claro", "light", 240), "leitura": ("panel-guest", "claro", "light", 516)}
PANEL_SHORTCUTS = [
    {"id": "auto", "type": "send_text", "label": "Orquestrar Auto", "text": "/orquestrar-auto", "icon": "glifo:bolt"},
    {"id": "review", "type": "send_text", "label": "Revisar o código", "text": "/code-review", "icon": "glifo:star"},
    {"id": "finish", "type": "send_text", "label": "Finalizar ABC", "text": "/finalizar", "icon": "glifo:bolt"},
    {"id": "deploy", "type": "send_text", "label": "Publicar o site", "text": "/publicar", "icon": "glifo:rocket"},
    {"id": "code", "type": "shell", "label": "VS Code", "command": "code .", "icon": "glifo:bolt"},
    {"id": "test", "type": "shell", "label": "Rodar os testes", "command": "npm test", "icon": "glifo:play"},
    {"id": "logs", "type": "shell", "label": "Ver os logs da loja em produção", "command": "logs loja", "icon": "glifo:terminal"},
    *[{"id": f"i-{action}", "type": "internal", "action": action, "tile": True} for action in ("rodar", "terminal", "navegador", "modo", "anexos")]]
PANEL_JOBS = [("Testes do servidor", "success", 543), ("Pacote do Windows", "success", 412), ("Pacote do Linux", "success", 268), ("Testes da loja", "success", 97), ("Tipos", "success", 44),
              *[(f"Pacote {n}", "success", 30 + n) for n in range(14)], *[(f"Celular {n}", "skipped", None) for n in range(3)]]
USE = [("claude", 6.1, 41.8), ("codex", 2.4, 17.3), ("antigravity", 0.7, 3.9)]
PROJECTS = [("/fixture/loja", 4.3, 29.5), ("/fixture/site-loja", 2.6, 18.2), ("/fixture/api-loja", 1.5, 10.6), ("/fixture/estudos", 0.8, 4.7)]
WORK = EVENTS + [{"kind": "user_msg", "id": "u2", "text": "Agora deixa a do meio como padrão e confere se o texto ficou inteiro.", "ts": NOW - 95},
    {"kind": "tool_use", "id": "t1", "tool_use_id": "t1", "tool_name": "Read", "tool_input": {"file_path": "/fixture/loja/vozes.json"}, "ts": NOW - 80},
    {"kind": "tool_result", "id": "r1", "tool_use_id": "t1", "result": "3 vozes", "ts": NOW - 79}]


def work(prefix, at, thoughts, calls, failed=0, last=None):
    """Pensamentos e chamadas seguidos, com o tempo entre a primeira e a última; as primeiras `failed` chamadas falham."""
    out, ts = [], NOW - at
    for n in range(max(thoughts, len(calls))):
        if n < thoughts:
            out.append({"kind": "thinking", "id": f"{prefix}-p{n}", "text": "**Conferindo o pacote do Windows.** O passo de assinatura lê a versão do arquivo errado.", "ts": ts})
        if n < len(calls):
            name, value = calls[n]
            key = {"Read": "file_path", "Edit": "file_path", "Bash": "command"}[name]
            extra = {"old_string": "versao = ler(pacote)", "new_string": "versao = ler(manifesto)"} if name == "Edit" else {}
            out += [{"kind": "tool_use", "id": f"{prefix}-c{n}", "tool_use_id": f"{prefix}-c{n}", "tool_name": name, "tool_input": {key: value, **extra}, "ts": ts + 4},
                    {"kind": "tool_result", "id": f"{prefix}-r{n}", "tool_use_id": f"{prefix}-c{n}", "result": "ok", "is_error": n < failed, "ts": ts + 9}]
        ts += 12
    if last:
        out[-1]["ts"] = NOW - at + last
    return out


def helpers(at):
    tasks = ("Revisar a assinatura do pacote", "Conferir os testes no Windows")
    calls = [{"kind": "tool_use", "id": f"h{n}", "tool_use_id": f"h{n}", "tool_name": "Agent", "tool_input": {"description": task, "prompt": task, "subagent_type": "Explore"}, "ts": NOW - at}
             for n, task in enumerate(tasks)]
    return calls + [{"kind": "tool_result", "id": f"hr{n}", "tool_use_id": f"h{n}", "result": "Nenhum defeito encontrado.", "ts": NOW - at + 57} for n in range(len(tasks))]


FIXES = [("Read", "/fixture/loja/empacotar.py"), ("Edit", "/fixture/loja/empacotar.py"), ("Bash", "python -m build"), ("Edit", "/fixture/loja/assinar.py"), ("Bash", "gh run view 4821")]
TALK_EVENTS = [
    {"kind": "user_msg", "id": "t-u1", "text": "o pacote do windows quebrou na main, da uma olhada?", "ts": NOW - 900},
    *work("w1", 880, 1, FIXES[2:3], last=3),
    {"kind": "notice", "id": "t-n1", "text": "compacted", "compacted_tokens": 520_000, "ts": NOW - 860},
    *work("w2", 840, 4, FIXES, last=116), *helpers(700), *work("w3", 630, 1, []),
    {"kind": "assistant_msg", "id": "t-a1", "text": "Apliquei a correção. As duas revisões não acharam defeito, só uma condição repetida, que estou tirando antes de abrir o PR.", "ts": NOW - 620},
    *work("w4", 600, 4, FIXES * 3, failed=5, last=311),
    {"kind": "assistant_msg", "id": "t-a2", "ts": NOW - 200, "text": "O pacote do Windows já está na `main`, pelo PR #88, com o CI verde.\n\n"
        "- **Assinatura:** lia a versão do pacote antigo; agora lê do manifesto.\n- **Testes:** o caso que faltava entrou junto.\n\n"
        "**Sem conferir:** não instalei o pacote numa máquina Windows.\n\nCommit `e65edbb`, branch `fix/macos-server-tests`, `git status` limpo."},
]
TALK_RUNNING = TALK_EVENTS + [{"kind": "user_msg", "id": "t-u2", "text": "roda de novo só pra garantir", "ts": NOW - 40}, *work("w5", 35, 2, FIXES[:2]),
    {"kind": "tool_use", "id": "w5-live", "tool_use_id": "w5-live", "tool_name": "Bash", "tool_input": {"command": "gh run watch 4822"}, "ts": NOW - 13}]


def footer_events(scene):
    """A mesma conversa com o cache da última resposta: valendo, acabando ou vencido, conforme há quanto tempo ela parou."""
    old = [{**event, "ts": event["ts"] - FOOTER_AGE.get(scene, 900)} for event in TALK_EVENTS]
    return old[:-1] + [{**old[-1], "cache_read": 170_000, "cache_ttl_s": 3600}]


def iso(seconds_ago):
    return datetime.fromtimestamp(NOW - seconds_ago, timezone.utc).isoformat()


def panel_repo(name, branch, files=0, untracked=0, ahead=0, added=0, removed=0, root=None, primary=False):
    return {"root": root or f"/fixture/{name}", "name": name, "branch": branch, "files": files, "untracked": untracked, "ahead": ahead, "added": added, "removed": removed,
            "primary": primary, "dim": False}


def panel_repos(scene):
    own = {"panel-pr": panel_repo("loja", "fix/macos-server-tests", 9, 2, 1, 238, 36, primary=True), "panel-blocked": panel_repo("loja", "ABC-12", primary=True),
           "panel-ticket": panel_repo("loja", "ABC-12", 7, 3, 0, 27, 9, primary=True), "panel-idle": panel_repo("loja", "chore/bun", ahead=1, primary=True), "panel-fail": panel_repo("loja", "chore/bun", 2, 0, 0, 12, 4, primary=True),
           "panel-guest": panel_repo("loja", "chore/bun", primary=True)}[scene]
    others = [panel_repo("site", "fix/assinatura", ahead=3), panel_repo("loja", "feat/vozes", 1, 0, 1, 27, 0, root="/fixture/loja-vozes"), panel_repo("api", "ABC-12", ahead=5),
              *[panel_repo(f"limpa-{n}", "main") for n in range(4)]] if scene in ("panel-pr", "panel-blocked") else []
    return {"repos": [own, *others], "primary": own}


def panel_review(scene):
    """A revisão da branch com o detalhe: pronta, ou bloqueada por CI, atraso e uma conversa aberta."""
    if scene not in ("panel-pr", "panel-blocked"):
        return {"state": "none", "host": "github.com", "branch": "chore/bun"}
    ready = scene == "panel-pr"
    summary = {**FOOTER_REVIEW, "title": "Assinar o pacote do Windows com a versão do manifesto", "open_threads": 0} if ready else {
        **FOOTER_REVIEW, "provider": "gitlab", "host": "gitlab.example", "number": 49, "url": "https://gitlab.example/loja/site/-/merge_requests/49",
        "title": "Lista de preços por região", "source": "ABC-12", "target": "develop", "pipeline": "failed", "open_threads": 1}
    files = [{"path": f"src/{n}.py", "additions": 32, "deletions": 1} for n in range(46)] if ready else [{"path": "precos.sql", "additions": 80, "deletions": 0}, {"path": "precos.py", "additions": 4, "deletions": 3}]
    activity = [("reviewed", "coderabbitai", "", 600), ("commit", "loja", "fix(pacote): lê a versão do manifesto", 900), ("commit", "loja", "test(pacote): cobre o caso que faltava", 1500),
                ("commit", "loja", "docs: explica a assinatura", 4000), ("comment", "loja", "Pronto para revisar.", 5200)] if ready else [
        ("comment", "revisor", "**Correção rápida** | _Menor_ | a soma ignora o frete", 700), ("commit", "loja", "ABC-12", 5000), ("changed", "loja", "", 5400)]
    review = {**summary, "behind": 0 if ready else 842, "merge": {"can_merge": ready, "blockers": [] if ready else ["pipeline_failed", "threads_open", "behind"]},
              "jobs": [{"name": name, "status": status, "duration": took} for name, status, took in (PANEL_JOBS if ready else [("testes", "failed", 61), ("verificacoes", "failed", 12)])],
              "threads": [] if ready else [{"id": "t", "file": "servidor/precos/lista_por_regiao.py", "line": 178, "resolved": False, "code": "@@ -170,3 +176,3 @@\n+    total = soma(itens)",
                                            "comments": [{"author": "revisor", "body": "Correção rápida · Menor · a soma ignora o frete dos itens devolvidos", "at": iso(700), "bot": True}]}],
              "files": files, "activity": [{"kind": kind, "who": who, "text": text, "at": iso(ago)} for kind, who, text, ago in activity]}
    return {"state": "found", "host": summary["host"], "branch": summary["source"], "summary": summary, "review": review}


def panel_ticket(scene):
    """O cartão de ticket como um mod o publica: o status, a revisão, os dados e as linhas de etiquetas."""
    if scene not in ("panel-ticket", "panel-blocked"):
        return []
    review = scene == "panel-blocked"
    items = [{"label": "Ticket", "pane_id": "ticket", "badge": {"text": "Em revisão" if review else "Em desenvolvimento", "tone": "info"}},
             {"label": "MR", "detail": "49", "pane_id": "mr", "badge": {"text": "Falhou", "tone": "err"}} if review else {"label": "Nenhum MR aberto"}]
    card = {"title": "ABC-12", "subtitle": "Lista de preços por região na tela de orçamento", "open_pane_id": "ticket", "expand_panes": ["ticket"], "items": items, "layout": "chips",
            "kind": "ticket", "kind_label": "Melhoria", "brand": "jira",
            "facts": [{"icon": "team", "text": "Loja"}, {"icon": "person", "text": "Ana Souza"}, {"icon": "clock", "text": "Desde 28 dez"}, {"icon": "test", "text": "QA: não"}],
            "groups": [{"icon": "tag", "label": "Versões", "values": ["4.0.21", "4.0.22"]}, {"icon": "build", "label": "Builds", "values": ["loja 118", "api 73"]}] if review else []}
    return [{"plugin": "tickets", "card": card}]


def panel_agents():
    tasks = [("Revisar a assinatura do pacote", 41, 188), ("Conferir os testes no Windows", 63, 412), ("Procurar outra leitura da versão", 28, 96),
             ("Comparar os pacotes antigos", 55, 240), ("Ler o manifesto", 19, 58), ("Escrever o teste que faltava", 94, 611)]
    calls = [{"kind": "tool_use", "id": f"p{n}", "tool_use_id": f"p{n}", "tool_name": "Agent", "tool_input": {"description": task, "prompt": task, "subagent_type": "Explore"}, "ts": NOW - 4000 + n * 10}
             for n, (task, *_) in enumerate(tasks)]
    results = [{"kind": "tool_result", "id": f"pr{n}", "tool_use_id": f"p{n}", "result": "Pronto.", "ts": NOW - 3300 + n * 10} for n in range(len(tasks))]
    subs = [{"agentId": f"a{n}", "agentType": "Explore", "prompt": task, "toolCalls": calls, "finished": True, "state": "finished", "startedAt": iso(4000 - n * 10),
             "endedAt": iso(4000 - n * 10 - took), "model": "claude-sonnet-5-6", "canMessage": False} for n, (task, calls, took) in enumerate(tasks)]
    return calls + results, subs


def panel_rows(scene):
    branch = panel_repos(scene)["primary"]
    rows = home()
    for row in rows:
        if row["name"] == TALK_SESSION:
            busy = scene != "panel-idle"
            row.update(cwd="/fixture/loja", branch=branch["branch"], git_dirty=branch["files"], git_ahead=branch["ahead"], git_added=branch["added"], git_removed=branch["removed"],
                       state="working" if busy else "idle", status_line="🤖 Opus5 (high✦) │ 💬 20k/1k " + ("515k/1000k" if scene == "panel-pr" else "184k/1000k") + " │ 💵 $24.10",
                       context={"used": 515_000 if scene == "panel-pr" else 184_000, "window": 1_000_000, "compact_at": 517_000})
            if scene == "panel-guest":
                # O par de fora só manda a pasta e a branch, sem contagem.
                row.update(guest_kind="pair", git_dirty=None, git_ahead=None, git_added=None, git_removed=None)
    return rows


def panel_account():
    windows = [{"rotulo": "5h", "pct": 34, "reset_ts": NOW + 7200}, {"rotulo": "7d", "pct": 71, "reset_ts": NOW + 86400}, {"rotulo": "Fable", "pct": 12, "reset_ts": NOW + 86400, "por_modelo": True}]
    return [{"id": "claude:/fixture/.claude-Pessoal", "tipo": "claude", "provedor": "claude", "nome": "Pessoal", "label": "Pessoal", "ativa": True,
             "login": {"estado": "ok", "loggedIn": True, "plano": "Max 20x", "plan": "Max 20x"}, "cota": {"estado": "lida", "janelas": windows, "idade_s": 20}}]


def text_node(text, **props):
    return {"type": "Text", "props": props, "children": [text]}


# A faixa de um mod como ele a publica: a linha da branch e a caixa do job embaixo.
BAND = {"type": "Box", "props": {"flexDirection": "column"}, "children": [
    {"type": "Box", "props": {"flexDirection": "row", "gap": 1}, "children": [text_node("main", bold=True), text_node("✓45", color="green")]},
    {"type": "Box", "props": {"borderStyle": "round", "paddingX": 1, "marginLeft": 2}, "children": [text_node("main c6dce89", bold=True), text_node(" · Tudo pronto · 45/45 jobs · 45m 30s", dimColor=True)]}]}


def bucket(key, millions, cost, sessions=9):
    return {"key": key, "input": millions * 1e6, "output": millions * 9e4, "cache_write": millions * 2e6, "cache_read": millions * 3e7, "cost": cost, "sessions": sessions}


def central_bodies():
    today = datetime.now()
    days = [bucket((today - timedelta(days=6 - n)).strftime("%Y-%m-%d"), size, size * 6.6, 6) for n, size in enumerate([0.9, 1.4, 1.1, 0.4, 1.8, 2.1, 1.5])]
    tasks = [{"id": f"t{n}", "revision": 1, "name": name, "prompt": "", "enabled": True, "schedule": {"kind": "daily"}, "target": {},
              "next_run_at": (datetime.now(timezone.utc) + timedelta(hours=hours)).isoformat(), "last_status": "ok"}
             for n, (name, hours) in enumerate([("Conferir a main de manhã", 9), ("Resumo da semana", 34)])]
    accounts = [("claude", "Pessoal", 36, 3), ("claude", "Trabalho", 81, 1), ("codex", "Reserva", 12, 5)]
    quotas = [{"id": f"{kind}:/fixture/.{kind}-{label}", "tipo": kind, "provedor": kind, "nome": label, "label": label, "estado": "lida", "ativa": n == 0,
               "login": {"estado": "ok", "loggedIn": True}, "janelas": [{"rotulo": "5h", "pct": pct * 0.6, "reset_ts": NOW + 7200},
                                                                      {"rotulo": "7d", "pct": pct, "reset_ts": NOW + days_left * 86400}]}
              for n, (kind, label, pct, days_left) in enumerate(accounts)]
    return {
        "/api/costs": {"applied": {"period": "7d"}, "totals": bucket("total", 9.2, 63.0, 42), "by_day": days, "by_project": [bucket(*p) for p in PROJECTS],
                       "by_source": [bucket(*s) for s in USE], "anterior": bucket("anterior", 8.1, 55.2, 37), "usd_brl": 5.4},
        "/api/scheduled-tasks": {"tasks": tasks, "server_time": datetime.now(timezone.utc).isoformat(), "timezone": "America/Sao_Paulo"},
        "/api/cotas": quotas,
        "/api/credenciais": [{**quota, "cota": {"estado": "lida", "janelas": quota["janelas"], "idade_s": 20}} for quota in quotas],
        "/api/session-defaults": {"defaults": None},
        "/api/model-options": {"kind": "claude", "engine": None, "reduced": False, "models": [
            {"id": key, "name": name, "desc": "", "active": key == "default"} for key, name in (("default", "Default"), ("opus", "Opus"), ("sonnet", "Sonnet"))]},
        "/api/central/widgets": {"widgets": [], "active_profile_id": "default", "native_visibility_migrated": False, "profiles": [
            {"id": "default", "name": "Padrão", "shortcuts": [{"id": "s1", "name": "loja", "cwd": "/fixture/loja", "provider": "claude"},
                                                                 {"id": "s2", "name": "site-loja", "cwd": "/fixture/site-loja", "provider": "codex"}]},
            {"id": "p2", "name": "Entrega"}]},
    }


def machine_status():
    """O retrato do contrato da API, com a hora de agora e sem os alertas dele."""
    body = json.loads((REPO / "crates/hangar-api/tests/fixtures/status.json").read_text())
    return {**body, "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"), "attention": []}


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


def voice_bodies(scene):
    """Os ajustes da voz ao vivo e o que ela lembra; em `voice-memory-file` a Memória do Hangar está desligada."""
    google = scene in ("voice-google", "voice-done", "voice-unfulfilled")
    refusal = {"voice-sign-in": "google_signed_out", "voice-terms": "google_terms"}.get(scene)
    pair = {"model": None, "effort": "low", "tier": None}
    account = {"id": "codex:/fixture/.codex", "tipo": "codex", "codex_account": "default", "ativa": True, "nome": "default", "apelido": "Trabalho"}
    note = {"id": "m1", "kind": "preferencia", "text": "Prefere respostas curtas", "learned": "2026-01-01", "confirmed": "2026-01-01"}
    return {
        "/api/voice/settings": {"enabled": True, "codex": True, "jev": False, "voices": ["marin", "cedar"], "call": {"active": False, "client": None},
            "settings": {"voice": None, "codex_account": "default", "organizer": {"direct": pair, "plan": pair}, "style": "conversational",
                         "provider": "google" if google else "codex"},
            "providers": [{"id": "codex", "available": True, "reason": None},
                          {"id": "google", "available": refusal is None, "reason": refusal}]},
        "/api/voice/memory": {"entries": [note]},
        "/api/credenciais": [account],
        "/api/model-options": {"kind": "codex", "engine": None, "reduced": False, "models": []},
        "/api/memory/config": {"enabled": scene != "voice-memory-file", "generation": 1, "capture_since": 0, "summary": "manual"},
        "/api/memory/places": {"layers": [{"id": "pessoal", "count": 2}, {"id": "conhecimento", "count": 1}],
                               "projects": [{"id": "p1", "label": "loja", "count": 1}]},
    }


VOICE_NOTES = {"pessoal": ["Prefere respostas curtas", "Trabalha das 9h às 18h"], "projeto:p1": ["O preço novo vale a partir de março"],
               "conhecimento": ["Como publicar o site"]}


def music():
    """O que toca no computador: a primeira leitura vale para a cena toda, e o app anda a posição sozinho."""
    everything = {name: True for name in ("control", "play", "pause", "next", "previous", "seek", "volume")}
    song = {"id": "spotify", "name": "Spotify", "playback": "playing", "position_ms": 72_000, "volume": 70, "can": everything, "art_key": None,
            "track": {"title": "Estrada de terra depois da chuva", "artist": "Quarteto Aurora", "album": None, "duration_ms": 225_000, "has_art": False}}
    video = {**song, "id": "firefox", "name": "Firefox", "playback": "paused", "volume": None, "can": {**everything, "volume": False},
             "track": {**song["track"], "title": "Entrevista com a banda ao vivo", "artist": ""}}
    return {"active": "spotify", "players": [video, song], "at_ms": int(time.time() * 1000)}


def config_fields(scene):
    if scene.startswith("panel"):
        return {**CONFIG, "shortcuts": json.dumps(PANEL_SHORTCUTS)}
    if scene == "dictation":
        return {**CONFIG, **DICTATION}
    if scene == "models-no-list":
        return {**CONFIG, **VOICE, "transcription_base_url": "https://voz.example/v1", "transcription_model": "whisper-large-v3"}
    return {**CONFIG, **VOICE} if scene.startswith("models") else CONFIG


# A página do Assistente: a aparência de cada cena. `offline`: a dona é a máquina Casa, que não responde por ele.
ASSISTANT = {"orbe": {}, "aparencia": {"character": "robot"}, "capivara": {"character": "capybara", "accent": "#2ec4b6"},
             "fundo": {"character": "capybara", "accent": "#2ec4b6", "surface": "light", "background": "cidade.png"}, "claro": {"character": "owl", "accent": "#ff7a59"},
             "vazio": {}, "erro": {}, "fora-do-ar": {"character": "own:mascote.webp", "accent": "#f0b429", "background": "cidade.png"},
             "personalidade": {"character": "robot", "personality": "own"},
             "mudou": {"character": "capybara", "accent": "#2ec4b6", "surface": "light", "background": "cidade.png"}, "agenda": {},
             **{f"criar{step}": {"character": "capybara"} for step in ("", "-foto", "-descrever", "-desenhando", "-pronto", "-falhou")},
             "proprio": {"character": "own:character-0c47a5b0c47a5b00.webp", "accent": "#ff7a59"}}
# O personagem da pessoa, e o que a IA acabou de desenhar na cena `criar-pronto`.
OWN_CHARACTER = Path(__file__).with_name("sidebar_fixture_cat.webp")
DRAWING_TEXT = "Um gato de astronauta"
# O estado do desenho em cada cena; nas outras não há nenhum.
DRAWINGS = {"criar-desenhando": {"state": "drawing"}, "criar-pronto": {"state": "ready"},
            "criar-falhou": {"state": "failed", "error": {"code": "look_drawing_refused", "msg": "O desenho terminou sem imagem."}}}
# Com algo esperando a pessoa, o balão é o resumo e não a resposta que mudou a aparência.
ASSISTANT_QUIET = ("vazio", "mudou")
LOOK_UNDO = "fixture-undo"
PERSONALITY = {"rev": "fixture", "text": "Fale comigo como um colega de trabalho: direto, sem enrolar.\nSe algo der errado, diga primeiro o que quebrou.\nPode brincar de vez em quando, menos com prazo."}
CHARACTERS = REPO / "crates/hangar-assistant-look/assets/characters"
UTC_NOW = datetime.now(timezone.utc).isoformat()


def assistant_view(state):
    """A resposta de `GET /api/assistant/look`; na cena `erro`, com o arquivo quebrado."""
    pieces = [{"id": name, "on": True, "side": side} for name, side in (("needs_you", "left"), ("to_open", "right"), ("reply", "right"), ("agenda", "left"))]
    look = {"version": 1, "character": "orb", "accent": "#7c87e8", "surface": "auto", "background": None, "personality": "direct", "pieces": pieces, **ASSISTANT[state]}
    error = {"line": 4, "message": "expected `,` or `}`"} if state == "erro" else None
    own = [look["character"].removeprefix("own:")] if state == "proprio" else []
    return {"look": look, "rev": "fixture", "error": error, "own_characters": own, "characters": ["orb", "robot", "owl", "capybara", "pilot", "domo", "mechanic"],
            "images": [name for name in (look["background"], look["character"].removeprefix("own:") if look["character"].startswith("own:") else None) if name],
            "undo": LOOK_UNDO if state == "mudou" else None}


def assistant_drawing(state):
    """A resposta de `GET /api/assistant/look/drawing`."""
    idle = {"state": "idle", "id": None, "source": None, "description": None, "error": None, "available": True}
    return {**idle, "id": "fixture", "source": "description", "description": DRAWING_TEXT, **DRAWINGS[state]} if state in DRAWINGS else idle


def assistant_rows(state, away):
    """Duas sessões paradas, uma em cada máquina; nas cenas sem nada esperando, nenhuma."""
    quiet = state in ASSISTANT_QUIET
    ask = {"state": "idle", "last_reply": "Tudo certo por aqui"} if quiet else {"state": "awaiting_input", "pending_questions": 1, "interaction_id": "q1"}
    if away:
        return [session("loja-app", minutes=6, **ask, **({} if quiet else {"question": "Renovo a conta de teste ou uso a outra?", "options": ["Renova", "Usa a outra"]}))]
    return [session("portal-web", minutes=3, folder="portal", **ask, **({} if quiet else {"question": "Posso apagar a coluna antiga dos avisos?", "options": ["Pode apagar", "Deixa"]})),
            session("site", "working", 1, folder="site-loja", **tool("edit", "Edit", "textos.md"))]


def assistant_pending(key, title, why, **extra):
    return {"id": key, "key": key, "kind": "waiting", "source": "slack", "title": title, "why": why, "at": UTC_NOW, "state": "open", "created_at": UTC_NOW, "updated_at": UTC_NOW, **extra}


def assistant_card(key, text):
    return {"message_id": f"m-{key}", "at": UTC_NOW, "card": {"id": key, "type": "action", "state": "open", "integration": "slack", "tool": "send_message",
            "arguments": {"channel": "D1", "text": text}, "preview": text, "config_fingerprint": "fixture"}}


def assistant_agenda(state):
    """Os compromissos de hoje, no fuso desta máquina; na cena `agenda`, sem nenhuma conectada."""
    now = datetime.now().astimezone()
    # Terminam no fim do dia: a foto sai igual a qualquer hora.
    end = now.replace(hour=23, minute=59, second=59, microsecond=0).isoformat()
    events = [{"id": f"e{hour}", "title": title, "start": now.replace(hour=hour, minute=minute, second=0, microsecond=0).isoformat(), "end": end, "all_day": False}
              for hour, minute, title in ((10, 0, "Reunião do site"), (14, 30, "Conversa com a Bruna"))]
    return {"state": "missing" if state == "agenda" else "ready", "day": now.date().isoformat(), "time_zone": "America/Sao_Paulo", "events": [] if state in ("vazio", "agenda") else events}


def assistant_bodies(state):
    """As rotas da dona. `None` é a que responde 500 na cena de erro."""
    empty, quiet, broken = state == "vazio", state in ASSISTANT_QUIET, state == "erro"
    messages = [{"id": "m1", "at": UTC_NOW, "round": "r1", "kind": "assistant", "text": "Tudo em dia por aqui."}]
    if state == "mudou":
        messages += [{"id": "m2", "at": UTC_NOW, "kind": "owner", "text": "põe uma cidade à noite no fundo e deixa as peças mais claras"},
                     {"id": "m3", "at": UTC_NOW, "round": "r2", "kind": "assistant", "text": "Pronto: cidade à noite no fundo e peças claras.", "look_undo": LOOK_UNDO}]
    pendings = [assistant_pending("p1", "A tela sobe ainda esta semana?", "DM no Slack", who="Marina", reply_card="c1", quote="A tela sobe ainda esta semana?"),
                assistant_pending("p2", "Pediu para revisar o texto de preços", "No canal do site", who="Rafael", reply_card="c2"),
                assistant_pending("p3", "Assinar o pacote do Windows", "PR #88 com o CI verde", kind="hangar", source="hangar", link=FOOTER_REVIEW["url"])]
    cards = [assistant_card("c1", "Sobe na quinta, só falta a revisão."), assistant_card("c2", "Reviso hoje à tarde e te mando.")]
    return {
        "/api/assistant": {"settings": {"enabled": True, "beta": True, "configured": True, "enabled_at": UTC_NOW}, "machine": "Notebook", "running": False, "next_run_at": None,
                           "integrations": [{"id": "slack", "name": "Slack", "logo": "slack", "status": "connected", "readable": True, "used": True}]},
        "/api/assistant/look": assistant_view(state),
        "/api/assistant/look/personality": PERSONALITY,
        "/api/assistant/look/drawing": assistant_drawing(state),
        "/api/assistant/messages": {"messages": messages, "pendings": []},
        "/api/assistant/cards": {"cards": [] if quiet else cards, "open_cards": 0 if quiet else 2, "unseen_cards": 0},
        "/api/assistant/pendings": None if broken else {"pendings": [] if quiet else pendings, "held_cards": []},
        "/api/assistant/agenda": None if broken else assistant_agenda(state),
        "/api/presentations": None if broken else [] if empty else [{"id": "a1", "title": "Vídeo do cadastro novo", "session": "portal-web"}, {"id": "a2", "title": "Aviso que chega duas vezes", "session": "avisos"}],
        "/api/reviews/detail": {**FOOTER_REVIEW, "open_threads": 0, "merge": {"can_merge": True, "blockers": []}},
    }


def city(width=1280, height=760):
    """Uma cidade à noite em PNG, para a cena com imagem de fundo."""
    def pixel(x, y):
        tower = x // 96
        top = height - 130 - (tower * 7 % 5) * 62
        if y < top or x % 96 > 88:
            return (28 + y // 12, 26 + y // 40, 84 + y // 14)
        return (196, 170, 110) if (x % 96) % 22 < 8 and (y - top) % 30 in range(10, 20) and (tower + x // 22 + y // 30) % 3 else (18, 19, 56)
    rows = b"".join(b"\0" + bytes(channel for x in range(width) for channel in pixel(x, y)) for y in range(height))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def respond(self, body, status=200, kind="application/json"):
        with self.server.log.open("a") as out:
            out.write(json.dumps({"method": self.command, "path": self.path, "status": status}) + "\n")
        raw = body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        try:
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def rows(self, scene):
        if scene.startswith("assistant-"):
            return assistant_rows(scene.removeprefix("assistant-"), self.server.away)
        if self.server.away:
            return AWAY
        if scene in FOOTER_SCENES:
            return footer_rows(scene)
        if scene.startswith("panel"):
            return panel_rows(scene)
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
            if scene == "talk-full" and not self.server.away:
                first.append(("floats", {"floats": [FOOTER_ALERT], "absent": []}))
            return self.stream("sessions", lambda: self.rows(scene), first)
        if path == "/api/status/events" and scene.startswith("sheet"):
            return self.stream("status", self.server.machine)
        parts = [unquote(p) for p in path.strip("/").split("/")]
        if scene.startswith("assistant-"):
            state = scene.removeprefix("assistant-")
            if self.server.away and state == "fora-do-ar" and parts[:2] == ["api", "assistant"]:
                return self.respond({"detail": "connection_failed"}, 503)
            if not self.server.away and state != "fora-do-ar":
                if parts[:4] == ["api", "assistant", "look", "characters"] and (drawing := CHARACTERS / f"{parts[-1]}.webp").is_file():
                    return self.respond(drawing.read_bytes(), kind="image/webp")
                if path == "/api/assistant/look/drawing/image" or parts[:4] == ["api", "assistant", "look", "images"] and parts[-1].startswith("character-"):
                    return self.respond(OWN_CHARACTER.read_bytes(), kind="image/webp")
                if path == "/api/assistant/look/images/cidade.png":
                    return self.respond(city(), kind="image/png")
                bodies = assistant_bodies(state)
                if path in bodies:
                    return self.respond(bodies[path]) if bodies[path] is not None else self.respond({"detail": "o disco do servidor não respondeu"}, 500)
        if scene.startswith("panel") and not self.server.away and parts[:3] == ["api", "sessions", TALK_SESSION]:
            calls, subs = panel_agents()
            busy = scene != "panel-idle"
            if scene == "panel-fail" and parts[3] in ("git", "project-shortcuts", "subagents"):
                return self.respond({"detail": "o disco do servidor não respondeu"}, 500)
            if parts[3:] == ["events"]:
                card = panel_ticket(scene)
                panes = [{"id": "ticket", "title": "Ticket", "tree": text_node("ABC-12")}] if card else []
                state = {"session": TALK_SESSION, "state": "working" if busy else "idle", "headless": True, **({"label": "Rodando os testes do pacote…"} if busy else {})}
                return self.stream("state", lambda: state, [("plugin_ui", {"above": None, "panes": panes, "context_cards": card, "shown_id": None, "source": "surface"})])
            body = {"history": footer_events("talk-quiet")[:-1] + (calls if scene in ("panel-pr", "panel-blocked") else []) + footer_events("talk-quiet")[-1:], "subagents": subs,
                    "git/repos": panel_repos(scene), "project-shortcuts": {"name": "loja", "key": "/fixture/loja", "items": []}, "commands": []}.get("/".join(parts[3:]))
            if body is not None:
                return self.respond(body)
        if len(parts) == 4 and parts[:2] == ["api", "sessions"]:
            if scene.startswith("sheet") and parts[3] == "project-shortcuts":
                return self.respond({"name": "loja", "key": "/fixture/loja", "items": []})
            if scene.startswith("talk") and not self.server.away and parts[2] == (MEMBERS[0] if scene == "talk-group" else TALK_SESSION):
                running = scene == "talk-work"
                if parts[3] == "events":
                    state = {"session": parts[2], "state": "working" if running else "idle", "headless": True, **({"label": "Pensando…"} if running else {})}
                    first = [("plugin_ui", {"above": BAND, "panes": [], "shown_id": None, "source": "surface"})] if scene in ("talk", "talk-work", "talk-full") else []
                    if scene in FOOTER_SCENES:
                        first.append(("stats", FOOTER_STATS))
                    return self.stream("state", lambda: state, first)
                if parts[3] == "history":
                    return self.respond(TALK_RUNNING if running else footer_events(scene) if scene in FOOTER_SCENES else TALK_EVENTS)
                if parts[3] == "artifacts":
                    return self.respond({"items": FOOTER_ARTIFACTS if scene == "talk-full" else []})
            if scene == "sheet-work" and parts[2] == "migrar-npm-para-bun" and not self.server.away:
                if parts[3] == "events":
                    return self.stream("state", lambda: {"session": parts[2], "state": "working", "label": "Pensando…", "headless": True})
                if parts[3] == "history":
                    return self.respond(WORK)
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
        if scene == "talk-full":
            bodies["/api/reviews/branch"] = {"state": "found", "host": "github.com", "branch": FOOTER_REVIEW["source"], "summary": FOOTER_REVIEW}
        if scene.startswith("panel"):
            bodies |= {"/api/reviews/branch": panel_review(scene), "/api/credenciais": panel_account()}
        if scene.startswith("models"):
            bodies |= {"/api/transcription/models": transcription_models(scene), "/api/api-keys": api_keys(scene)}
        if scene.startswith("voice"):
            bodies |= voice_bodies(scene)
        if scene.startswith("sheet"):
            bodies |= central_bodies()
        if scene == "panel-fail" and path in ("/api/reviews/branch", "/api/credenciais"):
            return self.respond({"detail": "o disco do servidor não respondeu"}, 500)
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
        if scene and scene.startswith("voice") and self.path == "/api/memory/place" and body.get("action") == "list":
            notes = VOICE_NOTES.get(body.get("place"), [])
            return self.respond({"notes": [{"title": title} for title in notes[:body.get("limit")]], "total": len(notes)})
        self.no_write()

    def no_write(self):
        self.respond({"detail": "Method Not Allowed"}, 405)

    def do_PUT(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
        scene = self.server.scenes.get(self.headers.get("Authorization", "").removeprefix("Bearer "))
        if scene == "assistant-personalidade" and not self.server.away and self.path == "/api/assistant/look/personality":
            PERSONALITY.update(text=body.get("text", ""), rev=secrets.token_hex(4))
            return self.respond(PERSONALITY)
        self.no_write()

    do_PATCH = do_DELETE = no_write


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
    *[(name, name, "tabs", False, None) for name in ("voice-codex", "voice-google", "voice-sign-in", "voice-terms", "voice-memory-file", "voice-done", "voice-unfulfilled")],
    *[(name, "voice-google", "sidebar", False, {"options": MIX}) for name in ("voice-orb-side", "voice-orb-list")],
    ("ao-vivo", "live", "conversations", False, {"options": MIX}),
    *[(name, "sheet-work" if "conversa" in name else "sheet", navigation, False, {"options": MIX}) for name, (_, _, navigation) in SHEET.items()],
    *[(f"trabalho-{name}", {"rodando": "talk-work", "grupo": "talk-group"}.get(name, "talk"), "sidebar", False, {"options": MIX}) for name in TALK],
    *[(f"rodape-{name}", scene, "sidebar", False, {"options": MIX}) for name, (scene, *_) in FOOTER.items()],
    *[(f"painel-{name}", scene, "sidebar", False, {"options": MIX}) for name, (scene, *_) in PANEL.items()],
    *[(f"assistente-{state}", f"assistant-{state}", "tabs", False, None) for state in ASSISTANT],
    *[(f"musica-{look}", "music", "conversations", False, {"options": MIX}) for look in ("card", "strip", "hidden")],
]


def music_look(name):
    """O player na largura de fábrica da barra, que é onde a faixa aperta."""
    return {"music_player": name.removeprefix("musica-"), "sidebar_width": 256} if name.startswith("musica-") else {}


def orb_look(name):
    """O pé em que a orbe da voz mora; no do painel, com a barra de Ações embaixo dela."""
    if not name.startswith("voice-orb-"):
        return {}
    place = name.removeprefix("voice-orb-")
    return {"voice_orb": place, "conversation_beta": place == "side"}


def assistant_look(name):
    """Claro só na cena que mostra o quadro seguindo o app."""
    return {"theme": "light"} if name == "assistente-claro" else {}


def write_known_look(config, away):
    """A aparência que o app guardou quando a dona ainda respondia, com as cópias do personagem e do fundo da pessoa."""
    folder, view = config / "assistant-look", assistant_view("fora-do-ar")
    folder.mkdir(exist_ok=True)
    (folder / "view.json").write_text(json.dumps({"key": away, "view": view, "api": 10_000}))
    # O nome da cópia leva a dona, como o `copy_name` do app.
    owner = re.sub(r"[^A-Za-z0-9.]", "_", away)
    shutil.copyfile(CHARACTERS / "pilot.webp", folder / f"images-{owner}-mascote.webp")
    (folder / f"images-{owner}-cidade.png").write_bytes(city())


def sheet_look(name):
    """O tema pronto com os ajustes dele, como o app o aplica, e a Central com os cartões que a fixture responde."""
    if name.startswith(("trabalho-", "rodape-", "painel-")):
        extra = {}
        if name.startswith("rodape-"):
            _, theme, mode, extra = FOOTER[name.removeprefix("rodape-")]
            panels = "attached"
        elif name.startswith("painel-"):
            _, theme, mode, width = PANEL[name.removeprefix("painel-")]
            panels, extra = "attached", {"side_width": width, "side_tab": "context"}
        else:
            theme, mode, panels = TALK[name.removeprefix("trabalho-")]
        ready = json.loads((REPO / f"crates/hangar-themes/builtin/{theme}.json").read_text())
        return {**ready.get("settings", {}), "theme_id": theme, "theme": mode, "panels": panels, "navigation": "sidebar", "window_layout": "sheet", "sidebar_width": 320,
                "conversation_beta": True, "tool_look": "terminal", "thinking_collapsed": True, **extra}
    if name not in SHEET:
        return {}
    theme, panels, navigation = SHEET[name]
    ready = json.loads((REPO / f"crates/hangar-themes/builtin/{theme}.json").read_text())
    widgets = {key: key in ("quotas", "machine", "attention_inbox", "usage", "usage_breakdown", "fleet") for key in ("quotas", "machine", "attention_inbox", "usage",
        "usage_breakdown", "git_worktrees", "docker_ports", "ci_pipelines", "fleet", "scheduled", "github_trending", "github_activity", "gitlab_activity", "kubernetes", "memory_map")}
    return {**ready["settings"], "theme_id": theme, "theme": "light" if "light" in ready else "dark", "panels": panels, "navigation": navigation,
            "window_layout": "divided" if name.startswith("divisorias") else "sheet",
            "sidebar_width": 320, "central_beta": True, "central_widgets": widgets}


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
        "sidebar_compact": compact, "sidebar_width": 400, "manual_order": False, **music_look(name), **orb_look(name), **assistant_look(name), **sheet_look(name)}))
    if name == "assistente-fora-do-ar":
        write_known_look(config, away)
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
        machine = machine_status()
        server.machine = lambda machine=machine: machine
        server.log = root / f"fixture-{server.server_port}.log"
    print(json.dumps({"pid": os.getpid(), "address": addresses[0]}), flush=True)
    threading.Thread(target=servers[1].serve_forever, daemon=True).start()
    servers[0].serve_forever()
