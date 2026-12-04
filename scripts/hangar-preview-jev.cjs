#!/usr/bin/env node
'use strict';
// hangar-preview objetivo | confere — a parte do hangar-preview que segue no Node: o laço do Jev (shell/jev_objetivo.cjs
// e shell/jev_roteiro.cjs). Os outros verbos são do `hangar-server preview`, que repassa estes dois para cá com os
// mesmos argumentos; a tool `browser_goal`/`browser_check` do MCP chama este arquivo direto.
// O transporte (sessão, `/cmd` do app desktop, `browser-cmd` do servidor) é o mesmo do `hangar-server preview`.
const { execFileSync } = require('node:child_process');
const { accessSync, appendFileSync, constants, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, unlinkSync } = require('node:fs');
const { randomUUID } = require('node:crypto');
const { homedir, tmpdir } = require('node:os');
const { delimiter, dirname, join, resolve } = require('node:path');
const jev = require('../shell/jev_objetivo.cjs');
const roteiro = require('../shell/jev_roteiro.cjs');
const logs = require('../shell/log.cjs');

const DIR = join(homedir(), '.hangar', 'nav');
const PRONTO_MS = 20_000;
// Endereço do navegador da sessão, para a frase de reabertura quando o app cai no meio do comando.
let urlAberta = '';

function erro(msg, codigo = 1) {
  console.error(`hangar-preview: ${msg}`);
  process.exit(codigo);
}

// --- argumentos ---
const args = process.argv.slice(2);
const flags = {};
const pos = [];
for (let i = 0; i < args.length; i++) {
  if (args[i] === '--sessao') flags.sessao = args[++i];
  else if (args[i] === '--aba') flags.aba = Number(args[++i]);
  else if (args[i] === '--dados') flags.dados = args[++i];
  else if (args[i] === '--passos') flags.passos = args[++i];
  else if (args[i] === '--permitir-risco') flags.permitirRisco = true;
  else if (args[i] === '--refazer') flags.refazer = true;
  else if (args[i] === '--pasta') {
    flags.pasta = args[++i];
    if (!flags.pasta || flags.pasta.startsWith('--')) erro('--pasta precisa do diretório: --pasta automacao/gravacoes');
  }
  else if (args[i] === '--cwd') flags.cwd = args[++i];
  else if (args[i] === '--cdp' || args[i] === '--alvo') {
    // Sem valor, o comando caía calado no navegador da sessão (ou em qualquer página de fora).
    const flag = args[i];
    const valor = args[++i];
    if (!valor || valor.startsWith('--')) erro(`${flag} precisa de um valor: ${flag === '--cdp' ? '--cdp http://127.0.0.1:9222' : '--alvo /agenda'}`);
    flags[flag.slice(2)] = valor;
  }
  else pos.push(args[i]);
}
// Página de fora do app: quem conecta e confere o loopback é o app nativo; sessão e sidecar não entram.
const externo = (flags.cdp ?? process.env.HANGAR_PREVIEW_CDP ?? '').trim();
if (flags.alvo !== undefined && !externo) erro('--alvo só vale com --cdp <url>');
if (flags.aba != null && !Number.isInteger(flags.aba)) erro('--aba precisa do numero da aba (veja: hangar-preview tab list)');
const cmd = pos[0];
if (cmd !== 'objetivo' && cmd !== 'confere') erro(`só objetivo e confere rodam aqui (veio: ${cmd}); os outros verbos são do hangar-preview`);

// --- resolve a sessão (chave serverId::nome) ---
function nomeHeadless() {
  // Sessão SEM terminal: a chave do sidecar (env do processo) não muda no rename nem no /clear.
  const chave = process.env.CP_SESSION_KEY || process.env.HANGAR_CANO_KEY;
  if (!chave) return null;
  const pastas = ['claude-headless', 'codex-sessions']
    .map((nome) => join(homedir(), '.hangar', nome));
  for (const pasta of pastas) {
    try {
      for (const arq of readdirSync(pasta)) {
        if (!arq.endsWith('.json')) continue;
        try {
          const meta = JSON.parse(readFileSync(join(pasta, arq), 'utf8'));
          if (meta && meta.key === chave && meta.name) return String(meta.name);
        } catch { /* sidecar em escrita ou inválido */ }
      }
    } catch { /* esta família de sessão sem terminal nunca existiu nesta máquina */ }
  }
  return null;
}

function nomeSessao() {
  if (flags.sessao) return flags.sessao;
  const semTerminal = nomeHeadless();
  if (semTerminal) return semTerminal;
  // O carimbo do nascimento (posto pelo new_session do tmux.py) vem do env do PANE, então é imune
  // a qual cliente está anexado. Só vale se a sessão ainda se chamar assim: `rename-session` não
  // reescreve env de processo já rodando, e nome obsoleto endereçaria OUTRA sessão — pior que
  // nome ausente. O `=` força match exato (sem ele o tmux cai em prefix match).
  const carimbo = process.env.CP_SESSION_NAME;
  if (carimbo) {
    try {
      execFileSync('tmux', ['has-session', '-t', `=${carimbo}`], { stdio: 'ignore' });
      return carimbo;
    } catch { /* sessão renomeada, morta, ou sem tmux — cai no fallback */ }
  }
  if (process.env.TMUX) {
    try {
      const out = execFileSync('tmux', ['list-clients', '-F', '#{client_control_mode}\t#{session_name}'])
        .toString();
      const names = new Set();
      for (const line of out.split('\n').filter(Boolean)) {
        const fields = line.split('\t');
        if (fields.length !== 2 || !['0', '1'].includes(fields[0])) return null;
        if (fields[0] === '0' && fields[1]) names.add(fields[1]);
      }
      if (names.size === 1) return [...names][0];
    } catch { /* tmux indisponível */ }
  }
  return null;
}

