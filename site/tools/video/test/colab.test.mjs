import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { accounts, leftover, withGpu } from '../scripts/colab.mjs';

// Dublê da CLI do Colab: guarda as chamadas e mantém a lista de sessões ligadas.
function fakeColab({ balance = { padrão: 50, reserva: 50 }, refuse = [], live = {} } = {}) {
  const calls = [];
  const sessions = { ...live };
  const run = async (account, args) => {
    calls.push([account.name, ...args]);
    const [command] = args;
    if (command === 'usage') return { ok: true, out: `Current balance: ${balance[account.name]} compute units\n` };
    if (command === 'sessions') {
      const lines = Object.entries(sessions).filter(([, s]) => s.account === account.name)
        .map(([name, s]) => `[${name}] m-s-${name} | Hardware: ${s.hardware} | Shape: Standard`);
      return { ok: true, out: lines.join('\n') || '[colab] No active sessions found on server.' };
    }
    if (command === 'new') {
      const gpu = args[args.indexOf('--gpu') + 1];
      if (refuse.includes(`${account.name}/${gpu}`)) return { ok: false, out: 'HTTP 503' };
      sessions[args[2]] = { account: account.name, hardware: gpu };
      return { ok: true, out: '' };
    }
    if (command === 'stop') delete sessions[args[2]];
    return { ok: true, out: '' };
  };
  return { run, calls, sessions };
}

const list = [{ name: 'padrão', args: [] }, { name: 'reserva', args: ['--auth', 'adc'] }];
const quiet = { list, log: () => {}, host: 'maquina', alive: () => true, signals: new EventEmitter(), stopSync: () => {} };

test('desliga a GPU mesmo quando a narração falha', async () => {
  const colab = fakeColab();
  await assert.rejects(withGpu(async session => {
    assert.ok(colab.sessions[session.name]);
    throw new Error('falhou no meio');
  }, { ...quiet, run: colab.run }), /falhou no meio/);
  assert.deepEqual(colab.sessions, {});
});

test('cai para a próxima GPU e depois para a 2ª conta quando falta vaga ou saldo', async () => {
  const colab = fakeColab({ refuse: ['padrão/L4', 'padrão/G4', 'padrão/T4'] });
  const used = await withGpu(async session => `${session.account.name}/${session.gpu}`, { ...quiet, run: colab.run });
  assert.equal(used, 'reserva/L4');
  assert.deepEqual(colab.sessions, {});

  const poor = fakeColab({ balance: { padrão: 0.5, reserva: 50 } });
  assert.equal(await withGpu(async s => s.account.name, { ...quiet, run: poor.run }), 'reserva');
  assert.ok(!poor.calls.some(([account, command]) => account === 'padrão' && command === 'new'));

  const none = fakeColab({ balance: { padrão: 0, reserva: 0 } });
  await assert.rejects(withGpu(async () => {}, { ...quiet, run: none.run }), /Nenhuma conta/);
});

test('antes de ligar, desliga só a sobra de execução morta desta máquina', async () => {
  const colab = fakeColab({ live: {
    'hangar-voz-111-abc123-maquina': { account: 'padrão', hardware: 'L4' },
    'hangar-voz-222-def456-maquina': { account: 'padrão', hardware: 'L4' },
    'hangar-voz-333-ghi789-outra': { account: 'padrão', hardware: 'L4' },
    'treino': { account: 'padrão', hardware: 'T4' },
  } });
  await withGpu(async () => {}, { ...quiet, run: colab.run, alive: pid => pid === 222 });
  assert.deepEqual(Object.keys(colab.sessions).sort(),
    ['hangar-voz-222-def456-maquina', 'hangar-voz-333-ghi789-outra', 'treino']);
  assert.equal(leftover({ name: 'treino' }, 'maquina', () => false), false);
});

test('síntese pessoal só encerra a própria sessão mesmo se outra GPU surgir sem nome', async () => {
  const other = 'hangar-voz-111-abcd-maquina';
  const colab = fakeColab({ live: { [other]: { account: 'padrão', hardware: 'L4' } } });
  const messages = [];
  let timedOut;
  const run = async (account, args) => {
    if (args[0] === 'new' && !timedOut) {
      timedOut = args[2];
      colab.sessions['?'] = { account: 'padrão', hardware: 'L4' };
      return { ok: false, timedOut: true, out: 'tempo esgotado' };
    }
    return colab.run(account, args);
  };
  const own = await withGpu(async session => session.name, {
    ...quiet, run, ownSessionOnly: true, alive: () => false, settle: 0, log: line => messages.push(line),
  });
  const stops = colab.calls.filter(([, command]) => command === 'stop').map(call => call[3]);
  assert.ok(stops.includes(own));
  assert.ok(stops.every(name => name === own || name === timedOut));
  assert.ok(colab.sessions[other]);
  assert.ok(messages.some(line => line.includes('m-s-?') && line.includes('padrão')));
});

test('interrupção pelo terminal desliga a GPU antes de sair', async () => {
  const colab = fakeColab();
  const signals = new EventEmitter();
  const stopped = [];
  let code;
  signals.exit = value => { code = value; };
  await withGpu(async session => {
    signals.emit('SIGINT', 'SIGINT');
    assert.deepEqual(stopped, [session.name]);
  }, { ...quiet, run: colab.run, signals, stopSync: (_, name) => stopped.push(name) });
  assert.equal(code, 130);
  assert.equal(signals.listenerCount('SIGINT'), 0);
});

