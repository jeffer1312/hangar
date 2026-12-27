import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import {
  acknowledgeConflicts, chooseMain, currentMainChoice, isMissingDifference, isSimpleDifference, leaveDifferences, mainMachineCodeText, mainMachineConflicts, mainMachineDifferences,
  mainChoiceToRemember, mainMachineDoneText, mainMachineEntryName, mainMachineGate, mainMachineProgress, mainMachineTapText, parseMainChoice, parseMainMachine, readMainMachine, settleMainMachine, syncDifferences,
  type MainMachineRead, type MainMachineReads,
} from './mainMachine';
import fixtures from './mainMachine.fixtures.json';
import { peerSecret } from './machinePeers';
import * as messages from './paraglide/messages';
import { overwriteGetLocale } from './paraglide/runtime';
import { _resetRotasForTests } from './rota';
import type { Server } from './servers';

type Text = string | [string, Record<string, string>?] | null;
interface Fixtures {
  gates: { name: string; machines: FixtureMachine[]; remembered?: unknown; ask: boolean; main: string | null; statuses: [string, string][] }[];
  choices: { name: string; machines: FixtureMachine[]; remembered?: unknown; main: string; apart: string[]; body: object }[];
  progress: {
    name: string; machines: FixtureMachine[]; remembered?: unknown; failed?: [string, string][]; finished: boolean; done?: Text;
    rows: { server: string; role: string; state: string; reason: Text }[]; steps: Record<string, string>;
  }[];
  differences: {
    name: string; machines: FixtureMachine[];
    rows: {
      entry: string; item: string; label: string; kind: string; simple: boolean; title: Text; detail: Text; options: [string, string, Text][];
      machines: [string, string][]; sync: { state: string; failed: [string, Text, Text][] } | null;
    }[];
  }[];
  labels: { entry: string; name?: string; text: Text }[];
  conflicts: { name: string; machines: FixtureMachine[]; texts: Text[] }[];
  codes: Record<string, string>;
  tap_codes: Record<string, string>;
}
const cases = fixtures as unknown as Fixtures;
/** A frase esperada: o caso guarda a chave, para o teste não depender da redação. */
const said = (text: Text): string => {
  if (!Array.isArray(text)) return text ?? '';
  return (messages as unknown as Record<string, (params?: Record<string, string>) => string>)[text[0]](text[1]);
};

interface FixtureMachine { server: string; id?: string; invite?: boolean; disabled?: boolean; read?: unknown }
const serverOf = ({ server, id, invite, disabled }: FixtureMachine): Server => ({
  id: server, label: server, baseUrl: `https://${server}.test`, token: `token-${server}`,
  ...(id ? { lan: { url: '', id } } : {}), ...(invite ? { invite } : {}), ...(disabled ? { disabled } : {}),
});
const readOf = (read: unknown): MainMachineRead =>
  typeof read === 'string' ? { state: read as 'offline' | 'refused' | 'outdated' } : { state: 'ok', view: parseMainMachine(read)! };
const setup = (machines: readonly FixtureMachine[]): [Server[], MainMachineReads] => [
  machines.map(serverOf),
  Object.fromEntries(machines.filter((machine) => machine.read !== undefined).map((machine) => [machine.server, readOf(machine.read)])),
];

beforeEach(() => { overwriteGetLocale(() => 'pt'); });