function lerSidecars() {
  if (!existsSync(DIR)) return [];
  return readdirSync(DIR)
    // Arquivos com `_` são de processo (_srv.json: porta+token do servidor local; _pendentes.json:
    // marcadores do backend), não de um navegador.
    .filter((a) => a.endsWith('.json') && !a.startsWith('.') && !a.startsWith('_'))
    .map((a) => {
      try { return JSON.parse(readFileSync(join(DIR, a), 'utf8')); } catch { return null; }
    })
    .filter((s) => s && typeof s.chave === 'string');
}

// A URL da página aberta pelo app carrega `?page_ticket=` (ou `?token=`) até o shell limpar: nada
// que vai pro terminal (e daí pro transcript) mostra o valor.
function semToken(texto) {
  return String(texto).replace(/([?&](?:token|page_ticket)=)[^&#\s"']*/gi, '$1…');
}

function sidecarDa(nome) {
  const todos = lerSidecars();
  if (!todos.length) erro('nenhum navegador aberto em nenhuma sessão (abra o seu com: hangar-preview open <url>)');
  if (!nome) erro('não deu para identificar esta sessão — use --sessao <nome>. Vivos:\n' + todos.map((s) => `  ${s.chave}  ${semToken(s.url)}`).join('\n'));
  const achados = todos.filter((s) => s.chave === nome || s.chave.endsWith(`::${nome}`));
  if (achados.length === 1) { urlAberta = achados[0].url; return achados[0]; }
  if (!achados.length) erro(`a sessão "${nome}" não tem navegador aberto (abra com: hangar-preview open <url>). Vivos:\n` + todos.map((s) => `  ${s.chave}  ${semToken(s.url)}`).join('\n'));
  erro(`"${nome}" existe em mais de um servidor — use a chave completa:\n` + achados.map((s) => `  ${s.chave}`).join('\n'));
}

// O navegador da sessão fica no app que a mostrou por último: o de outra máquina (hora no servidor, verbo `host`)
// quando a mostrou depois do app desta (hora em `_focus.json`), ou quando este não existe. `list` e `folha` leem o
// que está aqui e não perguntam. Lido uma vez: o app que abre no meio do comando não rouba um `batch` em curso.
async function lastSeenElsewhere() {
  const name = nomeSessao();
  const token = name && ownerToken(() => '');
  // Sem nome ou sem token não há como perguntar: fica o app daqui, que não precisa deles.
  if (!token) return null;
  const unanswered = (reason) => {
    process.stderr.write(`aviso: não deu para saber se o app de outra máquina mostrou a sessão (${reason}); usando o navegador desta máquina\n`);
    return null;
  };
  try {
    const r = await fetch(`${BACKEND}/api/sessions/${encodeURIComponent(name)}/browser-cmd`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
      body: JSON.stringify({ verbo: 'host', args: [], deadline_ms: 1500 }),
      signal: AbortSignal.timeout(2000),
    });
    if (r.status === 409) return null;
    if (!r.ok) return unanswered(`servidor respondeu ${r.status}`);
    // Servidor sem o verbo o repassa ao app de lá e volta `erro:`: sem hora, fica o app daqui. `detached`: o app de
    // lá desligou depois de mostrar a sessão.
    const found = (await r.text()).match(/^ok: host (\d+)( detached)?/);
    return found ? { ms: Number(found[1]), attached: !found[2] } : null;
  } catch (err) {
    return unanswered(err.cause?.code || err.name || err.message);
  }
}

function localFocus() {
  try {
    const ms = JSON.parse(readFileSync(join(DIR, '_focus.json'), 'utf8'))[nomeSessao()];
    return typeof ms === 'number' ? ms : null;
  } catch {
    return null;
  }
}

// Com --cdp não há chave: a página é escolhida pelo endereço e pelo --alvo. Sem app local, o servidor acha o
// navegador pelo nome da sessão.
function chaveAlvo() {
  if (externo) return null;
  if (!remote) return sidecarDa(nomeSessao()).chave;
  return nomeSessao() || erro('não deu para identificar esta sessão — use --sessao <nome>');
}

// --- cliente do servidor local (Task 5) ---
const MSG_SHELL_FORA = externo
  ? 'erro: --cdp roda dentro do app desktop do Hangar, e ele nao esta aberto nesta maquina (ou esta reiniciando): abra o app e repita'
  : 'o app desktop do Hangar nao esta rodando nesta maquina. Se ele estava reiniciando (atualizacao), tente uma vez daqui a 15 s; falhou de novo, repetir nao adianta: avise o usuario que ele precisa abrir o app e siga sem o navegador embutido (o agent-browser serve)';

// O pid do `_srv.json` sabidamente sem processo, a mesma regra do MCP (`dead_pid` em crates/hangar-nav-client): sem pid, ou sem
// resposta clara do sistema, não decide. Decidir "morto" sem pid mandaria o verbo ao app de outra máquina.
function deadPid(raw) {
  const pid = typeof raw === 'string' ? Number(raw.trim()) : raw;
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try { process.kill(pid, 0); return false; } catch (err) { return err?.code === 'ESRCH'; }
}

function srv(sair = erro) {
  let dados;
  try {
    dados = JSON.parse(readFileSync(join(DIR, '_srv.json'), 'utf8'));
  } catch {
    return sair(MSG_SHELL_FORA);
  }
  if (deadPid(dados.pid)) return sair(MSG_SHELL_FORA);
  return dados;
}

// "Sem app" é só arquivo ausente: os apps o apagam ao fechar. Pid morto com o arquivo presente é o app daqui
// reiniciando ou caído: a recusa local diz isso, salvo quando outro app está com a sessão aberta. Corrompido ou
// ilegível mandaria o comando, calado, para outra máquina.
function localApp() {
  const arquivo = join(DIR, '_srv.json');
  try {
    JSON.parse(readFileSync(arquivo, 'utf8'));
    return true;
  } catch (err) {
    if (err.code === 'ENOENT') return false;
    return erro(`não deu para ler ${arquivo} (${err.message}): feche e reabra o app desktop`);
  }
}


// Só quando `localApp()` já leu o arquivo: aqui ele está presente e legível.
function localAppDead() {
  try {
    return deadPid(JSON.parse(readFileSync(join(DIR, '_srv.json'), 'utf8')).pid);
  } catch {
    return false;
  }
}

const BACKEND = `http://127.0.0.1:${process.env.PORT || 8765}`;

// Token do `~/.hangar/config/.env` ou, sem ele, do backend/.env ao lado do script, mesmo padrão do hangar-send.
// Lido uma vez: um `batch` chama o servidor a cada linha.
let ownerTokenCache;
function ownerToken(sair = erro) {
  if (ownerTokenCache) return ownerTokenCache;
  const repo = join(dirname(realpathSync(process.argv[1])), '..');
  const novo = join(homedir(), '.hangar', 'config', '.env');
  let token = '';
  try {
    token = readFileSync(existsSync(novo) ? novo : join(repo, 'backend', '.env'), 'utf8').match(/^CP_AUTH_TOKEN=(.+)$/m)?.[1]?.trim() ?? '';
  } catch { /* sem .env */ }
  if (!token) return sair('não achei CP_AUTH_TOKEN no ~/.hangar/config/.env nem no backend/.env do repo');
  return (ownerTokenCache = token);
}

// O prazo que o servidor espera o app; o `open` espera o navegador ficar pronto, o `login` espera a pessoa.
const deadlineFor = (verbo) => (verbo === 'login' ? 110_000 : verbo === 'open' ? PRONTO_MS : 45_000);

// Calculado uma vez no início do comando: o app que abre no meio não rouba um objetivo em curso.
let remote = false;

// O verbo pelo servidor desta máquina (`browser-cmd`), que o repassa ao app desktop com a sessão aberta.
// Uma linha no stderr por comando: quem lê sabe que o navegador não é o desta máquina.
let warnedRemote = false;
async function callServer(nome, verbo, cmdArgs, aba = flags.aba, sair = erro) {
  if (!warnedRemote) {
    warnedRemote = true;
    process.stderr.write('usando o navegador do app desktop de outra máquina, onde a sessão está aberta\n');
  }
  const prazo = deadlineFor(verbo);
  let r, texto;
  try {
    r = await fetch(`${BACKEND}/api/sessions/${encodeURIComponent(nome)}/browser-cmd`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${ownerToken()}`, 'Content-Type': 'application/json' },
      body: JSON.stringify({ verbo, args: cmdArgs, ...(aba != null ? { aba } : {}), deadline_ms: prazo }),
      signal: AbortSignal.timeout(prazo + 15_000),
    });
    texto = await r.text();
  } catch (err) {
    return sair(`o servidor do Hangar desta máquina não respondeu (${err.cause?.code || err.cause?.message || err.message})`);
  }
  if (r.ok) return { texto, codigo: texto.startsWith('erro:') ? 1 : 0 };
  let detalhe = {};
  try { detalhe = JSON.parse(texto).detail ?? {}; } catch { /* corpo sem JSON */ }
  if (r.status === 409 && detalhe.code === 'browser_host_none') {
    return sair(localApp()
      ? 'a sessão foi usada por último no app desktop de outra máquina, e ele não está mais ligado: abra a sessão no app desktop que você está usando e repita'
      : 'o app desktop não está aberto nesta máquina e nenhum app de outra máquina está com esta sessão aberta. Repetir não adianta: avise o usuário uma vez que ele precisa abrir a sessão no app desktop; até lá, siga sem o navegador embutido (o agent-browser serve)');
  }
  if (r.status === 403 && detalhe.code === 'browser_host_not_allowed') return sair('o app desktop recusou usar o navegador dele');
  return sair(detalhe.msg ? semToken(detalhe.msg) : `o servidor recusou: ${r.status} ${semToken(texto)}`);
}

// Para quem não pode encerrar o processo (as leituras depois do laço): a falha vira exceção.
const lancar = (msg) => { throw new Error(msg); };

// `aba` explícito (o batch manda por linha) vence o flag global.
async function chamar(chave, verbo, cmdArgs, aba = flags.aba, sair = erro) {
  if (remote) return callServer(chave, verbo, cmdArgs, aba, sair);
  const { porta, token } = srv(sair);
  let r, texto;
  try {
    r = await fetch(`http://127.0.0.1:${porta}/cmd`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
      // O token vai só ao app local; o CDP de fora quem abre é o app, sem credencial.
      body: JSON.stringify({ ...(externo ? { cdp: externo, alvo: flags.alvo } : { chave }), verbo, args: cmdArgs, ...(aba != null ? { aba } : {}) }),
    });
    texto = await r.text();
  } catch (err) {
    // Porta recusada com o app de fato fora (sem `_srv.json`): o pedido não chegou a lugar nenhum e vai pelo
    // servidor. Com o arquivo presente é o app daqui reiniciando: nunca vai para outra máquina.
    if (!externo && err.cause?.code === 'ECONNREFUSED' && !localApp()) return callServer(String(chave).split('::').pop(), verbo, cmdArgs, aba, sair);
    // App fechado ou reiniciado (a atualização reinicia) no meio do comando: frase, não a pilha do Node.
    if (externo) return sair(`o app desktop fechou ou reiniciou no meio do comando (${err.cause?.code || err.cause?.message || err.message}). Espere ele voltar e repita`);
    const reabrir = urlAberta ? `hangar-preview open '${semToken(urlAberta)}'` : 'hangar-preview open <url>';
    return sair(`o app desktop fechou ou reiniciou no meio do comando (${err.cause?.code || err.cause?.message || err.message}). Espere ele voltar e reabra o navegador com: ${reabrir}`);
  }
  // O servidor local responde SEMPRE 200 (é o texto que carrega erro: ...) — r.ok não basta.
  return { texto, codigo: r.ok && !texto.startsWith('erro:') ? 0 : 1 };
}

