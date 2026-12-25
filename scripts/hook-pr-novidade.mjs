#!/usr/bin/env node
// Hook (PreToolUse, Bash) — antes de `gh pr create`: recusa o PR cuja descrição não tem "## Revisão local" e o PR
// que falha nas travas de diff do portão (scripts/check-pr-locally, o mesmo comando do job `regras` do gate.yml).
// É o aviso antecipado no Claude Code; quem barra em qualquer harness é o portão.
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
const reasons = [];
if (raizHangar && (!repoAlvo || /\/hangar$/.test(repoAlvo))) {
  reasons.push(...diffChecks());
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
  // A mesma regra do título está em scripts/check-local-review.py, que o portão roda; aqui o texto é o comando cru.
  if (corpoVisto && !/(?:^|["']|\\n)[ \t]*##[ \t]+Revisão local\b/m.test(corpo)) {
    reasons.push(
      '[revisão] A descrição não tem a seção "## Revisão local" (AGENTS.md, "Revisão de código": ' +
        'o PR nasce pronto para mesclar). Antes de abrir: mescle a origin/main, rode as skills simplify e ' +
        'code-review high em paralelo sobre o mesmo diff (origin/main...HEAD), só para achados ' +
        '(o simplify aplica sozinho: peça que só relate), e confira as regras do AGENTS.md e de docs/decisoes/ que o diff toca. Com os dois de volta, junte ' +
        'todas as correções e releia uma vez só o diff delas; nova rodada só se a correção mudou o desenho ou a ' +
        'releitura achou defeito. Depois abra o PR com --body ou --body-file contendo "## Revisão local" (o commit em que a ' +
        'revisão rodou e o que ela achou) e, se o PR muda uma regra, "## Regras alteradas" com o motivo. ' +
        '--fill e --web não levam essa seção.',
    );
  }
}
if (reasons.length) {
  console.log(JSON.stringify({
    hookSpecificOutput: {
      hookEventName: 'PreToolUse',
      permissionDecision: 'deny',
      permissionDecisionReason: `PR recusado.\n${reasons.join('\n\n')}`,
    },
  }));
}

// As mesmas travas do job regras do gate.yml; sem script (worktree antiga) ou sem base comparável, o portão confere.
function diffChecks() {
  const git = (cwd, ...args) =>
    execFileSync('git', ['-C', cwd, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  let raiz, ponta;
  try {
    raiz = git(pasta, 'rev-parse', '--show-toplevel');
    // `--head usuario:branch` (fork) vira só o branch; o branch do checkout atual é o próprio HEAD.
    const branch = opcao('-H', '--head')?.split(':').pop();
    const atual = git(raiz, 'rev-parse', '--abbrev-ref', 'HEAD');
    ponta = git(raiz, 'rev-parse', '--verify', `${branch && branch !== atual ? `origin/${branch}` : 'HEAD'}^{commit}`);
  } catch {
    return [];
  }
  const script = join(raiz, 'scripts', 'check-pr-locally');
  if (!existsSync(script)) return [];
  const base = opcao('-B', '--base');
  const env = { ...process.env };
  delete env.GITHUB_ACTIONS;
  const r = spawnSync('bash', [script, '--quiet', '--head', ponta, ...(base ? ['--base', `origin/${base}`] : [])],
    { cwd: raiz, encoding: 'utf8', env });
  if (r.status !== 1) return [];
  return [
    '[portão] As travas de diff do portão falham (scripts/check-pr-locally, o mesmo comando do job regras do ' +
      `gate.yml). Corrija; cada trava diz o próprio escape.\n${`${r.stdout || ''}${r.stderr || ''}`.trim()}`,
  ];
}