test('interrupção durante a alocação também desliga a máquina pedida', async () => {
  const colab = fakeColab();
  const signals = new EventEmitter();
  const stopped = [];
  signals.exit = () => {};
  const run = async (account, args) => {
    const reply = await colab.run(account, args);
    if (args[0] === 'new') signals.emit('SIGTERM', 'SIGTERM');
    return reply;
  };
  await withGpu(async () => {}, { ...quiet, run, signals, stopSync: (_, name) => stopped.push(name) });
  assert.equal(stopped.length, 1);
  assert.match(stopped[0], /^hangar-voz-/);
});

test('se o desligamento também falha, o erro da narração continua visível', async () => {
  const colab = fakeColab();
  const run = async (account, args) => (args[0] === 'stop' ? { ok: false, out: 'rede' } : colab.run(account, args));
  await assert.rejects(withGpu(async () => { throw new Error('fala 3 falhou'); }, { ...quiet, run }),
    error => /fala 3 falhou/.test(error.message) && /continua ligada/.test(error.message));
});

test('máquina alocada depois de um new que falhou também é desligada', async () => {
  const colab = fakeColab();
  let late;
  let listings = 0;
  const run = async (account, args) => {
    if (args[0] === 'new' && account.name === 'padrão' && !late) {
      late = args[2];
      return { ok: false, timedOut: true, out: 'tempo esgotado' };
    }
    // O Colab só termina a alocação depois da primeira consulta que segue o new que desistiu.
    if (late && args[0] === 'sessions' && ++listings === 2) {
      colab.sessions[late] = { account: 'padrão', hardware: 'L4' };
    }
    return colab.run(account, args);
  };
  await withGpu(async () => {}, { ...quiet, run, settle: 0 });
  assert.deepEqual(colab.sessions, {});
  assert.ok(colab.calls.some(([account, command, , name]) => account === 'padrão' && command === 'stop' && name === late));
});

test('interrupção depois de um new que estourou o tempo também desliga a alocação tardia', async () => {
  const colab = fakeColab();
  const signals = new EventEmitter();
  const stopped = [];
  signals.exit = () => {};
  let late;
  const run = async (account, args) => {
    if (args[0] === 'new' && !late) {
      late = args[2];
      return { ok: false, timedOut: true, out: 'tempo esgotado' };
    }
    return colab.run(account, args);
  };
  await withGpu(async () => signals.emit('SIGINT', 'SIGINT'),
    { ...quiet, run, signals, settle: 0, stopSync: (_, name) => stopped.push(name) });
  assert.ok(stopped.includes(late));
});

test('alocação interrompida que a CLI mostra como [?] é desligada pelo endpoint, sem tocar nas alheias', async () => {
  const stops = [];
  let timedOut = false;
  const listing = () => [
    '[?] m-s-alheia | Hardware: L4 | Shape: Standard',
    ...(timedOut ? ['[?] m-s-nossa | Hardware: L4 | Shape: Standard'] : []),
  ].filter(line => !stops.some(id => line.includes(id))).join('\n');
  const run = async (account, args) => {
    if (args[0] === 'usage') return { ok: true, out: 'Current balance: 50 compute units' };
    if (args[0] === 'sessions') return { ok: true, out: listing() };
    if (args[0] === 'new') {
      if (account.name === 'padrão' && !timedOut) {
        timedOut = true;
        return { ok: false, timedOut: true, out: 'tempo esgotado' };
      }
      return { ok: false, out: 'HTTP 503' };
    }
    if (args[0] === 'stop') stops.push(args[2]);
    return { ok: true, out: '' };
  };
  await assert.rejects(withGpu(async () => {}, { ...quiet, run, settle: 0 }), /Nenhuma conta/);
  assert.ok(stops.includes('m-s-nossa'));
  assert.ok(!stops.includes('m-s-alheia'));
});

test('todo comando da narração vai para a sessão criada', async () => {
  const colab = fakeColab();
  let seen;
  await withGpu(async session => {
    const calls = [];
    await session.run(['exec', '-f', 'x.py']).then(() => calls.push(colab.calls.at(-1)));
    seen = { name: session.name, call: calls[0] };
  }, { ...quiet, run: colab.run });
  assert.deepEqual(seen.call.slice(-2), ['-s', seen.name]);
});

test('a conta padrão vem primeiro e cada conta extra precisa de credencial própria', () => {
  const home = mkdtempSync(join(tmpdir(), 'colab-contas-'));
  try {
    for (const name of ['b-reserva', 'a-sem-login']) mkdirSync(join(home, name));
    writeFileSync(join(home, 'b-reserva', 'adc.json'), '{}');
    const found = accounts(home);
    assert.deepEqual(found.map(a => a.name), ['padrão', 'b-reserva']);
    assert.equal(found[1].env.GOOGLE_APPLICATION_CREDENTIALS, join(home, 'b-reserva', 'adc.json'));
    assert.deepEqual(found[1].args.slice(0, 2), ['--auth', 'adc']);
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
});