/**
 * Por que o `objetivo` não tem chave. O backend injeta `HANGAR_JEV=on|off` no nascimento da sessão;
 * com `off` a chave nem entra no processo, então daqui não dá para saber se ela existe cadastrada —
 * por isso a frase do `off` cobre os dois caminhos em vez de afirmar o que não se mediu.
 */
function semJev() {
  if (process.env.HANGAR_JEV === 'off') {
    return 'o Jev esta desligado nesta sessao. Abra uma com `hangar-send --new <nome> <cwd> --jev`'
      + ' (ou marque o Jev em "Mais opcoes" ao criar). Se a chave ainda nao foi cadastrada, ela fica'
      + ' em Configuracoes do servidor > Jev.';
  }
  return 'o Jev nao esta configurado nesta sessao. Cadastre a chave em Configuracoes do servidor >'
    + ' Jev e abra a sessao com --jev; em sessao aberta antes disso, TYPESAFE_API_KEY no ambiente'
    + ' tambem serve.';
}

// O LLM pequeno que escreve o valor de um campo no `objetivo` — o único ponto do laço em que um
// modelo de linguagem entra. Endpoint compatível com a OpenAI se o auxiliar tiver endereço;
// senão, um comando local que lê o pedido como argumento e imprime só o valor.
const TEXTO_CMD_PADRAO = 'claude -p --model claude-haiku-4-5-20251001';

