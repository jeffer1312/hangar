"""orq (skills/orquestrar/scripts/orq) como CLI: os casos do condutor que os testes Rust ainda não cobrem."""
import http.server
import json
import os
import subprocess
import threading
import time
from pathlib import Path

import pytest

pytestmark = pytest.mark.usefixtures("hangar_server_bin")

ORQ = Path(__file__).resolve().parents[2] / "skills" / "orquestrar" / "scripts" / "orq"


@pytest.fixture
def env(tmp_path):
    d = tmp_path / "orq"
    d.mkdir()
    log = tmp_path / "sent.log"
    fake = tmp_path / "fake-send"
    fake.write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >> "{log}"\n')
    fake.chmod(0o755)
    e = {**os.environ, "ORQ_DIR": str(d), "ORQ_SEND": str(fake), "ORQ_JEV": "off",
         "HOME": str(tmp_path), "CLAUDE_CONFIG_DIR": str(tmp_path / ".claude"),
         "ORQ_WHOAMI": "false",   # nunca o hangar-send real: o remetente fica desconhecido
         "TYPESAFE_API_KEY": "", "JEV_ENDPOINT": "", "JEV_MODEL": ""}
    return d, log, e


def run(e, *args, check=True):
    r = subprocess.run([str(ORQ), *args], env=e, capture_output=True, text=True)
    if check:
        assert r.returncode == 0, r.stdout + r.stderr
    return r


def sent(log):
    return log.read_text().splitlines() if log.exists() else []


PLANO = ("# Orchestration plan — t\n\n## Projeto\nChecagens: —\n"
    "Integração: —\nProva: por-task\nParalelo: até 4\nRevisão: sessão\nCorreção pelo revisor: até 0 linhas\n\n"
    "## Tasks\n| # | What it is | Where in their plan | Files | Verification | Wave | Roteiro |\n"
    "|---|---|---|---|---|---|---|\n| 1 | t | §1 | `a.txt` | `true` | 1 | — |\n")


def plano(tmp_path) -> str:
    """Plano mínimo carimbado: o init novo recusa plano sem `Preparado:`."""
    p = tmp_path / "orq-plano.md"
    if not p.exists():
        p.write_text(PLANO)
        subprocess.run([str(ORQ), "plan-check", str(p), "--repo", str(tmp_path),
                        "--stamp"], check=True, capture_output=True)
    return str(p)


def init(e, tmp_path, contract="", untouchable=(), flags=()):
    c = tmp_path / "regras.md"
    c.write_text(contract)
    extra = [x for u in untouchable for x in ("--untouchable", u)]
    run(e, "init", "--arbiter", "arb", "--repo", str(tmp_path), "--contract", str(c), "--plan", plano(tmp_path),
        *extra, *flags)


def test_read_contract_da_parte_comum_e_so_a_task_pedida(env, tmp_path):
    _, _, e = env
    init(e, tmp_path, "> cabecalho\n## Quem é quem\n| a |\n## Task 1\nsó da um\n## Task 2\nsó da dois\n### detalhe\nainda dois\n")
    out = run(e, "read", "contract", "--task", "2").stdout
    assert "cabecalho" in out and "Quem é quem" in out
    assert "só da dois" in out and "ainda dois" in out
    assert "só da um" not in out


def test_contrato_acima_do_teto_entrega_a_task_com_aviso_e_codigo_3(env, tmp_path):
    d, _, e = env
    init(e, tmp_path)
    c = json.loads((d / "orq.json").read_text())["contract"]
    Path(c).write_text("x" * 9000 + "\n## Task 2\nsó da Task 2\n")
    r = run(e, "read", "contract", "--task", "2", check=False)
    assert r.returncode == 3
    assert r.stdout.splitlines()[0].startswith("WARNING: the contract's common part has 9001 characters")
    assert "só da Task 2" in r.stdout


def test_init_recusa_contrato_acima_do_teto_e_a_task_longa_nao_conta(env, tmp_path):
    d, _, e = env
    c = tmp_path / "regras.md"
    c.write_text("x" * 8100 + "\n## Task 1\nt\n")
    r = run(e, "init", "--arbiter", "arb", "--repo", str(tmp_path), "--contract", str(c), "--plan", plano(tmp_path), check=False)
    assert r.returncode == 2 and "8000" in r.stderr
    assert not (d / "orq.json").exists()
    c.write_text("x" * 100 + "\n## Task 1\n" + "t" * 9000 + "\n")
    run(e, "init", "--arbiter", "arb", "--repo", str(tmp_path), "--contract", str(c), "--plan", plano(tmp_path))
    assert (d / "orq.json").exists()


@pytest.mark.parametrize("kind", ["dir", "binary"])
def test_init_contract_unreadable_exits_2_without_traceback(env, tmp_path, kind):
    d, _, e = env
    c = tmp_path / "regras.md"
    if kind == "dir":
        c.mkdir()
    else:
        c.write_bytes(b"\xff\xfe\x80 not utf-8")
    r = run(e, "init", "--arbiter", "arb", "--repo", str(tmp_path), "--contract", str(c), "--plan", plano(tmp_path), check=False)
    assert r.returncode == 2 and "orq: contract unreadable:" in r.stderr
    assert "Traceback" not in r.stderr and not (d / "orq.json").exists()


