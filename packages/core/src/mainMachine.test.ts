import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import {
  acknowledgeConflicts, chooseMain, currentMainChoice, decisionCards, decisionCardTitle, decisionCardWhere, decisionChoiceText, decisionHint, decisionLineDetail, decisionLineTitle, decisionPicked, decisionSummary,
  decisionTasks, mainMachineBatch, mainMachineCannotUndo, mainMachineCodeText, mainMachineConflicts, mainMachineDifferences, mainMachineName,
  mainChoiceToRemember, mainMachineDoneText, mainMachineEntryName, mainMachineGate, mainMachineHost, mainMachineProgress, mainMachineTapText, newDecisionBatch, NO_CHOICES, otherMachines, parseMainChoice, parseMainMachine, readMainMachine,
  sendDecision, settleMainMachine, undoMainMachine, type DecisionChoices, type MainMachineRead, type MainMachineReads,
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
  hosts: { name: string; machines: FixtureMachine[]; state: string; host: string | null }[];
  others: { name: string; machines: FixtureMachine[]; host: string | null; others: string[] | null }[];
  choices: { name: string; machines: FixtureMachine[]; remembered?: unknown; main: string; apart: string[]; body: object }[];
  progress: {
    name: string; machines: FixtureMachine[]; remembered?: unknown; failed?: [string, string][]; finished: boolean; done?: Text;
    rows: { server: string; role: string; state: string; reason: Text }[]; steps: Record<string, string>;
  }[];
  differences: {
    name: string; machines: FixtureMachine[];
    rows: {
      entry: string; item: string; label: string; kind: string;
      machines: [string, string][]; sync: { state: string; failed: [string, Text, Text][] } | null;
    }[];
  }[];
  /** `differences`: a lista como cada máquina a responde; `tasks`: os pedidos, na ordem. */
  decisions: {
    name: string; main: string; differences: Record<string, object[]>; choices: DecisionChoices; summary: { effect: string; entries: string[]; machines: string[] }[]; tasks: object[];
    cards: { kind: string; machines: string[]; options: string[]; initial: string; items: { entry: string; options: string[]; initial: string }[] }[];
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

/** A principal e, em cada uma das outras, a lista de diferenças dela. */
const decided = (differences: Record<string, object[]>, main = 'casa', extra: Record<string, object> = {}): [Server[], MainMachineReads] => setup([main, ...Object.keys(differences)].map((machine) => ({
  server: machine, id: machine,
  read: { machine, choice: { main, apart: [], stamp: 10, origin: main }, main_known: true, can_undo: true, differences: differences[machine] ?? [], ...extra[machine] },
})));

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

  it.each(cases.hosts)('host: $name', ({ machines, state, host }) => {
    const found = mainMachineHost(...setup(machines), null);
    expect([found.state, 'server' in found ? found.server.id : null]).toEqual([state, host]);
  });

  it.each(cases.others)('others: $name', ({ machines, host, others }) => {
    const [servers, reads] = setup(machines);
    const found = otherMachines(servers, reads, servers.find((server) => server.id === host) ?? null);
    expect(found && found.map((server) => server.id)).toEqual(others);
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
      entry: one.entry, item: one.item, label: one.name, kind: one.kind,
      machines: one.machines.map(({ server, kind }) => [server, kind]),
      sync: one.sync && { state: one.sync.state, failed: one.sync.failures.map(({ server, reason, detail }) => [server, reason, detail ?? '']) },
    }));
    expect(found).toEqual(rows.map(({ entry, item, label, kind, machines: seen, sync }) => ({
      entry, item, label, kind, machines: seen,
      sync: sync && { state: sync.state, failed: sync.failed.map(([server, text, detail]) => [server, said(text), said(detail)]) },
    })));
  });

  it.each(cases.decisions)('decisions: $name', ({ main, differences, choices, cards, summary, tasks }) => {
    const [servers, reads] = decided(differences, main);
    const found = decisionCards(mainMachineDifferences(servers, reads), mainMachineName(servers, reads));
    expect(found.map(({ items, ...card }) => ({ ...card, items: items.map(({ difference, options, initial }) => ({ entry: difference.entry, options, initial })) }))).toEqual(cards);
    expect(decisionSummary(found, choices).map(({ effect, items, machines }) => ({ effect, entries: items.map(({ difference }) => difference.entry), machines }))).toEqual(summary);
    expect(decisionTasks(found, choices)).toEqual(tasks);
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

describe('decision texts', () => {
  const skill = (name: string, kind = 'only_here', extra: object = {}) => ({ entry: `claude_skills/skills/${name}`, kind, can_delete: true, version: name, ...extra });
  const cardsOf = (differences: Record<string, object[]>) => decisionCards(mainMachineDifferences(...decided(differences)), 'casa');
  const m = messages;

  it('names the card, where it is and what the marked choice does', () => {
    const [card] = cardsOf({ mesa: [skill('a'), skill('b')], sala: [skill('b')] });
    expect(decisionCardTitle(card, 'casa')).toBe(m.main_machine_decide_skills_many({ count: 2 }));
    expect(decisionCardWhere(card)).toBe(m.main_machine_decide_where({ machines: 'mesa e sala' }));
    expect(decisionHint(card, NO_CHOICES, 'casa')).toBe(m.main_machine_decide_leave_hint({ machines: 'mesa e sala' }));
    expect(decisionHint(card, { cards: { skills: 'bring' }, items: {} }, 'casa')).toBe(m.main_machine_decide_bring_hint({ main: 'casa' }));
  });

  it('says how many cannot be deleted and counts what was chosen by item', () => {
    const [card] = cardsOf({ mesa: [skill('a'), skill('b', 'only_here', { can_delete: false }), skill('c')] });
    expect(decisionHint(card, { cards: { skills: 'delete' }, items: {} }, 'casa'))
      .toBe(`${m.main_machine_decide_delete_hint({ machines: 'mesa' })} ${m.main_machine_decide_cannot_delete_one()}`);
    expect(decisionHint(card, { cards: {}, items: { [skill('a').entry]: 'bring' } }, 'casa'))
      .toBe(`${m.main_machine_decide_mixed()} ${m.main_machine_decide_will_enter_one()}. ${m.main_machine_decide_will_stay_many({ count: 2 })}.`);
  });

  it('names each version of what is different', () => {
    const [card] = cardsOf({ mesa: [skill('a', 'changed')], sala: [skill('a', 'changed', { version: 'other' })] });
    expect(card.items[0].options.map((option) => decisionChoiceText(card.kind, option, 'casa', card.items[0]))).toEqual([
      m.main_machine_decide_use({ machine: 'casa' }), m.main_machine_decide_use({ machine: 'mesa' }), m.main_machine_decide_use({ machine: 'sala' }), m.main_machine_decide_each(),
    ]);
  });

  it('a touched choice that is gone leaves things as they are, also in the marked choice', () => {
    const [card] = cardsOf({ mesa: [skill('a', 'changed')], sala: [skill('a', 'changed', { version: 'other' })] });
    const choices: DecisionChoices = { cards: { different: 'there' }, items: {} };
    expect(decisionPicked(card, choices)).toBe('leave');
    expect(decisionHint(card, choices, 'casa')).toBe(m.main_machine_decide_each_hint());
  });

  it('calls a few by name and counts many by kind', () => {
    const few = cardsOf({ mesa: [skill('a'), skill('b')] });
    const choices: DecisionChoices = { cards: { skills: 'delete', plugins: 'delete' }, items: {} };
    const [line] = decisionSummary(few, choices);
    expect(decisionLineTitle(line, false)).toBe(m.main_machine_decide_will_leave_many({ count: 2, machines: 'mesa' }));
    expect(decisionLineTitle(line, true)).toBe(m.main_machine_decide_did_leave_many({ count: 2, machines: 'mesa' }));
    expect(decisionLineDetail(line)).toBe(m.main_machine_decide_copy_kept({ names: 'a e b' }));
    const many = cardsOf({ mesa: [skill('a'), skill('b'), skill('c'), { entry: 'claude_plugins/plugin:p', kind: 'only_here', can_delete: true, version: 'p' }] });
    expect(decisionLineDetail(decisionSummary(many, choices)[0]))
      .toBe(m.main_machine_decide_copy_kept({ names: `${m.main_machine_decide_skills_many({ count: 3 })} e ${m.main_machine_decide_plugins_one()}` }));
  });
});

it('a machine that did not compare yet is not up to date', () => {
  const state = (extra: object) => mainMachineProgress(...decided({ mesa: [] }, 'casa', { mesa: { steps: { settings: 'done', keys: 'done', rules: 'done' }, ...extra } }), null, [])
    .machines.find((machine) => machine.server === 'mesa')?.state;
  expect(state({})).toBe('done');
  expect(state({ compared: false })).toBe('waiting');
});

describe('undo', () => {
  const batch = (state: string, extra: object = {}) => ({ batches: [{ id: 'novo', at: 9, state, failures: [], ...extra }, { id: 'velho', at: 3, state: 'applied', failures: [] }] });
  const seen = (casa: object, mesa: object) => mainMachineBatch(...decided({ mesa: [] }, 'casa', { casa, mesa }));

  it('is the newest the main still keeps', () => {
    expect(seen(batch('applied'), batch('applied'))).toEqual({ id: 'novo', at: 9, state: 'applied', later: [], waiting: [], undoable: true, retry: [], failures: [] });
    expect(seen({ batches: [] }, batch('applied'))).toBeNull();
    expect(mainMachineBatch(...decided({ mesa: [] }, 'casa', { casa: batch('applied') }), 'velho')?.at).toBe(3);
  });

  it('says who is on and did not undo, and only offers again what another try can solve', () => {
    expect(seen(batch('undone'), batch('applied'))?.waiting).toEqual(['mesa']);
    const failures = ['config_sync_item_changed', 'main_machine_undo_expired'].map((code) => ({ entry: 'claude_skills/skills/foto', code }));
    expect(seen(batch('undone'), batch('partial', { failures }))).toMatchObject({ state: 'partial', undoable: false });
  });

  it('asked again, waits for who failed instead of repeating the old failure', () => {
    const failures = [{ entry: 'claude_skills/skills/foto', code: 'config_sync_io' }];
    const [servers, reads] = decided({ mesa: [] }, 'casa', { casa: batch('undone'), mesa: batch('partial', { failures }) });
    expect(mainMachineBatch(servers, reads)).toMatchObject({ state: 'partial', retry: ['mesa'] });
    expect(mainMachineBatch(servers, reads, 'novo', ['mesa'])).toMatchObject({ state: 'undoing', waiting: ['mesa'], failures: [] });
    const [others, after] = decided({ mesa: [] }, 'casa', { casa: batch('undone'), mesa: batch('undone') });
    expect(mainMachineBatch(others, after, 'novo', ['mesa'])).toMatchObject({ state: 'undone', waiting: [] });
  });

  it('is not offered while a machine that is on cannot undo', () => {
    const [servers, reads] = decided({ mesa: [] }, 'casa', { casa: batch('applied'), mesa: { can_undo: false } });
    expect(mainMachineCannotUndo(servers, reads)).toEqual(['mesa']);
    expect(mainMachineBatch(servers, reads)).toBeNull();
    expect(mainMachineCannotUndo(servers, { ...reads, mesa: { state: 'offline' } })).toEqual([]);
  });

  it('ends when every machine that is on ended, and says who undoes later', () => {
    expect(seen(batch('undone'), batch('applied'))?.state).toBe('undoing');
    expect(seen(batch('undone'), batch('undone'))?.state).toBe('undone');
    const failed = seen(batch('undone'), batch('partial', { failures: [{ entry: 'claude_skills/skills/foto', code: 'config_sync_io' }] }));
    expect(failed).toMatchObject({ state: 'partial', undoable: true, failures: [{ server: 'mesa', label: 'foto', reason: messages.main_machine_err_write() }] });
    const [servers, reads] = decided({ mesa: [] }, 'casa', { casa: batch('undone') });
    expect(mainMachineBatch(servers, { ...reads, mesa: { state: 'offline' } })).toMatchObject({ state: 'undone', later: ['mesa'] });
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

  it('keeps out who was removed, unless the person asks', async () => {
    const [servers, reads] = setup([{ server: 'casa', read: view('casa') }, { server: 'mesa', read: blank('mesa') }]);
    for (const machine of ['casa', 'mesa']) replies[`${machine} POST /api/peers`] = [409, { detail: { code: 'peers_removed', params: {}, msg: 'x' } }];
    expect((await settleMainMachine(servers, reads, null))?.failed).toEqual([]);
    const registered = () => calls.filter((call) => call.request === 'POST /api/peers').map((call) => call.body.auto);
    expect(registered()).toEqual([true, true]);
    calls = [];
    const outcome = await chooseMain(...setup([{ server: 'casa', read: blank('casa') }, { server: 'mesa', read: blank('mesa') }]), null, 'casa', []);
    expect(outcome.failed.map((failure) => failure.server)).toEqual(['mesa']);
    expect(registered()).toEqual([undefined]);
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

  const skill = (name: string, kind: string, version?: string, main_version?: string) => ({ entry: `claude_skills/skills/${name}`, kind, version, main_version });

  it('asks each machine once, with all of its entries', async () => {
    const [servers, reads] = setup([
      { server: 'casa', read: view('casa') },
      { server: 'mesa', read: view('mesa', { differences: [skill('a', 'only_here', 'a1'), skill('b', 'only_main', undefined, 'b0'), skill('d', 'changed', 'd1', 'd0')], conflicts: [{ entry: 'claude_agents/x', at: 5, backup: '/b' }] }) },
      { server: 'torre', read: view('torre', { differences: [skill('b', 'only_main'), skill('c', 'only_here')] }) },
    ]);
    replies['torre POST /api/main-machine/differences/sync'] = [503, { detail: { code: 'config_sync_busy', params: {}, msg: 'x' } }];
    const cards = decisionCards(mainMachineDifferences(servers, reads), 'casa');
    const tasks = decisionTasks(cards, { cards: {}, items: { [skill('a', '').entry]: 'bring', [skill('c', '').entry]: 'bring' } });
    const reply = await sendDecision(servers, tasks, 'lote1', cards);
    expect(requests('casa')).toEqual([]);
    expect(requests('mesa')).toEqual(['POST /api/main-machine/differences/sync', 'GET /api/main-machine']);
    expect(to('mesa')[0].body).toEqual({ batch: 'lote1', entries: [
      { entry: 'claude_skills/skills/a', keep: 'here', missing: true, version: 'a1' }, { entry: 'claude_skills/skills/b', keep: 'main', missing: true, main_version: 'b0' },
      { entry: 'claude_skills/skills/d', keep: 'main', version: 'd1', main_version: 'd0' },
    ] });
    expect(to('torre')[0].body).toEqual({ batch: 'lote1', entries: [{ entry: 'claude_skills/skills/c', keep: 'here', missing: true }] });
    expect(reply.failed).toEqual([{ server: 'torre', name: 'torre', reason: messages.main_machine_tap_busy(), entries: ['claude_skills/skills/c'] }]);

    calls = [];
    await sendDecision(servers, tasks, null, cards);
    expect(to('mesa').filter((call) => call.body).map(({ request, body }) => [request, body]).sort()).toEqual([
      ['POST /api/main-machine/differences/copy', { entries: [{ entry: 'claude_skills/skills/a', keep: 'here' }, { entry: 'claude_skills/skills/b', keep: 'main' }] }],
      ['POST /api/main-machine/differences/sync', { entries: [{ entry: 'claude_skills/skills/d', keep: 'main' }] }],
    ]);

    calls = [];
    const left = await sendDecision(servers, decisionTasks(cards, { cards: { from_main: 'leave', different: 'leave' }, items: {} }), null, cards);
    expect(calls.filter((call) => call.body).map(({ host, request, body }) => [host, request, body]).sort()).toEqual([
      ['mesa.test', 'POST /api/main-machine/differences/ignore', { entries: ['claude_skills/skills/a', 'claude_skills/skills/b', 'claude_skills/skills/d'] }],
      ['torre.test', 'POST /api/main-machine/differences/ignore', { entries: ['claude_skills/skills/c', 'claude_skills/skills/b'] }],
    ]);
    expect(Object.keys(left.reads).sort()).toEqual(['mesa', 'torre']);

    calls = [];
    await acknowledgeConflicts(servers, mainMachineConflicts(servers, reads));
    expect(calls).toEqual([{ host: 'mesa.test', request: 'POST /api/main-machine/conflicts/seen', body: { seen: [{ entry: 'claude_agents/x', at: 5 }] } }]);
  });

  it('undoes through the main and says why when it cannot', async () => {
    const [servers, reads] = setup([{ server: 'casa', read: view('casa') }, { server: 'mesa', read: view('mesa') }]);
    const batch = newDecisionBatch();
    expect(batch).toMatch(/^[a-z0-9]{1,32}$/);
    replies['casa POST /api/main-machine/undo'] = [200, view('casa', { batches: [{ id: batch, at: 1, state: 'undoing', failures: [] }] })];
    const reply = await undoMainMachine(servers, reads, batch);
    expect(calls).toEqual([{ host: 'casa.test', request: 'POST /api/main-machine/undo', body: { batch } }]);
    expect(reply).toMatchObject({ error: '', reads: { casa: { state: 'ok', view: { batches: [{ id: batch, state: 'undoing' }] } } } });
    silent.add('casa');
    expect((await undoMainMachine(servers, reads, batch)).error).toBe(messages.main_machine_decide_undo_failed({ main: 'casa' }));
  });
});