// Lido igual aqui e na checagem de `problemaDoEscritor`: valor com espaço passava numa e quebrava na outra.
// O auxiliar da sessão chega em JEV_AUX_*; JEV_TEXTO_* posto no ambiente, mesmo vazio, é ordem de quem
// chamou (desligar o escritor num teste) e vence.
const DO_AUX = { JEV_TEXTO_BASE_URL: 'JEV_AUX_BASE_URL', JEV_TEXTO_API_KEY: 'JEV_AUX_API_KEY', JEV_TEXTO_MODELO: 'JEV_AUX_MODELO' };
const envTexto = (env, k) => String((k in DO_AUX && !(k in env) ? env[DO_AUX[k]] : env[k]) ?? '').trim();

// Crédito acabado ou chave recusada: a API não vai responder, e a ajuda cai para a sessão (o texto, para o comando local).
// O 400 só conta com o corpo falando de crédito ou chave: contexto grande ou modelo errado é falha daquele pedido.
const ACCOUNT_REFUSAL_400 = /credit|balance|billing|quota|api[ _-]?key|unauthori[sz]ed|permission/i;
const accountRefused = (err) => err?.accountRefused === true;

/** Um pedido ao endpoint compatível com a OpenAI; falha vira exceção com a chave mascarada e o `status` da resposta. */
function chatCompletions({ base, chave, modelo, esforco, quem, maxTokens = 600, esquema = null, avisar = () => {} }) {
  // Provedor que recusa `response_format` perde o esquema nesta execução e segue pelo pedido em texto.
  let comEsquema = Boolean(esquema);
  // Sem `temperature`: modelos novos (Haiku 5.5 na Anthropic) recusam o pedido inteiro com ele.
  return async (pedido) => {
    let r;
    let corpo;
    const enviar = async () => {
      r = await fetch(`${base}/chat/completions`, {
        method: 'POST',
        headers: { authorization: `Bearer ${chave}`, 'content-type': 'application/json' },
        body: JSON.stringify({ model: modelo, messages: [{ role: 'user', content: pedido }], max_tokens: maxTokens,
          ...(esforco ? { reasoning_effort: esforco } : {}),
          ...(comEsquema ? { response_format: { type: 'json_schema', json_schema: { name: 'resposta', strict: true, schema: esquema } } } : {}) }),
        signal: AbortSignal.timeout(60_000),
      });
      corpo = await r.text();
    };
    try {
      await enviar();
      if (comEsquema && r.status === 400 && /response_format|json_schema/i.test(corpo)) {
        const texto = `${quem} recusou o esquema JSON; seguindo sem ele (${jev.semChave(corpo, chave).slice(0, 400)})`;
        console.error(`hangar-preview: aviso: ${texto}`);
        avisar(texto);
        comEsquema = false;
        await enviar();
      }
    } catch (err) {
      throw new Error(err?.name === 'TimeoutError' ? `${quem} não respondeu em 60 s`
        : `${quem} falhou: ${jev.semChave(String(err?.message), chave).slice(0, 200)}`);
    }
    if (!r.ok) {
      // Classifica pelo corpo inteiro: o motivo pode vir depois do trecho que a mensagem guarda.
      const refused = [401, 402, 403].includes(r.status) || (r.status === 400 && ACCOUNT_REFUSAL_400.test(corpo));
      throw Object.assign(new Error(`${quem} recusou: ${r.status} ${jev.semChave(corpo, chave).slice(0, 200)}`), { status: r.status, accountRefused: refused });
    }
    try {
      return JSON.parse(corpo).choices?.[0]?.message?.content ?? '';
    } catch (err) {
      throw new Error(`${quem} falhou: ${jev.semChave(String(err?.message), chave).slice(0, 200)}`);
    }
  };
}