describe('shared cases', () => {
  it.each(cases.gates)('gate: $name', ({ machines, remembered: saved, ask, main, statuses }) => {
    const [servers, reads] = setup(machines);
    const remembered = parseMainChoice(saved);
    const gate = mainMachineGate(servers, reads, remembered);
    expect(gate.ask).toBe(ask);
    expect(gate.machines.map((machine) => [machine.server, machine.status])).toEqual(statuses);
    expect(currentMainChoice(servers, reads, remembered)?.main ?? null).toBe(main);
    expect(mainChoiceToRemember(servers, reads, remembered)?.main ?? null).toBe(main ?? remembered?.main ?? null);
  });

  it.each(cases.progress)('progress: $name', (fixture) => {
    const [servers, reads] = setup(fixture.machines);
    const failed = (fixture.failed ?? []).map(([server, reason]) => ({ server, name: server, reason }));
    const progress = mainMachineProgress(servers, reads, parseMainChoice(fixture.remembered), failed);
    expect(progress.machines.map(({ server, role, state, reason }) => ({ server, role, state, reason })))
      .toEqual(fixture.rows.map((row) => ({ ...row, reason: said(row.reason) })));
    expect(progress.steps).toEqual(fixture.steps);
    expect(progress.finished).toBe(fixture.finished);
    if (fixture.done) expect(mainMachineDoneText(progress)).toBe(said(fixture.done));
  });

  it.each(cases.differences)('differences: $name', ({ machines, rows }) => {
    const [servers, reads] = setup(machines);
    const found = mainMachineDifferences(servers, reads).map((one) => ({
      entry: one.entry, item: one.item, label: one.name, kind: one.kind, simple: isSimpleDifference(one), missing: isMissingDifference(one), title: one.title, detail: one.detail,
      options: one.options.map(({ keep, server, text }) => [keep, server, text]),
      machines: one.machines.map(({ server, kind }) => [server, kind]),
      sync: one.sync && { state: one.sync.state, failed: one.sync.failures.map(({ server, reason, detail }) => [server, reason, detail ?? '']) },
    }));
    expect(found).toEqual(rows.map((row) => ({
      ...row, title: said(row.title), detail: said(row.detail),
      options: row.options.map(([keep, server, text]) => [keep, server, said(text)]),
      sync: row.sync && { state: row.sync.state, failed: row.sync.failed.map(([server, text, detail]) => [server, said(text), said(detail)]) },
    })));
  });

  it.each(cases.labels)('label: $entry', ({ entry, name, text }) => {
    expect(mainMachineEntryName(entry, name)).toBe(said(text));
  });

  it.each(Object.entries(cases.codes))('code: %s', (code, key) => {
    expect(mainMachineCodeText(code)).toBe(said([key]));
  });

  it.each(Object.entries(cases.tap_codes))('tap code: %s', (code, key) => {
    expect(mainMachineTapText(code)).toBe(said([key]));
  });

  it.each(cases.conflicts)('conflicts: $name', ({ machines, texts }) => {
    expect(mainMachineConflicts(...setup(machines)).map(({ text }) => text)).toEqual(texts.map(said));
  });
});

