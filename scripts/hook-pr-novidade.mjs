#!/usr/bin/env node
// Hook (PreToolUse, Bash) — antes de `gh pr create`: recusa o PR cuja descrição não tem "## Revisão local" (aviso
// antecipado no Claude Code; quem barra em qualquer harness é o job `description` do gate.yml) e
// lembra a novidade quando o PR muda tela do app ou traz commit feat sem arquivo em docs/novidades/ (a novidade
// não bloqueia: quem barra é o portão).
// O check é scripts/check-novidade.sh, o mesmo que o CI roda.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

let dados;
try {
  dados = JSON.parse(readFileSync(0, 'utf8'));
} catch {
  process.exit(0);
}
// Só o trecho que É a chamada conta, não texto entre aspas.
function trechos(texto) {
  const saida = [];
  let atual = '', aspas = '';
  for (let i = 0; i < texto.length; i++) {
    const c = texto[i];
    if (aspas) {
      if (c === '\\' && aspas === '"') { atual += c + (texto[++i] ?? ''); continue; }
      if (c === aspas) aspas = '';
      atual += c;
    } else if (c === "'" || c === '"') {
      aspas = c; atual += c;
    } else if (c === '\\') {
      atual += c + (texto[++i] ?? '');
    } else if (';&|(\n'.includes(c)) {
      saida.push(atual); atual = '';
    } else {
      atual += c;
    }
  }
  saida.push(atual);
  return saida;
}
let pasta = dados?.cwd || process.cwd();
let achado = null;
for (const t of trechos(dados?.tool_input?.command ?? '')) {
  const cd = t.match(/^\s*cd\s+(['"]?)([^'"\s]+)\1\s*$/);
  if (cd) pasta = resolve(pasta, cd[2].replace(/^~(?=\/|$)/, homedir()));
  achado = t.match(/^\s*((?:(?:\w+=\S*|then|do|else|command|env|sudo|time|!|\{)\s+)*)gh\s+(?:(?:-R|--repo)[ =]\S+\s+)?pr\s+create\b(.*)$/s);
  if (achado) break;
}
if (!achado) process.exit(0);
const comando = achado[2].replace(/'[^']*'|"(?:\\.|[^"\\])*"/g, m => (/^['"][^\s'"]+['"]$/.test(m) ? m.slice(1, -1) : '""'));
if (/(?:^|\s)(?:-h|--help|--dry-run)\b/.test(comando)) process.exit(0);


const opcao = (curta, longa) => comando.match(new RegExp(`(?:^|\\s)(?:${curta}|${longa})[ =]+(\\S+)`))?.[1];

// A descrição pode vir inline (`--body`, heredoc) ou de arquivo (`--body-file`). Arquivo que o hook não consegue
// ler (stdin, variável de shell) não é recusado: sem ver o texto, a trava fica com quem revisa o PR.
const repoAlvo = opcao('-R', '--repo');
let raizHangar = false;
try {
  const topo = execFileSync('git', ['-C', pasta, 'rev-parse', '--show-toplevel'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  raizHangar = existsSync(join(topo, 'scripts', 'hook-pr-novidade.mjs'));
} catch {}
if (raizHangar && (!repoAlvo || /\/hangar$/.test(repoAlvo))) {
  let corpo = dados?.tool_input?.command ?? '';
  let corpoVisto = true;
  const arquivo = achado[2].match(/(?:^|\s)(?:-F|--body-file)(?:\s+|=)(?:'([^']*)'|"([^"]*)"|(\S+))/);
  if (arquivo) {
    const caminho = (arquivo[1] ?? arquivo[2] ?? arquivo[3]).replace(/^(?:~|\$HOME|\$\{HOME\})(?=\/|$)/, homedir());
    try {
      corpo += '\n' + readFileSync(resolve(pasta, caminho), 'utf8');
    } catch {
      corpoVisto = false;
    }
  }
  // A mesma regra do título está em scripts/check-local-review.py, que o portão roda.
  if (corpoVisto && !/(?:^|["']|\\n)[ \t]*##[ \t]+Revisão local\b/m.test(corpo)) {
    console.log(JSON.stringify({
      hookSpecificOutput: {
        hookEventName: 'PreToolUse',
        permissionDecision: 'deny',
        permissionDecisionReason:
          '[revisão] PR recusado: a descrição não tem a seção "## Revisão local" (CLAUDE.md, "Revisão de código": ' +
          'o PR nasce pronto para mesclar). Antes de abrir: mescle a origin/main, rode a skill simplify e depois ' +
          'code-review high no diff, confira as regras do CLAUDE.md e de docs/decisoes/ que o diff toca e corrija o ' +
          'que achar. Depois abra o PR com --body ou --body-file contendo "## Revisão local" (o commit em que a ' +
          'revisão rodou e o que ela achou) e, se o PR muda uma regra, "## Regras alteradas" com o motivo. ' +
          '--fill e --web não levam essa seção.',
      },
    }));
    process.exit(0);
  }
}

function avisar(novidade) {
  if (novidade) {
    console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: 'PreToolUse', additionalContext: novidade } }));
  }
  process.exit(0);
}

const git = (cwd, ...args) =>
  execFileSync('git', ['-C', cwd, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();

let raiz, ponta, origem;
try {
  raiz = git(pasta, 'rev-parse', '--show-toplevel');
  const head = opcao('-H', '--head');
  const base = opcao('-B', '--base');
  let alvo = 'origin/main';
  try { alvo = git(raiz, 'rev-parse', '--abbrev-ref', 'origin/HEAD'); } catch {}
  if (base) alvo = `origin/${base}`;
  // `--head usuario:branch` (fork) vira só o branch; o branch do checkout atual é o próprio HEAD.
  const branch = head?.split(':').pop();
  const atual = git(raiz, 'rev-parse', '--abbrev-ref', 'HEAD');
  ponta = git(raiz, 'rev-parse', '--verify', `${branch && branch !== atual ? `origin/${branch}` : 'HEAD'}^{commit}`);
  origem = git(raiz, 'merge-base', alvo, ponta);
} catch {
  // Sem base resolvível a novidade se cala; quem confere o PR é o portão do CI.
  avisar('');
}
const script = join(raiz, 'scripts', 'check-novidade.sh');
if (!existsSync(script)) avisar('');

const env = { ...process.env };
delete env.GITHUB_ACTIONS;
const r = spawnSync('bash', [script, `${origem}..${ponta}`], { cwd: raiz, encoding: 'utf8', env });
const aviso = (r.stderr || '').trim();
// Worktree de branch antiga ainda tem o check que só avisava (saída 0, "aviso:").
const falta = (r.status === 1 && aviso.startsWith('falta:')) || (r.status === 0 && aviso.startsWith('aviso:'));
if (!falta) avisar('');

avisar(
  `[novidade] O portão do PR falha sem ela. ${aviso.replace(/^(falta|aviso):\s*/, '')}\n` +
    'Antes de abrir o PR, invoque a skill hangar-novidade (escreve docs/novidades/<data>-<nome>.md e, ' +
    'se for recurso novo visível, a animação e a dica do tour). Se a pessoa não percebe nada, siga com o PR e ' +
    "registre 'HANGAR_SEM_NOVIDADE: <motivo>' num commit.",
);