function escritorDeTexto(env = process.env, avisar = () => {}) {
  const cmd = (envTexto(env, 'JEV_TEXTO_CMD') || TEXTO_CMD_PADRAO).split(/\s+/);
  const localWriter = async (pedido) => {
    try {
      return execFileSync(cmd[0], [...cmd.slice(1), pedido], { encoding: 'utf8', timeout: 60_000 });
    } catch (err) {
      erro(`o modelo de texto falhou (${cmd[0]}): ${String(err.message).slice(0, 200)}`);
    }
  };
  if (!(envTexto(env, 'JEV_TEXTO_BASE_URL') && envTexto(env, 'JEV_TEXTO_API_KEY'))) return localWriter;
  const pedir = chatCompletions({
    base: envTexto(env, 'JEV_TEXTO_BASE_URL').replace(/\/$/, ''),
    chave: envTexto(env, 'JEV_TEXTO_API_KEY'),
    modelo: envTexto(env, 'JEV_TEXTO_MODELO') || 'gpt-4o-mini',
    esforco: envTexto(env, 'JEV_AUX_ESFORCO'),
    quem: 'o modelo de texto',
  });
  let refused = false;
  return async (pedido) => {
    if (refused) return localWriter(pedido);
    try {
      return await pedir(pedido);
    } catch (err) {
      if (!accountRefused(err)) erro(err.message);
      if (!executavel(cmd[0])) erro(`o modelo de texto recusou a conta (HTTP ${err.status}) e o comando local (${cmd[0]}) não está instalado`);
      refused = true;
      // Só o código: o corpo do provedor pode repetir parte da chave e fica fora do stderr e do trajeto.
      const texto = `o modelo de texto recusou a conta (HTTP ${err.status}); o texto sai do comando local (${cmd[0]})`;
      console.error(`hangar-preview: aviso: ${texto}`);
      avisar(texto);
      return localWriter(pedido);
    }
  };
}

function executavel(nome) {
  if (!nome) return false;
  // No Windows o execFileSync só roda .exe/.com: um .cmd passaria aqui e falharia no primeiro campo.
  const exts = process.platform !== 'win32' || /\.(exe|com)$/i.test(nome) ? [''] : ['.exe', '.com'];
  const dirs = /[\\/]/.test(nome) ? [''] : (process.env.PATH ?? '').split(delimiter).filter(Boolean);
  return dirs.some((d) => exts.some((x) => {
    try {
      const p = d ? join(d, nome + x) : nome + x;
      accessSync(p, constants.X_OK);
      return statSync(p).isFile();
    } catch {
      return false;
    }
  }));
}

/**
 * Configuração do escritor que não tem como funcionar, dita pelo nome do campo de Configurações do
 * servidor. Sem isto o erro só aparecia no primeiro campo a digitar, como ENOENT do valor do campo.
 */
function problemaDoEscritor(env = process.env) {
  const base = envTexto(env, 'JEV_TEXTO_BASE_URL');
  const chave = envTexto(env, 'JEV_TEXTO_API_KEY');
  const problemas = [];
  if (base) {
    if (base === String(env.JEV_ENDPOINT ?? '').trim() || /\/decisions\/?$|systemone/.test(base)) {
      problemas.push(`jev_aux_base_url ("${base}") e o endereco de decisoes do Jev; ali vai um endpoint`
        + ' compativel com a OpenAI, como https://openrouter.ai/api/v1');
    } else if (!chave) {
      problemas.push(`jev_aux_base_url esta preenchido e jev_aux_api_key esta vazio: preencha a chave do modelo auxiliar`);
    } else {
      return null;
    }
  }
  const comando = envTexto(env, 'JEV_TEXTO_CMD') || TEXTO_CMD_PADRAO;
  if (!executavel(comando.split(/\s+/)[0])) {
    problemas.push(`jev_texto_cmd ("${comando}", chave do runtime-config sem campo na tela) nao e um comando instalado; ali vai um comando que`
      + ` recebe o pedido como argumento e imprime so o valor, como "${TEXTO_CMD_PADRAO}"`);
  }
  return problemas.length ? problemas.join('; ') : null;
}

/**
 * Quem escolhe o passo quando o Jev fica sem alvo: só o modelo auxiliar configurado, nunca um
 * modelo fixo no código. Falta de endereço, chave ou modelo devolve o aviso no lugar do callback.
 * Com a ajuda pela sessão (`JEV_AUX_MODE=session`) não há callback nem aviso: a dúvida volta a quem chamou.
 * Recusa da conta (crédito, chave) faz o mesmo a partir dali: `sessionHelps()` passa a valer.
 */
function auxiliarDoObjetivo(env = process.env, avisar = () => {}) {
  if (String(env.JEV_AUX_MODE ?? '').trim() === 'session') return { sessionHelps: () => true };
  const base = envTexto(env, 'JEV_TEXTO_BASE_URL').replace(/\/$/, '');
  const chave = envTexto(env, 'JEV_TEXTO_API_KEY');
  const modelo = envTexto(env, 'JEV_TEXTO_MODELO');
  if (!base || !chave || !modelo) {
    return { aviso: 'o objetivo segue sem desempate pelo modelo auxiliar: jev_aux_base_url, jev_aux_api_key e jev_aux_modelo nao estao todos configurados' };
  }
  // Endereço do Jev no lugar do auxiliar: o aviso do escritor já diz o que corrigir.
  if (problemaDoEscritor(env)) return {};
  // Com raciocínio ligado, 600 tokens acabavam antes da resposta e o JSON vinha vazio.
  const pedir = chatCompletions({ base, chave, modelo, esforco: envTexto(env, 'JEV_AUX_ESFORCO'), quem: 'o modelo auxiliar', maxTokens: 4000, esquema: jev.ESQUEMA_DO_AUXILIAR, avisar });
  let refusal = null;
  const ajudar = async (pedido) => {
    if (refusal) throw refusal;
    try {
      return await pedir(pedido);
    } catch (err) {
      if (!accountRefused(err)) throw err;
      // Só o código: o corpo do provedor pode repetir parte da chave e fica fora do stderr e do trajeto.
      refusal = Object.assign(new Error(`o modelo auxiliar recusou a conta (HTTP ${err.status})`), { status: err.status });
      const texto = `${refusal.message}; a dúvida volta para a sessão`;
      console.error(`hangar-preview: aviso: ${texto}`);
      avisar(texto);
      throw refusal;
    }
  };
  return { ajudar, sessionHelps: () => refusal !== null };
}