describe('network', () => {
  const choice = { main: 'casa', apart: ['sala'], stamp: 11, origin: 'casa' };
  const view = (machine: string, extra: object = {}) => ({ machine, choice, main_known: true, steps: {}, ...extra });
  const blank = (machine: string) => ({ machine, choice: null, main_known: false });
  interface Call { host: string; request: string; body: any }
  let calls: Call[];
  let replies: Record<string, [number, unknown]>;
  let silent: Set<string>;
  let slow: Set<string>;
  const to = (server: string) => calls.filter((call) => call.host === `${server}.test`);
  const requests = (server: string) => to(server).map((call) => call.request);

  beforeEach(() => {
    _limparEsfriamentoParaTestes();
    _resetRotasForTests();
    calls = [];
    replies = {};
    silent = new Set();
    slow = new Set();
    vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (input, init) => {
      const url = new URL(String(input));
      const request = `${init?.method ?? 'GET'} ${url.pathname}`;
      calls.push({ host: url.host, request, body: init?.body ? JSON.parse(init.body as string) : undefined });
      const machine = url.host.replace('.test', '');
      if (silent.has(machine)) throw new TypeError('fetch failed');
      if (slow.has(`${machine} ${request}`)) throw new DOMException('signal timed out', 'TimeoutError');
      const [status, body] = replies[`${machine} ${request}`] ?? (url.pathname === '/api/peers' ? [200, []] : [200, view(machine)]);
      return new Response(JSON.stringify(body), { status });
    }));
    configureApi({ getBaseUrl: () => 'https://active.test', getToken: () => 'active-token', origin: null, onUnauthorized: () => {}, createEventSource: vi.fn() });
  });
  afterEach(() => { vi.unstubAllGlobals(); _resetApiEnvForTests(); });

  const three = () => setup([
    { server: 'casa', read: blank('casa') },
    { server: 'mesa', read: { ...blank('mesa'), choice: { main: 'velha', apart: [], stamp: 7, origin: 'velha' } } },
    { server: 'sala', read: blank('sala') },
  ]);

  it('saves on the main first, links who receives and gives the others the same version', async () => {
    const [servers, reads] = three();
    const outcome = await chooseMain(servers, reads, null, 'casa', ['sala']);
    expect(outcome.failed).toEqual([]);
    expect(outcome.choice).toEqual(choice);
    expect(calls[0]).toEqual({ host: 'casa.test', request: 'PUT /api/main-machine', body: { main: 'casa', apart: ['sala'], known: 7 } });
    expect(requests('mesa')).toEqual(['GET /api/peers', 'POST /api/peers', 'PUT /api/main-machine']);
    expect(to('mesa')[1].body).toMatchObject({ id: 'casa', token: 'token-casa' });
    expect(new URL(to('mesa')[1].body.base_url).host).toBe('casa.test');
    expect(to('mesa')[2].body).toEqual({ main: 'casa', apart: ['sala'], version: { stamp: 11, origin: 'casa' } });
    // A separada só guarda a escolha.
    expect(requests('sala')).toEqual(['PUT /api/main-machine']);
    expect(mainMachineGate(servers, outcome.reads, null).ask).toBe(false);
  });

  it.each(cases.choices)('choice: $name', async ({ machines, remembered, main, apart, body }) => {
    await chooseMain(...setup(machines), parseMainChoice(remembered), main, apart);
    expect(to(main)[0]).toMatchObject({ request: 'PUT /api/main-machine', body });
  });

  it('asks to turn the main on when it is off', async () => {
    const [servers, reads] = setup([{ server: 'casa', id: 'casa', read: 'offline' }, { server: 'mesa', read: blank('mesa') }]);
    const outcome = await chooseMain(servers, reads, null, 'casa', ['mesa']);
    expect(outcome).toMatchObject({ choice: null, failed: [{ server: 'casa', reason: messages.main_machine_tap_main_offline() }] });
    expect(calls).toEqual([]);
  });

  it('changes nothing anywhere when the main does not save', async () => {
    const [servers, reads] = three();
    replies['casa PUT /api/main-machine'] = [503, { detail: { code: 'main_machine_unavailable', params: {}, msg: 'x' } }];
    const outcome = await chooseMain(servers, reads, null, 'casa', []);
    expect(outcome.choice).toBeNull();
    expect(outcome.failed).toEqual([{ server: 'casa', name: 'casa', reason: messages.main_machine_err_unavailable() }]);
    expect(calls.map((call) => call.host)).toEqual(['casa.test']);
  });

  it('names the machine that did not save and keeps the others', async () => {
    const [servers, reads] = three();
    replies['mesa PUT /api/main-machine'] = [422, { detail: { code: 'main_machine_invalid', params: {}, msg: 'x' } }];
    const outcome = await chooseMain(servers, reads, null, 'casa', ['sala']);
    expect(outcome.choice).toEqual(choice);
    expect(outcome.failed).toEqual([{ server: 'mesa', name: 'mesa', reason: messages.main_machine_err_invalid() }]);
  });

  it('gives the choice to who arrived later without rewriting a link that exists', async () => {
    const [servers, reads] = setup([{ server: 'casa', read: view('casa') }, { server: 'mesa', read: blank('mesa') }]);
    replies['mesa GET /api/peers'] = [200, [{ id: 'casa', base_url: 'https://other-path.test', token: '***' }]];
    const outcome = await settleMainMachine(servers, reads, null);
    expect(outcome?.failed).toEqual([]);
    expect(requests('mesa')).toEqual(['GET /api/peers', 'PUT /api/main-machine']);
    // A principal ganha o caminho de volta, sem PUT: a escolha dela já é a em vigor.
    expect(requests('casa')).toEqual(['GET /api/peers', 'POST /api/peers']);
  });

  it('never turns the credential of this device into a link', async () => {
    const [[casa, mesa], reads] = setup([{ server: 'casa', read: view('casa') }, { server: 'mesa', read: blank('mesa') }]);
    replies['mesa PUT /api/main-machine'] = [200, view('mesa', { main_known: false, error: 'main_machine_not_linked' })];
    const servers = [{ ...casa, credential: 'device' as const }, { ...mesa, credential: 'device' as const }];
    const outcome = await settleMainMachine(servers, reads, null);
    expect(calls.filter((call) => call.request === 'POST /api/peers')).toEqual([]);
    expect(mainMachineProgress(servers, outcome!.reads, null, []).machines[1].state).toBe('unlinked');
    // Importada, ela chega sem dizer que a credencial é de aparelho.
    expect(peerSecret({ ...casa, baseUrl: 'https://casa--conta.hangar.dev.br' })).toBeUndefined();
    expect(peerSecret(casa)).toBe('token-casa');
  });

  it('gives the remembered choice to who missed it while the main is off', async () => {
    const [servers, reads] = setup([{ server: 'casa', id: 'casa', read: 'offline' }, { server: 'mesa', read: blank('mesa') }]);
    const outcome = await settleMainMachine(servers, reads, choice);
    expect(outcome?.failed).toEqual([]);
    expect(requests('mesa')).toEqual(['GET /api/peers', 'POST /api/peers', 'PUT /api/main-machine']);
    expect(to('mesa')[2].body).toEqual({ main: 'casa', apart: ['sala'], version: { stamp: 11, origin: 'casa' } });
  });

  it('says the choice did not arrive in the language of the app when the time runs out', async () => {
    overwriteGetLocale(() => 'en');
    const [servers, reads] = three();
    slow.add('mesa PUT /api/main-machine');
    const outcome = await chooseMain(servers, reads, null, 'casa', ['sala']);
    expect(outcome.failed).toEqual([{ server: 'mesa', name: 'mesa', reason: messages.main_machine_err_no_answer() }]);
  });

  it('has nothing to settle before the choice', async () => {
    const [servers, reads] = setup([{ server: 'casa', read: blank('casa') }, { server: 'mesa', read: blank('mesa') }]);
    expect(await settleMainMachine(servers, reads, null)).toBeNull();
    expect(calls).toEqual([]);
  });

  it('reads each failure as the state of the machine', async () => {
    const [server] = setup([{ server: 'casa' }])[0];
    const get = 'casa GET /api/main-machine';
    replies[get] = [404, { detail: 'Not Found' }];
    expect(await readMainMachine(server)).toEqual({ state: 'outdated' });
    replies[get] = [403, { detail: 'x' }];
    expect(await readMainMachine(server)).toEqual({ state: 'refused' });
    for (const status of [502, 504]) {
      replies[get] = [status, { detail: 'x' }];
      expect(await readMainMachine(server)).toEqual({ state: 'offline' });
    }
    replies[get] = [503, { detail: { code: 'main_machine_unavailable', params: {}, msg: 'x' } }];
    expect(await readMainMachine(server)).toEqual({ state: 'failed', reason: messages.main_machine_err_unavailable() });
    replies[get] = [200, { unexpected: true }];
    expect((await readMainMachine(server)).state).toBe('failed');
    silent.add('casa');
    expect(await readMainMachine(server)).toEqual({ state: 'offline' });
    // Em `http`, o cliente recusa sozinho a que não provou quem é: desligada também.
    const plain: Server = { ...server, id: 'plain', baseUrl: 'http://casa.test', lan: { url: '', id: 'casa' } };
    expect(await readMainMachine(plain)).toEqual({ state: 'offline' });
  });

  const skill = (name: string, kind: string) => ({ entry: `claude_skills/skills/${name}`, kind });

  it('asks each machine once, with all of its entries', async () => {
    const [servers, reads] = setup([
      { server: 'casa', read: view('casa') },
      { server: 'mesa', read: view('mesa', { differences: [skill('a', 'only_here'), skill('b', 'only_main')], conflicts: [{ entry: 'claude_agents/x', at: 5, backup: '/b' }] }) },
      { server: 'torre', read: view('torre', { differences: [skill('b', 'only_main'), skill('c', 'only_here')] }) },
    ]);
    replies['torre POST /api/main-machine/differences/sync'] = [503, { detail: { code: 'config_sync_busy', params: {}, msg: 'x' } }];
    replies['mesa POST /api/main-machine/differences/sync'] = [200, { id: '1' }];
    const differences = mainMachineDifferences(servers, reads);
    const reply = await syncDifferences(servers, differences.map(({ entry, options }) => ({ entry, option: options[0] })));
    expect(requests('casa')).toEqual([]);
    expect(requests('mesa')).toEqual(['POST /api/main-machine/differences/sync', 'GET /api/main-machine']);
    expect(to('mesa')[0].body).toEqual({ entries: [{ entry: 'claude_skills/skills/a', keep: 'here', missing: true }, { entry: 'claude_skills/skills/b', keep: 'main', missing: true }] });
    expect(to('torre')[0].body).toEqual({ entries: [{ entry: 'claude_skills/skills/c', keep: 'here', missing: true }] });
    expect(Object.keys(reply.reads)).toEqual(['mesa']);
    expect(reply.failed).toEqual([{ server: 'torre', name: 'torre', reason: messages.main_machine_tap_busy() }]);

    calls = [];
    const left = await leaveDifferences(servers, differences.filter(({ entry }) => entry.endsWith('/b')));
    expect(calls.map(({ host, request, body }) => [host, request, body]).sort()).toEqual([
      ['mesa.test', 'POST /api/main-machine/differences/ignore', { entries: ['claude_skills/skills/b'] }],
      ['torre.test', 'POST /api/main-machine/differences/ignore', { entries: ['claude_skills/skills/b'] }],
    ]);
    expect(Object.keys(left.reads).sort()).toEqual(['mesa', 'torre']);

    calls = [];
    await acknowledgeConflicts(servers, mainMachineConflicts(servers, reads));
    expect(calls).toEqual([{ host: 'mesa.test', request: 'POST /api/main-machine/conflicts/seen', body: { seen: [{ entry: 'claude_agents/x', at: 5 }] } }]);
  });
});