def test_read_contract_ausente_sai_com_erro_do_orq(env, tmp_path):
    _, _, e = env
    init(e, tmp_path)
    (tmp_path / "regras.md").unlink()
    r = run(e, "read", "contract", "--task", "1", check=False)
    assert r.returncode == 2 and "orq: contract not found:" in r.stderr
    assert "Traceback" not in r.stderr


@pytest.fixture
def repo(tmp_path):
    r = tmp_path / "repo"
    r.mkdir()

    def g(*a):
        return subprocess.run(["git", "-C", str(r), *a], check=True, capture_output=True,
                              text=True).stdout.strip()
    g("init", "-q")
    g("config", "user.email", "t@t")
    g("config", "user.name", "t")
    (r / "a.txt").write_text("1\n")
    (r / "plano.md").write_text("p\n")
    g("add", "a.txt", "plano.md")
    g("commit", "-qm", "base")
    return r, g


def _aprova(e, g):
    """O stage atual vira a rodada 1 da Task 1, entregue e aprovada."""
    h = g("stash", "create")
    g("stash", "store", "-m", "task-1 round 1", h)
    run(e, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev")
    run(e, "event", "entrega", "--task", "1", "--rodada", "1", "--commit", h)
    run(e, "event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova", "--sessao", "rev")


def _rodada_aprovada(e, r, g, extra=()):
    """Task 1 com a.txt na rodada; o plano sujo do árbitro fica fora do stage."""
    (r / "a.txt").write_text("2\n")
    (r / "plano.md").write_text("p2\n")
    g("add", "a.txt")
    _aprova(e, g)
    for f in extra:
        (r / f).parent.mkdir(parents=True, exist_ok=True)
        (r / f).write_text("x\n")
        g("add", f)
    g("commit", "-qm", "t1")
    return g("rev-parse", "HEAD")


def test_aprova_avisa_o_executor_e_nao_o_arbitro(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    _rodada_aprovada(e, r, g)
    msgs = sent(log)
    assert any(m.startswith("ex APROVA Task 1 round 1") for m in msgs)
    assert not any(m.startswith("arb ") for m in msgs)


def test_reprova_nao_acorda_ninguem_e_devolvido_acorda_o_arbitro(env, tmp_path):
    d, log, e = env
    init(e, tmp_path)
    run(e, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev")
    run(e, "event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "reprova", "--sessao", "rev")
    assert sent(log) == []
    run(e, "event", "veredito", "--task", "1", "--rodada", "2", "--resultado", "reprova",
        "--sessao", "rev", "--reincide", "--motivo", "/x/parecer.md")
    assert sent(log)[-1].startswith("arb [decisao] Task 1 round 2: reprova (reincide)")
    run(e, "event", "sessao_trocada", "--de", "arb", "--para", "arb2")
    run(e, "event", "veredito", "--task", "1", "--rodada", "3", "--resultado", "devolvido", "--sessao", "rev")
    assert sent(log)[-1].startswith("arb2 [decisao] Task 1 round 3: devolvido")


def test_commit_conferido_fecha_a_task_e_acorda_o_arbitro_uma_vez(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    h = _rodada_aprovada(e, r, g)
    out = run(e, "commit", "--task", "1", "--hash", h[:8]).stdout
    assert "ok" in out
    assert [m for m in sent(log) if m.startswith("arb ")] == [
        f"arb [decisao] Task 1 closed and checked: {h[:12]}, 1 file(s), tip = hash, "
        "matches the approved round. Release the next ready Task(s)."]
    assert json.loads((d / "closed.jsonl").read_text())["task"] == 1
    assert run(e, "ball").stdout.strip() == ""


def test_task_reaberta_depois_de_fechada_volta_a_ter_a_vez(env, repo, tmp_path):
    d, _, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    run(e, "commit", "--task", "1", "--hash", _rodada_aprovada(e, r, g))
    assert run(e, "ball").stdout.split() == []
    time.sleep(1.1)  # ts has second precision; a close in the same second still wins
    run(e, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex2", "--par", "rev2")
    assert run(e, "ball").stdout.split() == ["ex2"]
    # An old closed line without ts closes everything before it.
    with (d / "closed.jsonl").open("a") as f:
        f.write(json.dumps({"task": 1}) + "\n")
    assert run(e, "ball").stdout.split() == []


def test_commit_de_rodada_que_nao_e_stash_e_recusado_limpo(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    run(e, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev")
    (r / "a.txt").write_text("2\n")
    g("commit", "-qam", "t1")
    tip = g("rev-parse", "HEAD")  # a normal commit: one parent
    for rnd, obj in ((1, "diff-task-1-rodada1.txt sha256 2bcdbe6f"), (2, tip)):
        run(e, "event", "entrega", "--task", "1", "--rodada", str(rnd), "--commit", obj)
        run(e, "event", "veredito", "--task", "1", "--rodada", str(rnd), "--resultado", "aprova",
            "--sessao", "rev")
        res = run(e, "commit", "--task", "1", "--hash", tip, check=False)
        assert res.returncode == 1, res.stdout + res.stderr
        assert res.stdout.startswith("REFUSED:")
        assert (f"round object {obj} is not a stash commit; freeze rounds with git stash create + "
                "git stash store (executor.md step 5)") in res.stdout
    assert not (d / "closed.jsonl").exists()
    assert not any(m.startswith("arb ") for m in sent(log))


def test_commit_sem_a_edicao_nao_staged_que_o_revisor_viu_e_recusado(env, repo, tmp_path):
    d, _, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    (r / "a.txt").write_text("2\n")
    g("add", "a.txt")
    (r / "a.txt").write_text("3\n")  # in the round's tree, not in its index
    _aprova(e, g)
    g("commit", "-qm", "t1")
    res = run(e, "commit", "--task", "1", "--hash", g("rev-parse", "HEAD"), check=False)
    assert res.returncode == 1
    assert "content differs from the approved round in: ['a.txt']" in res.stdout
    assert not (d / "closed.jsonl").exists()


def test_commit_com_arquivo_fora_da_rodada_ou_intocavel_e_recusado(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path),
        "--untouchable", "secret/*")
    h = _rodada_aprovada(e, r, g, extra=("secret/k.txt",))
    res = run(e, "commit", "--task", "1", "--hash", h, check=False)
    assert res.returncode == 1
    assert "only in commit ['secret/k.txt']" in res.stdout
    assert "untouchable in commit history: ['secret/k.txt']" in res.stdout
    assert not any(m.startswith("arb ") for m in sent(log))
    assert not (d / "closed.jsonl").exists()


def test_commit_com_intocavel_acentuado_e_recusado_com_o_nome_cru(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path),
        "--untouchable", "secret/*")
    h = _rodada_aprovada(e, r, g, extra=("secret/decisão.txt",))
    res = run(e, "commit", "--task", "1", "--hash", h, check=False)
    assert res.returncode == 1
    assert "untouchable in commit history: ['secret/decisão.txt']" in res.stdout
    assert not (d / "closed.jsonl").exists()


def test_commit_que_nao_e_a_ponta_e_recusado(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    h = _rodada_aprovada(e, r, g)
    (r / "a.txt").write_text("3\n")
    g("commit", "-qam", "outro")
    res = run(e, "commit", "--task", "1", "--hash", h, check=False)
    assert res.returncode == 1 and "is not the tip" in res.stdout


def test_commit_de_correcao_fecha_a_task_contando_desde_a_base_da_rodada(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    (r / "a.txt").write_text("2\n")
    (r / "b.txt").write_text("b\n")
    g("add", "a.txt", "b.txt")
    _aprova(e, g)
    g("commit", "-qm", "t1", "a.txt")
    res = run(e, "commit", "--task", "1", "--hash", g("rev-parse", "HEAD"), check=False)
    assert res.returncode == 1 and "only in round ['b.txt']" in res.stdout
    g("commit", "-qm", "t1 fix", "b.txt")
    tip = g("rev-parse", "HEAD")
    run(e, "commit", "--task", "1", "--hash", tip)
    assert [m for m in sent(log) if m.startswith("arb ")] == [
        f"arb [decisao] Task 1 closed and checked: {tip[:12]}, 2 file(s), tip = hash, "
        "matches the approved round. Release the next ready Task(s)."]


def test_intocavel_commitado_e_revertido_e_recusado(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path),
        "--untouchable", "secret/*")
    _rodada_aprovada(e, r, g, extra=("secret/k.txt",))
    g("rm", "-q", "secret/k.txt")
    g("commit", "-qm", "revert")
    res = run(e, "commit", "--task", "1", "--hash", g("rev-parse", "HEAD"), check=False)
    assert res.returncode == 1
    assert "untouchable in commit history: ['secret/k.txt']" in res.stdout
    assert not any(m.startswith("arb ") for m in sent(log))
    assert not (d / "closed.jsonl").exists()


def test_conteudo_diferente_da_rodada_e_recusado_e_a_correcao_fecha(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    (r / "a.txt").write_text("2\n")
    g("add", "a.txt")
    _aprova(e, g)
    (r / "a.txt").write_text("3\n")
    g("commit", "-qam", "t1")
    res = run(e, "commit", "--task", "1", "--hash", g("rev-parse", "HEAD"), check=False)
    assert res.returncode == 1
    assert "content differs from the approved round in: ['a.txt']" in res.stdout
    (r / "a.txt").write_text("2\n")
    g("commit", "-qam", "t1 fix")
    run(e, "commit", "--task", "1", "--hash", g("rev-parse", "HEAD"))
    assert json.loads((d / "closed.jsonl").read_text())["task"] == 1


def test_commit_com_repo_confere_na_worktree_do_lote(env, repo, tmp_path):
    d, _, e = env
    r, g = repo
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    wt = tmp_path / "wt"
    g("worktree", "add", "-q", "-b", "t1", str(wt))

    def gw(*a):
        return subprocess.run(["git", "-C", str(wt), *a], check=True, capture_output=True,
                              text=True).stdout.strip()
    h = _rodada_aprovada(e, wt, gw)
    res = run(e, "commit", "--task", "1", "--hash", h, check=False)
    assert res.returncode == 1 and "is not the tip" in res.stdout
    run(e, "commit", "--task", "1", "--hash", h, "--repo", str(wt))
    assert json.loads((d / "closed.jsonl").read_text())["hash"] == h


def test_notify_aviso_vai_pro_registro_decisao_e_sem_marca_acordam(env, tmp_path):
    d, log, e = env
    init(e, tmp_path)
    run(e, "notify", "[aviso] binário congelado abc")
    assert sent(log) == []
    assert "binário congelado" in (d / "registro.md").read_text()
    run(e, "notify", "[decisão] preciso sair da receita: motivo")
    run(e, "notify", "texto sem marca")
    assert sent(log) == ["arb [decisão] preciso sair da receita: motivo", "arb texto sem marca"]
    run(e, "notify", "--alarm", "[vigia] x parado")
    assert sent(log)[-1] == "--tmux arb [vigia] x parado"


def test_notify_registra_antes_de_enviar_e_o_envio_falho_deixa_rastro(env, tmp_path):
    d, _, e = env
    init(e, tmp_path)
    run(e, "notify", "[decisao] T1: preciso da tela")
    run(e, "notify", "sem marca")
    falho = tmp_path / "send-falho"
    falho.write_text("#!/bin/sh\nexit 3\n")
    falho.chmod(0o755)
    r = run({**e, "ORQ_SEND": str(falho)}, "notify", "[decisao] T1: rodada 2 congelada", check=False)
    assert r.returncode == 2
    j = (d / "registro.md").read_text()
    for t in ("[decisao] T1: preciso da tela", "sem marca", "[decisao] T1: rodada 2 congelada"):
        assert f"notify → arbiter: {t}" in j


@pytest.fixture
def jev_server():
    """Jev falso: devolve o `answers` que o teste pôs em `resp`, ou um status de erro."""
    ctl = {"status": 200, "resp": {}, "body": None}

    class H(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            ctl["body"] = json.loads(self.rfile.read(int(self.headers["content-length"])))
            ctl["auth"] = self.headers.get("authorization")
            out = json.dumps({"answers": ctl["resp"]}).encode()
            self.send_response(ctl["status"])
            self.send_header("content-type", "application/json")
            if ctl.get("cut"):
                # Promises more than it sends: the connection drops mid-answer.
                self.send_header("content-length", str(len(out) + 100))
            self.end_headers()
            self.wfile.write(out)

        def log_message(self, *a):
            pass

    srv = http.server.HTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    ctl["url"] = f"http://127.0.0.1:{srv.server_port}/v1/systemone"
    yield ctl
    srv.shutdown()


def _jev_env(e, ctl, mode):
    return {**e, "ORQ_JEV": mode, "ORQ_JEV_URL": ctl["url"], "TYPESAFE_API_KEY": "k"}


VETOS = ("context", "user", "problem", "deviation")


def _answers(choice="nothing", p=0.9, veto=0.1, **over):
    """Resposta do Jev: a escolha `kind` e os 4 vetos `noul`; `over` troca um veto."""
    return {"kind": {"choice": choice, "probabilities": {choice: p}},
            **{k: {"noul": veto} for k in VETOS}, **{k: {"noul": v} for k, v in over.items()}}


def test_sombra_consulta_registra_veto_e_acorda_igual(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    jev_server["resp"] = _answers(p=0.97, user=0.2)
    run(_jev_env(e, jev_server, "shadow"), "notify", "tela fechada, 41 de 60 ações")
    assert sent(log) == ["arb tela fechada, 41 de 60 ações"]
    linha = json.loads((d / "jev-shadow.jsonl").read_text())
    assert linha["would_drop"] is True and linha["mode"] == "shadow"
    assert linha["choice"] == "nothing" and linha["p"] == 0.97
    assert linha["veto"] == {"context": 0.1, "user": 0.2, "problem": 0.1, "deviation": 0.1}
    assert jev_server["body"]["model"] == "jev-latest"
    assert jev_server["auth"] == "Bearer k"


def test_ligado_descarta_informe_certo_sem_veto(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    jev_server["resp"] = _answers()
    run(_jev_env(e, jev_server, "on"), "notify", "ok, recebido")
    assert sent(log) == []
    assert "(jev: no action) ok, recebido" in (d / "registro.md").read_text()


def test_jev_com_erro_json_torto_ou_sem_chave_acorda_o_arbitro(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    jev_server["status"] = 529
    run(_jev_env(e, jev_server, "on"), "notify", "um")
    jev_server["status"] = 200
    jev_server["resp"] = "torto"
    run(_jev_env(e, jev_server, "on"), "notify", "dois")
    run({**_jev_env(e, jev_server, "on"), "TYPESAFE_API_KEY": ""}, "notify", "três")
    assert sent(log) == ["arb um", "arb dois", "arb três"]
    erros = [json.loads(l).get("error") for l in (d / "jev-shadow.jsonl").read_text().splitlines()]
    assert erros[0].startswith("HTTPError") and erros[2] == "no key" and erros[1]


def test_jev_resposta_cortada_acorda_o_arbitro(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    jev_server["cut"] = True
    run(_jev_env(e, jev_server, "on"), "notify", "quatro")
    assert sent(log) == ["arb quatro"]
    assert json.loads((d / "jev-shadow.jsonl").read_text())["error"].startswith("IncompleteRead")


def test_chave_do_settings_json_vale_sem_variavel(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    (tmp_path / ".claude").mkdir()
    (tmp_path / ".claude" / "settings.json").write_text(json.dumps({"env": {"TYPESAFE_API_KEY": "s"}}))
    jev_server["resp"] = _answers("act", 0.9)
    run({**_jev_env(e, jev_server, "shadow"), "TYPESAFE_API_KEY": ""}, "notify", "x")
    assert jev_server["auth"] == "Bearer s"


def test_settings_json_que_nao_e_objeto_acorda_o_arbitro(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    (tmp_path / ".claude").mkdir()
    (tmp_path / ".claude" / "settings.json").write_text("[]")
    run({**_jev_env(e, jev_server, "shadow"), "TYPESAFE_API_KEY": ""}, "notify", "y")
    assert sent(log) == ["arb y"]
    assert json.loads((d / "jev-shadow.jsonl").read_text())["error"] == "no key"


def test_notify_comum_nao_le_a_chave_do_runtime_config(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    (tmp_path / ".claude").mkdir()
    _runtime(tmp_path / ".claude", jev_api_key="rc-key")
    jev_server["resp"] = _answers("act", 0.9)
    run({**_jev_env(e, jev_server, "shadow"), "TYPESAFE_API_KEY": ""}, "notify", "x")
    assert jev_server["body"] is None
    assert sent(log) == ["arb x"]
    assert json.loads((d / "jev-shadow.jsonl").read_text())["error"] == "no key"


def test_alarme_acorda_sem_consultar_o_jev(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    jev_server["resp"] = _answers(p=0.99, veto=0)
    run(_jev_env(e, jev_server, "on"), "notify", "--alarm", "[vigia] rev parado")
    assert sent(log) == ["--tmux arb [vigia] rev parado"]
    assert jev_server["body"] is None
    assert not (d / "jev-shadow.jsonl").exists()


def _corpo_do_registro(d):
    """Cada linha do registro sem o `- <ts> · ` da frente."""
    return [l.split(" · ", 1)[1] for l in (d / "registro.md").read_text().splitlines()]


def test_registro_leva_prefixo_estavel_por_tipo(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    run(e, "notify", "[aviso] binário congelado")
    run(e, "notify", "--alarm", "[vigia] rev parado")
    run(e, "notify", "[decisao] preciso da tela")
    jev_server["resp"] = _answers()
    run(_jev_env(e, jev_server, "on"), "notify", "ok, recebido")
    corpo = _corpo_do_registro(d)
    assert "aviso: [aviso] binário congelado" in corpo
    assert "alarm: [vigia] rev parado" in corpo
    assert "notify → arbiter: [decisao] preciso da tela" in corpo
    assert "(jev: no action) ok, recebido" in corpo


def test_envio_falho_deixa_notify_failed_no_registro(env, tmp_path):
    d, _, e = env
    init(e, tmp_path)
    falho = tmp_path / "send-falho"
    falho.write_text("#!/bin/sh\necho sem rota >&2\nexit 3\n")
    falho.chmod(0o755)
    r = run({**e, "ORQ_SEND": str(falho)}, "notify", "--alarm", "[vigia] x parado", check=False)
    assert r.returncode == 2
    corpo = _corpo_do_registro(d)
    assert corpo[-2] == "alarm: [vigia] x parado"
    assert corpo[-1] == "notify FAILED: hangar-send arb failed (rc=3): sem rota"


def test_sombra_que_nao_grava_ainda_acorda_o_arbitro(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path)
    (d / "jev-shadow.jsonl").mkdir()          # open("a") num diretório: OSError
    jev_server["resp"] = _answers()
    r = run(_jev_env(e, jev_server, "shadow"), "notify", "ok")
    assert sent(log) == ["arb ok"]
    assert "jev-shadow.jsonl not written" in r.stderr


def test_evento_gravado_com_envio_falho_diz_como_reenviar(env, tmp_path):
    d, _, e = env
    init(e, tmp_path)
    run(e, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev")
    falho = tmp_path / "send-falho"
    falho.write_text("#!/bin/sh\nexit 3\n")
    falho.chmod(0o755)
    e2 = {**e, "ORQ_SEND": str(falho)}
    r = run(e2, "event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova",
            "--sessao", "rev", check=False)
    assert r.returncode == 2
    assert "The event IS recorded: do not run `orq event` again" in r.stderr
    assert "Resend with: hangar-send ex 'APROVA Task 1 round 1:" in r.stderr
    assert json.loads((d / "eventos.jsonl").read_text().splitlines()[-1])["resultado"] == "aprova"
    r = run(e2, "event", "veredito", "--task", "1", "--rodada", "2", "--resultado", "devolvido",
            "--sessao", "rev", "--motivo", "m", check=False)
    assert "Resend with: orq notify '[decisao] Task 1 round 2: devolvido. Report: m'" in r.stderr


def _stash(g, r, content="2\n"):
    """a.txt com `content` no stage, congelado como stash guardado; devolve o hash."""
    (r / "a.txt").write_text(content)
    g("add", "a.txt")
    h = g("stash", "create")
    g("stash", "store", "-m", "round", h)
    return h


def _code_ok(e, h, rnd=1):
    run(e, "event", "entrega", "--task", "1", "--rodada", str(rnd), "--fase", "codigo", "--commit", h)
    run(e, "event", "veredito", "--task", "1", "--rodada", str(rnd), "--fase", "codigo",
        "--resultado", "aprova", "--sessao", "rev")


def _fases_init(e, r, tmp_path):
    run(e, "init", "--arbiter", "arb", "--repo", str(r), "--contract", str(tmp_path / "c.md"), "--plan", plano(tmp_path))
    run(e, "event", "task_inicio", "--task", "1", "--titulo", "t", "--executor", "ex", "--par", "rev")


def test_codigo_aprovado_manda_provar_e_nao_commitar(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    _fases_init(e, r, tmp_path)
    h = _stash(g, r)
    _code_ok(e, h)
    msg = sent(log)[-1]
    assert msg.startswith("ex CODE OK Task 1 round 1")
    assert f"--fase prova --commit {h}" in msg
    assert "Do not commit yet" in msg
    assert not any(m.startswith("arb ") for m in sent(log))
    assert run(e, "ball").stdout.split() == ["ex"]


def test_prova_so_entra_com_o_stash_do_codigo_aprovado(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    _fases_init(e, r, tmp_path)
    h1 = _stash(g, r, "2\n")
    antes = (d / "eventos.jsonl").read_text()
    bad = run(e, "event", "entrega", "--task", "1", "--rodada", "1", "--fase", "prova",
              "--commit", h1, check=False)
    assert bad.returncode != 0
    assert "the proof must run on the approved code" in bad.stderr
    assert (d / "eventos.jsonl").read_text() == antes
    _code_ok(e, h1)
    outro = _stash(g, r, "3\n")
    bad = run(e, "event", "entrega", "--task", "1", "--rodada", "2", "--fase", "prova",
              "--commit", outro, check=False)
    assert bad.returncode != 0
    assert "the proof must run on the approved code" in bad.stderr
    run(e, "event", "entrega", "--task", "1", "--rodada", "2", "--fase", "prova", "--commit", h1[:8])
    assert run(e, "ball").stdout.split() == ["rev"]


def test_prova_depois_de_correcao_usa_o_codigo_aprovado_mais_novo(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    _fases_init(e, r, tmp_path)
    h1 = _stash(g, r, "2\n")
    _code_ok(e, h1, 1)
    run(e, "event", "entrega", "--task", "1", "--rodada", "2", "--fase", "prova", "--commit", h1)
    n = len(sent(log))
    run(e, "event", "veredito", "--task", "1", "--rodada", "2", "--fase", "prova",
        "--resultado", "reprova", "--sessao", "rev")
    assert len(sent(log)) == n
    assert run(e, "ball").stdout.split() == ["ex"]
    h3 = _stash(g, r, "3\n")
    _code_ok(e, h3, 3)
    bad = run(e, "event", "entrega", "--task", "1", "--rodada", "4", "--fase", "prova",
              "--commit", h1, check=False)
    assert bad.returncode != 0
    run(e, "event", "entrega", "--task", "1", "--rodada", "4", "--fase", "prova", "--commit", h3)


def test_commit_so_depois_da_prova_aprovada(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    _fases_init(e, r, tmp_path)
    h = _stash(g, r)
    _code_ok(e, h)
    g("commit", "-qm", "t1")
    head = g("rev-parse", "HEAD")
    out = run(e, "commit", "--task", "1", "--hash", head, check=False)
    assert out.returncode == 1
    assert "no APROVA for Task 1" in out.stdout
    run(e, "event", "entrega", "--task", "1", "--rodada", "2", "--fase", "prova", "--commit", h)
    run(e, "event", "veredito", "--task", "1", "--rodada", "2", "--fase", "prova",
        "--resultado", "aprova", "--sessao", "rev")
    assert sent(log)[-1].startswith("ex APROVA Task 1 round 2")
    assert "ok" in run(e, "commit", "--task", "1", "--hash", head).stdout


def test_veredito_sem_a_fase_da_entrega_e_recusado(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    _fases_init(e, r, tmp_path)
    h = _stash(g, r)
    run(e, "event", "entrega", "--task", "1", "--rodada", "1", "--fase", "codigo", "--commit", h)
    antes = (d / "eventos.jsonl").read_text()
    bad = run(e, "event", "veredito", "--task", "1", "--rodada", "1", "--resultado", "aprova",
              "--sessao", "rev", check=False)
    assert bad.returncode != 0
    assert ("verdict phase must match the delivered round: round 1 was delivered with --fase codigo"
            in bad.stderr)
    assert (d / "eventos.jsonl").read_text() == antes
    assert sent(log) == []
    run(e, "event", "veredito", "--task", "1", "--rodada", "1", "--fase", "codigo",
        "--resultado", "aprova", "--sessao", "rev")
    assert sent(log)[-1].startswith("ex CODE OK Task 1 round 1")


def test_prova_grava_o_stash_inteiro_mesmo_com_prefixo(env, repo, tmp_path):
    d, log, e = env
    r, g = repo
    _fases_init(e, r, tmp_path)
    h = _stash(g, r)
    _code_ok(e, h)
    run(e, "event", "entrega", "--task", "1", "--rodada", "2", "--fase", "prova", "--commit", h[:6])
    ev = json.loads((d / "eventos.jsonl").read_text().splitlines()[-1])
    assert ev["fase"] == "prova" and ev["commit"] == h


# ── orquestrar-auto: init --auto, linha do tempo e triagem ──────────────────


def linha_do_tempo(d):
    p = d / f"timeline-{d.name}.jsonl"
    return [json.loads(l) for l in p.read_text().splitlines()] if p.exists() else []


def test_init_auto_grava_a_marca_e_os_modos(env, tmp_path):
    d, _, e = env
    init(e, tmp_path, flags=("--auto",))
    cfg = json.loads((d / "orq.json").read_text())
    assert (cfg["auto"], cfg["jev"], cfg["regex"]) == (True, "on", "shadow")
    init(e, tmp_path, flags=("--auto", "--jev", "on", "--regex", "on"))
    cfg = json.loads((d / "orq.json").read_text())
    assert (cfg["jev"], cfg["regex"]) == ("on", "on")
    assert "auto jev=on regex=on" in (d / "registro.md").read_text()


def test_modo_sem_auto_e_recusado_e_init_comum_nao_ganha_marca(env, tmp_path):
    d, _, e = env
    init(e, tmp_path)
    c = tmp_path / "regras.md"
    r = run(e, "init", "--arbiter", "arb", "--repo", str(tmp_path), "--contract", str(c),
            "--plan", plano(tmp_path), "--regex", "on", check=False)
    assert r.returncode == 2 and "only apply with --auto" in r.stderr
    assert set(json.loads((d / "orq.json").read_text())) == {"arbiter", "repo", "contract", "untouchables", "plan"}


def test_execucao_comum_nao_usa_regex_nem_linha_do_tempo(env, tmp_path):
    d, log, e = env
    init(e, tmp_path)
    run(e, "notify", "janela de prova fechada")
    assert sent(log) == ["arb janela de prova fechada"]
    assert not list(d.glob("timeline-*"))


def test_auto_sem_chave_regex_so_anotando_acorda_e_marca_teria_descartado(env, tmp_path):
    d, log, e = env
    init(e, tmp_path, flags=("--auto",))
    run(e, "notify", "janela de prova fechada")
    assert sent(log) == ["arb janela de prova fechada"]
    [t] = linha_do_tempo(d)
    assert t["kind"] == "would_drop" and t["task"] is None
    assert t["text"] == "teria descartado (regex: janela); acordou o árbitro: janela de prova fechada"


def _quem(tmp_path, nome, aviso=False):
    """--whoami falso: imprime `nome`; com `aviso`, também o aviso do fallback do me()."""
    f = tmp_path / f"whoami-{nome}"
    extra = 'echo "aviso: sessão sem CP_SESSION_NAME válido" >&2\n' if aviso else ""
    f.write_text(f'#!/bin/sh\n[ "$1" = "--whoami" ] || exit 9\n{extra}echo "{nome}"\n')
    f.chmod(0o755)
    return str(f)


def test_auto_grava_o_remetente_do_recado(env, tmp_path):
    d, log, e = env
    init(e, tmp_path, flags=("--auto",))
    run({**e, "ORQ_WHOAMI": _quem(tmp_path, "w-t4")}, "notify", "[decisao] T4: pode?")
    run({**e, "ORQ_WHOAMI": _quem(tmp_path, "w-t4")}, "notify", "--alarm", "[vigia] x parado")
    run({**e, "ORQ_WHOAMI": _quem(tmp_path, "cli")}, "notify", "[decisao] T4: e agora?")
    run({**e, "ORQ_WHOAMI": _quem(tmp_path, "outra", aviso=True)}, "notify", "[decisao] T4: e isto?")
    a, b, c, x = linha_do_tempo(d)
    assert (a["from"], b["from"], c["from"], x["from"]) == ("w-t4", "vigia", None, None)
    assert sent(log)[0] == "arb [decisao] T4: pode?"


def test_entrega_em_execucao_auto_vira_linha_do_tempo(env, tmp_path):
    d, _, e = env
    init(e, tmp_path, flags=("--auto",))
    (d / "advance.log").mkdir()   # sem passada do advance em segundo plano (molde de test_orq_advance.py)
    run(e, "event", "task_inicio", "--task", "4", "--titulo", "t", "--executor", "ex", "--par", "rev")
    run(e, "event", "entrega", "--task", "4", "--rodada", "2", "--commit", "3b799e6665ba59f7801a11e5836d9f5f62772c46")
    # O spawn_advance que falha grava outra linha depois: procurar pela frase, nunca por [-1].
    assert {"kind": "advance", "task": 4, "text": "T4 entregou a rodada 2 · 3b799e6"}.items() <= next(
        l for l in linha_do_tempo(d) if l["text"].startswith("T4 entregou")).items()


def test_auto_regex_ligada_descarta_com_texto_inteiro(env, tmp_path):
    d, log, e = env
    init(e, tmp_path, flags=("--auto", "--regex", "on"))
    run(e, "notify", "T4 rodada 2 entregue ao revisor")
    run(e, "notify", "Peço a tela")
    assert sent(log) == ["arb Peço a tela"]
    assert "(regex: no action) T4 rodada 2 entregue ao revisor" in _corpo_do_registro(d)
    assert [(t["kind"], t["text"]) for t in linha_do_tempo(d)] == [
        ("dropped", "recado registrado sem acordar o árbitro (regex: entrega): T4 rodada 2 entregue ao revisor"),
        ("woke", "acordou o árbitro: Peço a tela"),
    ]


def test_auto_marcado_e_alarme_acordam_sem_triagem(env, tmp_path):
    d, log, e = env
    init(e, tmp_path, flags=("--auto", "--regex", "on"))
    run(e, "notify", "[decisao] janela de prova fechada")
    run(e, "notify", "--alarm", "[vigia] janela de prova fechada")
    assert sent(log) == ["arb [decisao] janela de prova fechada", "--tmux arb [vigia] janela de prova fechada"]
    assert [t["kind"] for t in linha_do_tempo(d)] == ["woke", "woke"]


def test_auto_com_chave_o_jev_decide_no_modo_do_orq_json(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path, flags=("--auto", "--jev", "on"))
    jev_server["resp"] = _answers()
    # ORQ_JEV do ambiente não manda no modo da execução auto: só "off" desliga o Jev.
    run(_jev_env(e, jev_server, "shadow"), "notify", "Peço a tela")
    assert sent(log) == []
    assert "(jev: no action) Peço a tela" in _corpo_do_registro(d)
    assert linha_do_tempo(d)[-1]["text"] == "recado registrado sem acordar o árbitro (jev): Peço a tela"
    init(e, tmp_path, flags=("--auto", "--jev", "shadow"))
    run(_jev_env(e, jev_server, "on"), "notify", "ok")
    assert sent(log) == ["arb ok"]
    assert linha_do_tempo(d)[-1]["text"] == "teria descartado (jev); acordou o árbitro: ok"


def test_auto_usa_a_chave_do_runtime_config(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path, flags=("--auto", "--jev", "shadow"))
    (tmp_path / ".claude").mkdir()
    _runtime(tmp_path / ".claude", jev_api_key="rc-key")
    jev_server["resp"] = _answers("act", 0.9)
    run({**_jev_env(e, jev_server, "shadow"), "TYPESAFE_API_KEY": ""}, "notify", "x")
    assert jev_server["auth"] == "Bearer rc-key"
    assert linha_do_tempo(d)[-1]["kind"] == "woke"


def test_auto_jev_com_erro_cai_na_regex(env, tmp_path, jev_server):
    d, log, e = env
    init(e, tmp_path, flags=("--auto", "--jev", "on", "--regex", "on"))
    jev_server["status"] = 529
    run(_jev_env(e, jev_server, "on"), "notify", "janela de prova fechada")
    assert sent(log) == []
    assert linha_do_tempo(d)[-1]["text"].startswith("recado registrado sem acordar o árbitro (regex: janela)")
    assert json.loads((d / "jev-shadow.jsonl").read_text())["error"].startswith("HTTPError")


def test_auto_envio_falho_vira_falha_na_linha_do_tempo(env, tmp_path):
    d, _, e = env
    init(e, tmp_path, flags=("--auto",))
    falho = tmp_path / "send-falho"
    falho.write_text("#!/bin/sh\nexit 3\n")
    falho.chmod(0o755)
    r = run({**e, "ORQ_SEND": str(falho)}, "notify", "Peço a tela", check=False)
    assert r.returncode == 2
    [t] = linha_do_tempo(d)
    assert t["kind"] == "failed" and t["text"].endswith(": Peço a tela")