const MAX_TRAJETOS = 50;

/**
 * Uma execução do `objetivo` em JSONL no log privado do Hangar: cada decisão com as probabilidades do
 * Jev e a resposta crua do auxiliar, para ver depois por que o objetivo parou. Falha de disco vira
 * aviso, nunca parada do laço. Valores de `--dados` (nome, CPF, credencial) saem trocados por
 * "(oculto)", e só o dono do sistema lê o arquivo.
 */
function abrirTrajeto(dados) {
  const dir = join(logs.dirLogs(), 'privado', 'objetivos');
  try {
    mkdirSync(dir, { recursive: true, mode: 0o700 });
  } catch (err) {
    console.error(`hangar-preview: aviso: trajeto nao gravado: ${String(err?.message).slice(0, 200)}`);
    return null;
  }
  // ponytail: poda só na abertura; as mais novas ficam. Outra execução pode ter apagado o mesmo arquivo.
  try {
    for (const n of readdirSync(dir).filter((x) => x.endsWith('.jsonl')).sort().slice(0, -(MAX_TRAJETOS - 1))) {
      try { unlinkSync(join(dir, n)); } catch { /* já apagado */ }
    }
  } catch { /* a poda nunca impede gravar */ }
  // Como aparecem dentro do JSON (escapados); valor curto demais casaria com texto comum.
  const valores = Object.values(dados ?? {}).filter((v) => typeof v === 'string' && v.length >= 3)
    .map((v) => JSON.stringify(v).slice(1, -1)).sort((a, b) => b.length - a.length);
  const arquivo = join(dir, `${new Date().toISOString().replace(/[:.]/g, '-')}-${process.pid}.jsonl`);
  let ativo = true;
  const gravar = (evento) => {
    if (!ativo) return;
    try {
      const linha = valores.reduce((t, v) => t.split(v).join('(oculto)'), JSON.stringify({ t: new Date().toISOString(), ...evento }));
      appendFileSync(arquivo, `${linha}\n`, { mode: 0o600 });
    } catch (err) {
      ativo = false;
      console.error(`hangar-preview: aviso: trajeto interrompido: ${String(err?.message).slice(0, 200)}`);
    }
  };
  return { arquivo, gravar };
}

/**
 * O print que vai ao Jev: `{ base64, width, height }`, ou `{ status, motivo }` quando não há o que
 * mandar. O arquivo temporário sai sempre; o Electron ignora o `--max` e o print grande cai no limite.
 */
let screenshotDirPath = null;
// O print da página pode ter dado sensível: fica numa pasta 0700 só deste processo, que sai com ele.
function screenshotDir() {
  if (!screenshotDirPath) {
    screenshotDirPath = mkdtempSync(join(tmpdir(), 'hangar-jev-'));
    process.on('exit', () => {
      try { rmSync(screenshotDirPath, { recursive: true, force: true }); } catch { /* o tmp do sistema limpa depois */ }
    });
    // Morto no prazo de quem chamou, o Node não dispara o 'exit' sozinho: sem isto o print ficava no /tmp.
    for (const [signal, code] of [['SIGTERM', 143], ['SIGINT', 130]]) process.once(signal, () => process.exit(code));
  }
  return screenshotDirPath;
}

async function captureScreenshot(chave) {
  let file = null;
  try {
    file = join(screenshotDir(), `${randomUUID()}.png`);
    const { texto, codigo } = await chamar(chave, 'shot', [file, '--max', String(jev.IMAGE_LIMITS.maxSide)], flags.aba, lancar);
    if (codigo !== 0) return { status: 'sem_print', motivo: semToken(texto).slice(0, 160) };
    let buf;
    try {
      buf = readFileSync(file);
    } catch {
      return { status: 'sem_print', motivo: 'o shot nao gravou o arquivo' };
    }
    const dim = jev.pngDimensions(buf);
    if (!dim) return { status: 'sem_print', motivo: 'o shot nao gravou um PNG' };
    if (!jev.imageWithinLimits(dim)) return { status: 'fora_do_limite', motivo: `${dim.width}x${dim.height}` };
    return { base64: buf.toString('base64'), ...dim };
  } catch (err) {
    return { status: 'sem_print', motivo: String(err?.message ?? err).slice(0, 160) };
  } finally {
    try { unlinkSync(file); } catch { /* o shot não chegou a gravar */ }
  }
}

/**
 * Pedido ao Jev com a reserva da imagem: recusado ou sem resposta com ela, o mesmo pedido sai sem, e a
 * imagem fica desligada pelo resto da execução. Só o erro do pedido sem imagem chega a quem chamou.
 */
function jevAsker(jevKey) {
  const { url, modelo, tipo } = jev.destinoDoJev(process.env);
  let disabled = false;
  const ask = async (estado, perguntas, imagem) => {
    let reason;
    if (imagem && !disabled) {
      try {
        return { answers: await jev.askJev({ url, modelo, chave: jevKey, estado, perguntas, imagem, tipo }), status: 'enviada' };
      } catch (err) {
        disabled = true;
        reason = err.message;
      }
    }
    // Sem o print, a pergunta de bloqueio falaria de uma tela que o Jev não recebeu.
    const { bloqueado, ...withoutBlock } = perguntas;
    const status = !imagem ? null : reason ? 'falhou' : 'desligada';
    return { answers: await jev.askJev({ url, modelo, chave: jevKey, estado, perguntas: withoutBlock }), status, reason };
  };
  ask.disabled = () => disabled;
  return ask;
}

