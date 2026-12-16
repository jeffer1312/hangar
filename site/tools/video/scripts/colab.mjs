import { execFile, execFileSync } from 'node:child_process';
import { existsSync, readdirSync, writeFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
import { homedir, hostname } from 'node:os';
import { join } from 'node:path';

const prefix = 'hangar-voz-';

export function colabHome(env = process.env) {
  return join(env.XDG_CONFIG_HOME || join(homedir(), '.config'), 'hangar', 'video', 'colab');
}

// A conta padrão é a do chaveiro da CLI; as seguintes entram por ADC, uma pasta cada.
export function accounts(home = colabHome()) {
  const list = [{ name: 'padrão', args: [], env: {} }];
  const names = existsSync(home) ? readdirSync(home).sort() : [];
  for (const name of names) {
    const credentials = join(home, name, 'adc.json');
    if (!existsSync(credentials)) continue;
    list.push({
      name,
      args: ['--auth', 'adc', '--config', join(home, name, 'sessions.json')],
      env: { GOOGLE_APPLICATION_CREDENTIALS: credentials },
    });
  }
  return list;
}

export function runColab(account, args, { timeout = 180000 } = {}) {
  return new Promise(done => {
    execFile('colab', [...account.args, ...args], {
      env: { ...process.env, ...account.env }, timeout, maxBuffer: 64 * 1024 * 1024,
    }, (error, stdout, stderr) => done({
      ok: !error, timedOut: Boolean(error?.killed), out: String(stdout) + String(stderr),
    }));
  });
}

function stopNow(account, name) {
  try {
    execFileSync('colab', [...account.args, 'stop', '-s', name], {
      env: { ...process.env, ...account.env }, stdio: 'ignore', timeout: 60000,
    });
    return true;
  } catch {
    return false;
  }
}

export function parseSessions(out) {
  return out.split('\n').flatMap(line => {
    const match = /^\[(.+?)\] (\S+) \| Hardware: (\S+)/.exec(line.trim());
    return match ? [{ name: match[1], endpoint: match[2], hardware: match[3] }] : [];
  });
}

export function parseBalance(out) {
  const match = /Current balance: ([\d.]+)/.exec(out);
  return match ? Number(match[1]) : NaN;
}

const sessionHost = () => hostname().toLowerCase().replace(/[^a-z0-9]+/g, '-').slice(0, 24);

function isAlive(pid) {
  try { process.kill(pid, 0); return true; } catch (error) { return error.code === 'EPERM'; }
}

// Sessão nossa cujo processo morreu nesta máquina é sobra de execução interrompida.
export function leftover(session, host = sessionHost(), alive = isAlive) {
  const match = new RegExp(`^${prefix}(\\d+)-[a-z0-9]+-(.+)$`).exec(session.name);
  return Boolean(match) && match[2] === host && !alive(Number(match[1]));
}

async function sweep(account, { run, log, host, alive }) {
  const listed = await run(account, ['sessions']);
  if (!listed.ok) return false;
  for (const session of parseSessions(listed.out)) {
    if (leftover(session, host, alive)) {
      log(`Desligando sessão esquecida ${session.name} (${account.name})`);
      const stopped = await run(account, ['stop', '-s', session.name]);
      if (!stopped.ok) log(`Aviso: não consegui desligar ${session.name}. Rode colab stop -s ${session.name}`);
    } else if (session.hardware !== 'CPU') {
      log(`Aviso: a conta ${account.name} tem outra sessão com GPU ligada: ${session.name} ${session.endpoint}`);
    }
  }
  return true;
}

async function stop(account, name, { run, log }) {
  for (let attempt = 0; attempt < 3; attempt++) {
    await run(account, ['stop', '-s', name]);
    const listed = await run(account, ['sessions']);
    if (listed.ok && !parseSessions(listed.out).some(s => s.name === name)) {
      log(`GPU desligada: ${name}`);
      return;
    }
  }
  throw new Error(`A sessão ${name} da conta ${account.name} continua ligada. Rode colab stop -s ${name}`);
}

// A conexão do colab exec cai em trabalhos longos: o trabalho roda solto na VM e é consultado aos poucos.
export async function runRemote(session, { files, script, args = [], result, local, log = console.log,
  wait = 3000, limit = 40 * 60000, scratch }) {
  const work = '/content/hangar-voz';
  // A conexão com a VM cai às vezes; só repete o que pode rodar duas vezes sem efeito.
  const retry = async (args, timeout, attempts = 4) => {
    for (let attempt = 1; ; attempt++) {
      const done = await session.run(args, { timeout });
      if (done.ok || attempt >= attempts) return done;
      log(`Colab: falha em ${args[0]}, tentativa ${attempt} de ${attempts}`);
      await sleep(wait * attempt);
    }
  };
  const scripts = new Map();
  const exec = async (code, attempts) => {
    if (!scripts.has(code)) {
      scripts.set(code, join(scratch, `exec-${scripts.size}.py`));
      writeFileSync(scripts.get(code), code);
    }
    const done = await retry(['exec', '-f', scripts.get(code)], 120000, attempts);
    if (!done.ok) throw new Error('Falha ao executar a etapa remota no Colab');
    return done.out;
  };
  await exec(`import os\nos.makedirs(${JSON.stringify(work)}, exist_ok=True)\n`);
  for (const [name, path] of Object.entries(files)) {
    if (!(await retry(['upload', path, `${work}/${name}`], 300000)).ok) throw new Error(`Falha ao enviar ${name} ao Colab`);
  }
  // Morte sem traceback (OOM, SIGKILL) também deixa um status, com as falas já prontas, senão a consulta
  // esperaria até o limite e o que foi pago se perderia.
  const guard = "import glob, json, os, subprocess, sys, tarfile\nw = sys.argv[1]\ncode = subprocess.call([sys.executable] + sys.argv[2:])\nif not os.path.exists(w + '/status.json'):\n    done = glob.glob(w + '/out/*.wav')\n    if done:\n        with tarfile.open(w + '/result.tar', 'w') as tar:\n            for path in done:\n                tar.add(path, arcname='out/' + os.path.basename(path))\n    json.dump({'ok': False, 'partial': bool(done), 'error': f'processo encerrado com codigo {code}'}, open(w + '/status.tmp', 'w'))\n    os.replace(w + '/status.tmp', w + '/status.json')\n";
  await exec([
    'import subprocess, sys',
    `w = ${JSON.stringify(work)}`,
    `subprocess.Popen([sys.executable, '-c', ${JSON.stringify(guard)}, w, w + '/' + ${JSON.stringify(script)}, w, ` +
      `*${JSON.stringify(args)}], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)`,
  ].join('\n') + '\n', 1);
  const probe = [
    'import glob, json, os',
    `w = ${JSON.stringify(work)}`,
    "s = json.load(open(w + '/status.json')) if os.path.exists(w + '/status.json') else {}",
    "print('STATUS' + json.dumps({k: s[k] for k in ('ok', 'partial', 'stage') if k in s}))",
    "print('CLIPS' + str(len(glob.glob(w + '/out/*.wav'))))",
  ].join('\n') + '\n';
  const started = Date.now();
  let seen = 0;
  for (;;) {
    await sleep(wait);
    const out = await exec(probe);
    let state;
    try {
      state = JSON.parse(/^STATUS(.*)$/m.exec(out)?.[1] ?? '');
    } catch {
      throw new Error('Resposta de progresso inválida do Colab');
    }
    const count = Number(/^CLIPS(\d+)/m.exec(out)?.[1] ?? 0);
    if (count > seen) {
      seen = count;
      log(`Colab: ${count} fala(s) pronta(s)`);
    }
    if (state.ok === true) break;
    if (state.ok === false) {
      const stage = ['preparação', 'modelo', 'síntese'].includes(state.stage) ? state.stage : 'geração de voz';
      const error = new Error(`Falha no Colab durante a etapa de ${stage}. Falas prontas: ${count}`);
      // O que ficou pronto antes da falha volta para o cache e não é pago de novo.
      if (state.partial) await retry(['download', `${work}/${result}`, local], 600000);
      throw error;
    }
    if (Date.now() - started > limit) throw new Error('O trabalho no Colab passou do tempo limite');
  }
  if (!(await retry(['download', `${work}/${result}`, local], 600000)).ok) throw new Error('Falha ao baixar o resultado do Colab');
}

/**
 * Liga uma GPU, entrega a sessão a `work` e desliga ao fim, também em erro ou sinal.
 * Passa à conta seguinte quando falta saldo ou vaga nas GPUs pedidas.
 */
export async function withGpu(work, {
  run = runColab, list = accounts(), gpus = ['L4', 'G4', 'T4'], minUnits = 2,
  log = console.log, host = sessionHost(), alive = isAlive, signals = process, stopSync = stopNow,
  settle = 10000,
} = {}) {
  const reasons = [];
  const doubtful = [];
  let active = null;
  // Vale da alocação até o fim do desligamento: o Colab pode ter alocado a máquina mesmo com o new em curso.
  const onSignal = signal => {
    for (const session of [active, ...doubtful].filter(Boolean)) {
      log(`${signal}: desligando ${session.name}`);
      if (!stopSync(session.account, session.name)) log(`Não consegui desligar. Rode colab stop -s ${session.name}`);
    }
    signals.exit(128 + ({ SIGHUP: 1, SIGINT: 2, SIGTERM: 15 }[signal] ?? 0));
  };
  const names = ['SIGINT', 'SIGTERM', 'SIGHUP'];
  for (const signal of names) signals.on(signal, onSignal);
  try {
    for (const account of list) {
      if (!await sweep(account, { run, log, host, alive })) {
        reasons.push(`${account.name}: sem acesso à CLI`);
        continue;
      }
      const units = parseBalance((await run(account, ['usage'])).out);
      if (!(units >= minUnits)) {
        reasons.push(`${account.name}: saldo ${Number.isNaN(units) ? 'desconhecido' : units}`);
        continue;
      }
      for (const gpu of gpus) {
        const name = `${prefix}${process.pid}-${Math.random().toString(36).slice(2, 8)}-${host}`;
        active = { account, name };
        // Sem resposta do new, a CLI não guarda o nome: a máquina aparece como [?] e só o endpoint a identifica.
        const before = new Set(parseSessions((await run(account, ['sessions'])).out).map(s => s.endpoint));
        log(`Ligando ${gpu} na conta ${account.name} (${units} unidades)`);
        const created = await run(account, ['new', '-s', name, '--gpu', gpu], { timeout: 600000 });
        if (!created.ok) {
          // Um tempo esgotado pode ter alocado a máquina mesmo assim, inclusive depois desta resposta.
          await run(account, ['stop', '-s', name]);
          if (created.timedOut) doubtful.push({ account, name, gpu, before });
          active = null;
          reasons.push(`${account.name}/${gpu}: ${created.timedOut ? 'tempo esgotado' : 'alocação recusada'}`);
          continue;
        }
        const started = Date.now();
        let result;
        let failure;
        try {
          result = await work({ account, name, gpu, run: (args, options) => run(account, [...args, '-s', name], options) });
        } catch (error) {
          failure = error;
        }
        try {
          await stop(account, name, { run, log });
        } catch (error) {
          throw failure ? new AggregateError([failure, error], `${failure.message}\n${error.message}`) : error;
        } finally {
          active = null;
          log(`GPU ${gpu} ligada por ${Math.round((Date.now() - started) / 1000)} s`);
        }
        if (failure) throw failure;
        return result;
      }
    }
  } finally {
    for (const { account, name, gpu, before } of doubtful) {
      let clear = false;
      let candidates = [];
      for (let check = 0; check < 3 && !clear; check++) {
        if (check) await sleep(settle);
        const listed = await run(account, ['sessions']);
        if (!listed.ok) continue;
        // Em produções simultâneas uma GPU sem nome pode ter sido criada por outra sessão.
        const sessions = parseSessions(listed.out);
        candidates = sessions.filter(s => s.name === '?' && s.hardware === gpu && !before.has(s.endpoint));
        if (sessions.some(s => s.name === name)) {
          clear = (await run(account, ['stop', '-s', name])).ok;
        }
      }
      if (!clear) {
        const possible = candidates.length ? ' Possíveis identificadores: ' + candidates.map(s => s.endpoint).join(', ') + '.' : '';
        log(`Aviso: a alocação de ${name} (conta ${account.name}) não respondeu a tempo.${possible} Confira colab sessions nessa conta e use colab stop -s <identificador> apenas na máquina confirmada como sua.`);
      }
    }
    for (const signal of names) signals.off(signal, onSignal);
  }
  throw new Error('Nenhuma conta do Colab conseguiu GPU: ' + reasons.join('; '));
}