async function main() {
  // `objetivo`/`confere` com a sessão aberta noutro app rodam com os verbos de lá, nunca num navegador velho daqui.
  const seenElsewhere = !externo ? await lastSeenElsewhere() : null;
  // App daqui caído e outro app ligado com a sessão: o de lá serve, e o `_focus.json` que o caído deixou não conta.
  remote = !externo && (!localApp()
    || (seenElsewhere !== null && ((seenElsewhere.attached && localAppDead())
      || (seenElsewhere.ms > (localFocus() ?? 0) && (seenElsewhere.attached || !localAppDead())))));

  if (cmd === 'confere') {
    const estado = pos.slice(1).join(' ').trim();
    if (!estado) erro('confere precisa do estado: hangar-preview confere "o dialogo fechou e a lista mostra o item novo"');
    const chaveJev = process.env.TYPESAFE_API_KEY;
    if (!chaveJev) erro(semJev(), 2);
    const chave = chaveAlvo();
    // O corte daqui (cabeça e cauda) é o que vale: o teto do snapshot só corta a cauda, onde a prova
    // pode estar, então ele recebe a página inteira.
    const snap = await chamar(chave, 'snapshot', ['--max', '1000000']);
    // Falta de chave, erro do snapshot e da chamada ao Jev saem 2: com 1, um laço `until confere`
    // giraria achando que a tela só não chegou lá. Navegador fechado ou shell fora do ar ainda saem 1
    // (helpers comuns).
    if (snap.codigo !== 0) erro(`o snapshot falhou: ${semToken(snap.texto.slice(0, 200))}`, 2);
    // A árvore vai ao Jev, fora da máquina: sem o token da URL.
    // value= de campo com nome de segredo ("Chave de API", "PIN") não vai ao Jev.
    let arvore = jev.mascararValores(semToken(snap.texto));
    // A prova pode estar no topo ou no fim da página; o miolo de uma lista longa é repetição.
    if (arvore.length > 100_000) arvore = `${arvore.slice(0, 50_000)}\n…\n${arvore.slice(-50_000)}`;
    const { url, modelo, tipo } = jev.destinoDoJev(process.env);
    const perguntas = jev.perguntaDeConfere(estado);
    let respostas;
    try {
      respostas = await jev.askJev({ url, modelo, chave: chaveJev, estado: arvore, perguntas });
    } catch (err) {
      erro(err.message, 2);
    }
    let { p, ok } = jev.chegouNoEstado(respostas);
    // Resposta em dúvida: a mesma pergunta vai de novo com o print. Recusado com imagem, fica a resposta
    // sem imagem que já veio (8A), e o print que não foi aparece no stderr.
    if (p >= jev.CONFERE_DOUBT_RANGE.min && p <= jev.CONFERE_DOUBT_RANGE.max) {
      const screenshot = await jev.withCaptureCeiling(() => captureScreenshot(chave))();
      let missing = screenshot.base64 ? null : `${screenshot.status}: ${screenshot.motivo ?? ''}`;
      if (screenshot.base64) {
        try {
          ({ p, ok } = jev.chegouNoEstado(await jev.askJev({ url, modelo, chave: chaveJev, estado: arvore, perguntas, imagem: screenshot, tipo }),
            jev.THRESHOLDS_WITH_SCREENSHOT));
        } catch (err) {
          missing = `falhou: ${err.message}`;
        }
      }
      if (missing) console.error(`hangar-preview: aviso: confere sem o print (${semToken(missing)})`);
    }
    console.log(`confere: ${p.toFixed(2)}`);
    process.exit(ok ? 0 : 1);
  }

  if (cmd === 'objetivo') {
    const objetivo = pos.slice(1).join(' ').trim();
    if (!objetivo) erro('objetivo precisa do texto: hangar-preview objetivo "faz login e abre a agenda"');
    const chaveJev = process.env.TYPESAFE_API_KEY;
    if (!chaveJev) erro(semJev());
    const chave = chaveAlvo();
    let dados;
    try {
      dados = flags.dados ? JSON.parse(flags.dados) : undefined;
    } catch {
      erro('--dados precisa ser um JSON de objeto: --dados \'{"nome":"Jefferson","plano":"Unimed"}\'');
    }

    // Configuração quebrada não impede o laço: clicar e preencher por --dados seguem funcionando, e o
    // campo que precisaria do escritor para com falta-dado.
    const problema = problemaDoEscritor();
    if (problema) console.error(`hangar-preview: aviso: modelo de texto inutilizavel: ${problema}`);
    const inicio = Date.now();
    const maxPassos = Number(flags.passos) > 0 ? Number(flags.passos) : 15;
    const trajeto = abrirTrajeto(dados);
    const gravar = trajeto?.gravar ?? (() => {});
    // Logo no começo: quem chamou mata o processo no prazo dele e perderia a linha do fim.
    if (trajeto) console.log(`trajeto: ${trajeto.arquivo}`);
    // Saída por erro() (navegador fora, escritor falhou) ou exceção também fecha o arquivo; o motivo
    // exato foi para o stderr.
    let fechado = false;
    process.on('exit', (codigo) => {
      if (!fechado) gravar({ tipo: 'fim', sucesso: false, parou: `saiu com codigo ${codigo} antes do fim do laco (motivo no stderr)` });
    });
    const { ajudar, aviso, sessionHelps } = auxiliarDoObjetivo(process.env, (texto) => gravar({ tipo: 'aviso', texto }));
    const askJevWithImage = jevAsker(chaveJev);
    const captureWithCeiling = jev.withCaptureCeiling(() => captureScreenshot(chave));
    if (aviso) console.error(`hangar-preview: aviso: ${aviso}`);
    // Só os nomes das chaves de --dados: os valores podem ser credenciais.
    gravar({ tipo: 'inicio', objetivo, dados: Object.keys(dados ?? {}), maxPassos, auxiliar: Boolean(ajudar),
      escritor: !problema, avisos: [problema, aviso].filter(Boolean) });
    const resultado = await roteiro.rodarComRoteiro({
      objetivo,
      dados,
      refazer: flags.refazer === true,
      // O MCP roda este script no cwd do backend: ele manda o da sessão em --cwd.
      // --pasta relativa é relativa ao cwd da sessão, não ao do backend.
      pasta: flags.pasta ? resolve(flags.cwd || process.cwd(), flags.pasta) : roteiro.pastaDe(flags.cwd || process.cwd()),
      reserva: flags.pasta ? [] : roteiro.reservaDe(flags.cwd || process.cwd()),
      maxPassos,
      permitirRisco: flags.permitirRisco === true,
      escreverTexto: problema ? undefined : escritorDeTexto(process.env, (texto) => gravar({ tipo: 'aviso', texto })),
      ajudar,
      registrar: gravar,
      log: (linha) => {
        const l = semToken(linha);
        console.log(l);
        gravar({ tipo: 'log', linha: l });
      },
      // Tudo que o navegador devolve vira estado enviado ao Jev: o token não sai da máquina.
      executar: async (verbo, args) => semToken((await chamar(chave, verbo, args)).texto),
      // Imagem desligada pelo 8A: o print não iria a lugar nenhum.
      capture: async () => (askJevWithImage.disabled() ? { status: 'desligada' } : captureWithCeiling()),
      // A imagem sai do estado antes do envio (nunca vai como campo cru) e o resultado volta no mesmo
      // objeto, para o laço saber se decidiu com print sem mudar a assinatura do `perguntar`.
      perguntar: async (estado, perguntas) => {
        const { __image: image, ...clean } = estado;
        try {
          const { answers, status, reason } = await askJevWithImage(clean, perguntas, image);
          if (image) Object.assign(image, { status }, reason ? { motivo: reason } : {});
          if (status === 'falhou') console.error(`hangar-preview: aviso: o Jev recusou o pedido com o print; seguindo sem print (${semToken(reason)})`);
          return answers;
        } catch (err) {
          gravar({ tipo: 'fim', sucesso: false, parou: err.message });
          fechado = true;
          erro(err.message);
        }
      },
    });
    gravar({ tipo: 'fim', sucesso: resultado.sucesso === true, parou: resultado.parou, falta: resultado.falta ?? null,
      roteiro: resultado.roteiro ?? null, feito: resultado.feito, segundos: (Date.now() - inicio) / 1000 });
    fechado = true;
    console.log(`\nparou: ${resultado.parou}`);
    // Parada por risco espera a ordem do usuário (permitir_risco), nunca o clique da sessão.
    if (sessionHelps?.() && resultado.sucesso !== true && !String(resultado.parou ?? '').startsWith('operacao arriscada')) {
      console.log('a decisão volta para esta sessão: veja a página com `shot` ou `snapshot --refs` e siga com click/fill, ou chame objetivo de novo com o que falta');
    }
    if (resultado.roteiro) console.log(`roteiro: ${resultado.roteiro}`);
    console.log(`jev: acoes=${resultado.jev.acoes} verificacao=${resultado.jev.verificacao} tempo=${((Date.now() - inicio) / 1000).toFixed(1)}s`);
    // Onde a página ficou, para quem chamou não precisar de um `url` e um `text` a mais. Falha aqui
    // vira rótulo, nunca o código de saída: quem decide é `resultado.sucesso`.
    const leitura = async (verbo) => {
      try {
        const { texto, codigo } = await chamar(chave, verbo, [], flags.aba, lancar);
        if (codigo !== 0) return `indisponivel (${semToken(texto.slice(0, 120))})`;
        const t = texto.replace(/^ok:\s*/, '').trim();
        // Só a url vem como literal JSON; o texto da página pode começar com aspas de verdade.
        return semToken(verbo === 'url' && t.startsWith('"') ? JSON.parse(t) : t);
      } catch (err) {
        return `indisponivel (${String(err?.message).slice(0, 120)})`;
      }
    };
    // Linha legível por máquina: quem chamou reinvoca com esse dado em --dados, sem interpretar a
    // frase acima. A página fica onde parou, então a segunda chamada continua dali. Sai antes das
    // leituras finais: se o app cair nelas, o resultado do laço já foi dito.
    if (resultado.falta) console.log(`falta-dado: ${resultado.falta}`);
    console.log(resultado.feito.length ? `acoes: ${resultado.feito.length}` : 'nenhuma acao executada');
    console.log(`url: ${await leitura('url')}`);
    const textoFinal = (await leitura('text')).replace(/\s+/g, ' ').trim();
    console.log(`texto: ${textoFinal.length > 300 ? `${textoFinal.slice(0, 300)}…` : textoFinal}`);
    // Código de saída é o que um script encadeando este comando lê. Sair 0 numa parada por teto de
    // passos ou por alvo sem confiança faria a automação seguir como se tivesse dado certo. O campo
    // `sucesso` vem do laço de propósito: amarrar isto ao texto de `parou` quebraria calado na
    // primeira vez que alguém mexesse na redação da frase.
    process.exit(resultado.sucesso ? 0 : 1);
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
