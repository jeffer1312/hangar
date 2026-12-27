// @vitest-environment happy-dom
import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('react-native-reanimated', async (original) => (await import('./motion.nativeSetup')).withMotion(await original<object>()));
vi.mock('expo-router', () => ({ router: { push: vi.fn() } }));
vi.mock('expo-secure-store', () => ({ getItemAsync: vi.fn(async () => null), setItemAsync: vi.fn(async () => {}), deleteItemAsync: vi.fn(async () => {}) }));
vi.mock('expo-constants', () => ({ default: { expoConfig: { version: '2.14.0' } } }));
vi.mock('expo-blur', async () => ({ BlurView: (await import('react-native')).View, BlurTargetView: (await import('react-native')).View }));
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('expo-file-system', () => ({ Directory: class {}, File: class {}, Paths: { cache: '/tmp', document: '/tmp' } }));
vi.mock('react-native-keyboard-controller', async () => ({ KeyboardAvoidingView: (await import('react-native')).View }));
vi.mock('@lodev09/react-native-true-sheet', () => ({ TrueSheet: () => null }));
vi.mock('sonner-native', () => ({ toast: { error: vi.fn(), success: vi.fn() }, Toaster: () => null }));

import { Alert } from 'react-native';
import { joinList, parseMainMachine } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { prefs } from '../../stores/prefs';
import { useServers } from '../../stores/servers';
import { fakeNetwork, fakeServer, type FakeMachine } from './fakeMachines.nativeSetup';
import { DecideOverlay, useDecisionRun } from './Decide';
import { MachineDifferences, MachineSync, useMainMachineOverview } from './Differences';
import { moving } from './motion.nativeSetup';
import { TRIP_MS } from './Stage';
import { _resetMainMachineForTests, pageReadMs, useMainMachine, useMainMachineFollow } from './store';

let root: Root;
let container: HTMLDivElement;
const choice = { main: 'casa', apart: [] as string[], stamp: 10, origin: 'casa' };
const button = (label: string) => [...container.querySelectorAll('button')].find((one) => one.getAttribute('aria-label') === label);
/** Em passos: o React só roda os efeitos ao sair de cada `act`, e um passo da tela arma o tempo do seguinte. */
async function tick(ms = 0) {
  for (let left = ms; left >= 0; left -= 250) await act(async () => { await vi.advanceTimersByTimeAsync(Math.min(left, 250)); });
}
const click = async (label: string) => {
  const target = button(label);
  expect(target, label).toBeDefined();
  await act(async () => { target!.click(); await vi.advanceTimersByTimeAsync(0); });
};

/** A página Máquinas e a tela de decidir por cima dela, no ritmo de verdade. */
function Page() {
  const { progress } = useMainMachineOverview();
  const { since } = useDecisionRun();
  const deciding = useMainMachine((s) => s.deciding !== null);
  useMainMachineFollow(!deciding, pageReadMs(progress, since));
  return <><MachineDifferences /><DecideOverlay /></>;
}
function Detail({ id }: { id: string }) {
  useMainMachineFollow(true, 1_000);
  return <MachineSync server={fakeServer(id)} onNavigate={() => {}} />;
}
async function render(element: ReactElement) {
  await act(async () => { root.render(element); await vi.advanceTimersByTimeAsync(0); });
}

beforeEach(() => {
  vi.useFakeTimers();
  prefs.clearAll();
  _resetMainMachineForTests();
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa')], activeId: 'casa', ready: true, vaultReadable: true, aviso: null });
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => root.unmount());
  moving.on = false;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const skill = (name: string, kind = 'only_here', extra: object = {}) => ({ entry: `claude_skills/skills/${name}`, kind, can_delete: true, version: name, ...extra });
const posted = (calls: ReturnType<typeof fakeNetwork>) => calls.filter((call) => call.request.startsWith('POST'))
  .map(({ machine, request, body }) => ({ machine, path: request.replace('POST /api/main-machine/', ''), ...body }));
/** Uma escolha dentro do grupo dela: o cartão e o item têm as mesmas. */
async function pick(group: string, label: string) {
  const target = [...container.querySelectorAll('[role="radiogroup"]')].find((one) => one.getAttribute('aria-label') === group)?.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`);
  expect(target, `${group}: ${label}`).toBeTruthy();
  await act(async () => { target!.click(); await vi.advanceTimersByTimeAsync(0); });
}
const see = (title: string) => [title, m.main_machine_decide_where({ machines: 'mesa' }), m.main_machine_decide_see()].join('. ');
const batchOf = (id: string, state = 'applied', failures: object[] = []) => ({ id, at: 1_000_000, state, failures });

it('nada é copiado sem a pessoa dizer: o que vem marcado só deixa como está, e o Continuar já conclui', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('a'), skill('b')] };
  const calls = fakeNetwork({ casa: { choice }, mesa }, () => { mesa.differences = []; });
  await render(<Page />);
  expect(container.textContent).toContain(m.main_machine_decide_pending());
  expect(container.textContent).toContain(m.main_machine_decide_skills_many({ count: 2 }));
  await click(m.main_machine_decide_open());
  expect(container.textContent).toContain(m.main_machine_decide_title({ main: 'casa' }));
  expect(container.textContent).toContain(m.main_machine_decide_leave_hint({ machines: 'mesa' }));
  await click(m.main_machine_continue());
  await tick();
  expect(posted(calls)).toEqual([{ machine: 'mesa', path: 'differences/ignore', entries: [skill('a').entry, skill('b').entry] }]);
  expect(container.textContent).toBe('');
});

it('trazer para todas: confere o resumo, faz, e o Desfazer devolve tudo pela principal', async () => {
  const casa: FakeMachine = { choice };
  const mesa: FakeMachine = { choice, differences: [skill('falar')] };
  let batch = '';
  const calls = fakeNetwork({ casa, mesa }, (_machine, path, body) => {
    batch = body.batch;
    if (path.endsWith('/sync')) mesa.syncs = [{ id: 's', entry: skill('falar').entry, keep: 'here', state: 'sending' }];
    if (path.endsWith('/undo')) { casa.batches = [batchOf(batch, 'undoing')]; mesa.batches = [batchOf(batch)]; }
  });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await pick(m.main_machine_decide_skills_one(), m.main_machine_decide_bring());
  await click(m.main_machine_continue());
  expect(container.textContent).toContain(m.main_machine_decide_will_enter_one());
  expect(posted(calls)).toEqual([]);
  await click(m.main_machine_decide_confirm());
  expect(batch).toMatch(/^[a-z0-9]{1,32}$/);
  expect(posted(calls)).toEqual([{ machine: 'mesa', path: 'differences/sync', batch, entries: [{ entry: skill('falar').entry, keep: 'here', missing: true, version: 'falar' }] }]);
  expect(button(m.main_machine_decide_doing())).toBeDefined();
  mesa.syncs = [{ id: 's', entry: skill('falar').entry, keep: 'here', state: 'done' }];
  mesa.differences = [];
  casa.batches = [batchOf(batch)];
  mesa.batches = [batchOf(batch)];
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_did_enter_one());
  expect(container.textContent).toContain(m.main_machine_decide_done_body());
  await click(m.main_machine_decide_undo());
  expect(posted(calls).at(-1)).toEqual({ machine: 'casa', path: 'undo', batch });
  expect(button(m.main_machine_decide_undoing())).toBeDefined();
  casa.batches = [batchOf(batch, 'undone')];
  mesa.batches = [batchOf(batch, 'undone')];
  mesa.syncs = [];
  mesa.differences = [skill('falar')];
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_undone_body());
  await click(m.main_machine_decide_finish());
  await click(m.main_machine_decide_open());
  expect(container.textContent).toContain(m.main_machine_decide_title({ main: 'casa' }));
  expect(container.textContent).not.toContain(m.main_machine_decide_undone());
});

/** Traz uma skill de mesa, já feita, e deixa a tela no "Pronto" com o lote guardado pela principal. */
async function bringOne(machines: Record<string, FakeMachine>, onUndo: (batch: string) => void = () => {}) {
  const { casa, mesa } = machines;
  mesa.differences = [skill('falar')];
  const calls = fakeNetwork(machines, (_machine, path, body) => {
    if (path.endsWith('/undo')) { onUndo(body.batch); return; }
    mesa.differences = [];
    mesa.syncs = [{ id: 's', entry: skill('falar').entry, keep: 'here', state: 'done' }];
    casa.batches = [batchOf(body.batch)];
    mesa.batches = [batchOf(body.batch)];
  });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await pick(m.main_machine_decide_skills_one(), m.main_machine_decide_bring());
  await click(m.main_machine_continue());
  await click(m.main_machine_decide_confirm());
  await tick(1_000);
  return calls;
}

it('só diz "Pronto" quando as outras aplicaram, e volta atrás se a diferença reaparece', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  const { entry } = skill('falar');
  const mesa: FakeMachine = { choice };
  const sala: FakeMachine = { choice, syncs: [{ id: 'r', entry, keep: 'main', state: 'sending' }] };
  await bringOne({ casa: { choice }, mesa, sala });
  expect(button(m.main_machine_decide_doing())).toBeDefined();
  sala.syncs = [{ id: 'r', entry, keep: 'main', state: 'done' }];
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_did_enter_one());
  mesa.syncs = [];
  mesa.differences = [skill('falar')];
  await tick(5_000);
  expect(button(m.main_machine_decide_doing())).toBeDefined();
});

it('mandar de volta termina mesmo com outra máquina na versão própria dela', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  const { entry } = skill('velha');
  const sala: FakeMachine = { choice, differences: [skill('velha', 'gone_here', { version: null })] };
  fakeNetwork({ casa: { choice }, mesa: { choice, differences: [skill('velha', 'changed')] }, sala }, () => {
    sala.differences = [];
    sala.syncs = [{ id: 's', entry, keep: 'main', state: 'done' }];
  });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await pick(m.main_machine_decide_from_main_one({ main: 'casa' }), m.main_machine_decide_send());
  await click(m.main_machine_continue());
  await click(m.main_machine_decide_confirm());
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_did_enter_one());
});

it('a diferença que surge em quem não a mostrava na hora de confirmar não segura o "Pronto"', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  const { entry } = skill('c');
  const mesa: FakeMachine = { choice };
  const sala: FakeMachine = { choice, differences: [skill('c', 'changed')] };
  fakeNetwork({ casa: { choice }, mesa, sala }, () => {
    sala.differences = [];
    sala.syncs = [{ id: 's', entry, keep: 'here', state: 'done' }];
    mesa.differences = [skill('c', 'changed', { version: 'mesa' })];
  });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await pick(m.main_machine_decide_different_one(), m.main_machine_decide_use_there());
  await click(m.main_machine_continue());
  await click(m.main_machine_decide_confirm());
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_did_change_one());
});

it('quem ainda não comparou só segura o "Pronto" do que muda nela, e a máquina que saiu do app não segura nada', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  useMainMachine.setState({ reads: { velha: { state: 'ok', view: parseMainMachine({ machine: 'velha', compared: false })! } } });
  await bringOne({ casa: { choice }, mesa: { choice }, sala: { choice, compared: false } });
  expect(container.textContent).toContain(m.main_machine_decide_did_enter_one());
});

it('quem recebeu o pedido esqueceu dele: a que caiu sem confirmar não conta como feita, e no prazo a linha diz', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  const mesa: FakeMachine = { choice, differences: [skill('c', 'changed')] };
  const machines: Record<string, FakeMachine> = { casa: { choice }, mesa, sala: { choice, differences: [skill('c', 'changed')] } };
  fakeNetwork(machines, () => { mesa.differences = []; delete machines.sala; });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await pick(m.main_machine_decide_different_one(), m.main_machine_decide_use_there());
  await click(m.main_machine_continue());
  await click(m.main_machine_decide_confirm());
  await tick(1_000);
  expect(button(m.main_machine_decide_doing())).toBeDefined();
  await act(async () => { await vi.advanceTimersByTimeAsync(92_000); });
  expect(container.textContent).toContain(`sala: ${m.main_machine_later()}`);
  machines.sala = { choice };
  await tick(5_000);
  expect(container.textContent).toContain(m.main_machine_decide_did_change_one());
});

it('Desfazer de novo espera a máquina que falhou, e só mostra a falha desta vez', async () => {
  const failed = batchOf('lote1', 'partial', [{ entry: skill('falar').entry, code: 'config_sync_io' }]);
  const casa: FakeMachine = { choice, batches: [batchOf('lote1', 'undone')] };
  const mesa: FakeMachine = { choice, batches: [failed] };
  fakeNetwork({ casa, mesa }, () => {});
  await render(<Page />);
  expect(container.textContent).toContain(m.main_machine_err_write());
  await click(m.main_machine_decide_undo());
  await tick(2_000);
  expect(container.textContent).toContain(m.main_machine_decide_undoing());
  expect(container.textContent).not.toContain(m.main_machine_err_write());
  mesa.batches = [batchOf('lote1', 'undoing')];
  await tick(1_000);
  mesa.batches = [failed];
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_undo_partial());
  expect(container.textContent).toContain(m.main_machine_err_write());
});

it('com máquina desligada, o fim diz que ela recebe quando ligar', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  await bringOne({ casa: { choice }, mesa: { choice } });
  expect(container.textContent).toContain(`${m.main_machine_decide_done_later_one({ machines: 'sala' })} ${m.main_machine_decide_done_body()}`);
});

it('desfazer tem prazo: a que não confirmou volta quando ligar, também depois de fechar', async () => {
  const casa: FakeMachine = { choice };
  await bringOne({ casa, mesa: { choice } }, (batch) => { casa.batches = [batchOf(batch, 'undone')]; });
  await click(m.main_machine_decide_undo());
  expect(button(m.main_machine_decide_undoing())).toBeDefined();
  await act(async () => { await vi.advanceTimersByTimeAsync(92_000); });
  expect(container.textContent).toContain(m.main_machine_decide_undone_later({ machines: 'mesa' }));
  await click(m.main_machine_decide_finish());
  expect(useMainMachine.getState().deciding).toBeNull();
  expect(container.textContent).toContain(m.main_machine_decide_undone_later({ machines: 'mesa' }));
});

it('o Desfazer aceito que a principal não começa vira falha, e dá para pedir de novo', async () => {
  await bringOne({ casa: { choice }, mesa: { choice } });
  await click(m.main_machine_decide_undo());
  await act(async () => { await vi.advanceTimersByTimeAsync(92_000); });
  expect(container.textContent).toContain(m.main_machine_decide_undo_failed({ main: 'casa' }));
  expect(button(m.main_machine_decide_undo())).toBeDefined();
});

it.each([['config_sync_io', true], ['config_sync_item_changed', false], ['main_machine_undo_expired', false]])('desfeito em parte por %s: oferece de novo: %s', async (code, offered) => {
  const mesa: FakeMachine = { choice, batches: [batchOf('lote1', 'partial', [{ entry: skill('falar').entry, code }])] };
  fakeNetwork({ casa: { choice, batches: [batchOf('lote1', 'partial')] }, mesa });
  await render(<Page />);
  expect(container.textContent).toContain(m.main_machine_decide_undo_partial());
  expect(!!button(m.main_machine_decide_undo())).toBe(offered);
});

it('o que chega com o resumo aberto não entra no que se confirma, e continua para decidir', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('falar')] };
  const calls = fakeNetwork({ casa: { choice }, mesa }, () => {
    mesa.differences = [skill('foto')];
    mesa.syncs = [{ id: 's', entry: skill('falar').entry, keep: 'here', state: 'done' }];
  });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await pick(m.main_machine_decide_skills_one(), m.main_machine_decide_bring());
  await click(m.main_machine_continue());
  mesa.differences = [skill('falar'), skill('foto')];
  await tick(5_000);
  expect(container.textContent).toContain(m.main_machine_decide_will_enter_one());
  await click(m.main_machine_decide_confirm());
  expect(posted(calls)).toMatchObject([{ path: 'differences/sync', entries: [{ entry: skill('falar').entry, keep: 'here' }] }]);
  await tick(1_000);
  await click(m.main_machine_decide_finish());
  expect(container.textContent).toContain(m.main_machine_decide_pending());
  expect(container.textContent).toContain(m.main_machine_decide_skills_one());
});

it('só deixar como está não anuncia andamento, e a falha espera na página', async () => {
  fakeNetwork({ casa: { choice }, mesa: { choice, differences: [skill('a')] } }, () => 'main_machine_unavailable');
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await click(m.main_machine_continue());
  await tick();
  expect(useMainMachine.getState()).toMatchObject({ deciding: null, run: null });
  expect(container.textContent).toContain(`mesa: ${m.main_machine_err_unavailable()}`);
  await click(m.main_machine_decide_open());
  expect(container.textContent).toContain(m.main_machine_decide_title({ main: 'casa' }));
});

it('a máquina que reiniciou e ainda não comparou não tira os cartões nem as escolhas', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('falar')] };
  fakeNetwork({ casa: { choice }, mesa });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await pick(m.main_machine_decide_skills_one(), m.main_machine_decide_bring());
  Object.assign(mesa, { compared: false, differences: [] });
  await tick(5_000);
  expect(container.textContent).toContain(m.main_machine_decide_bring_hint({ main: 'casa' }));
  Object.assign(mesa, { compared: true });
  await tick(5_000);
  expect(container.textContent).toContain(m.main_machine_all_equal());
});

it('sem comparação desde que abriu, a tela continua lendo em vez de dizer que está tudo igual', async () => {
  fakeNetwork({ casa: { choice }, mesa: { choice, compared: false } });
  useMainMachine.setState({ deciding: 'page' });
  await render(<Page />);
  expect(container.textContent).toContain(m.main_machine_reading());
  expect(container.textContent).not.toContain(m.main_machine_all_equal());
});

it('a escolha do item vence a do cartão, e a descrição aparece mesmo sem tradução', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('falar', 'only_here', { about: 'Reads text aloud' }), skill('foto')] };
  const calls = fakeNetwork({ casa: { choice }, mesa });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  const title = m.main_machine_decide_skills_many({ count: 2 });
  await pick(title, m.main_machine_decide_delete());
  await click(see(title));
  expect(container.textContent).toContain('Reads text aloud');
  const chip = m.main_machine_decide_item_choice({ name: 'falar' });
  await click(chip);
  await pick(chip, m.main_machine_decide_bring());
  expect(button(chip)?.getAttribute('aria-valuetext')).toBe(m.main_machine_decide_bring());
  expect(container.textContent).toContain(m.main_machine_decide_mixed());
  await click(m.main_machine_continue());
  await click(m.main_machine_decide_confirm());
  expect(posted(calls).filter((one) => one.path.startsWith('differences/')).map(({ path, entries }) => [path, entries])).toEqual([
    ['differences/sync', [{ entry: skill('falar').entry, keep: 'here', missing: true, version: 'falar' }, { entry: skill('foto').entry, keep: 'delete', version: 'foto' }]],
  ]);
});

it('versões diferentes: cada item mostra as máquinas pelo nome', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  const calls = fakeNetwork({ casa: { choice }, mesa: { choice, differences: [skill('c', 'changed', { version: 'x' })] }, sala: { choice, differences: [skill('c', 'changed', { version: 'y' })] } });
  await render(<Page />);
  await click(m.main_machine_decide_open());
  expect(container.textContent).toContain(m.main_machine_decide_title_other());
  const title = m.main_machine_decide_different_one();
  await click([title, m.main_machine_decide_where({ machines: joinList(['casa', 'mesa', 'sala']) }), m.main_machine_decide_see()].join('. '));
  const chip = m.main_machine_decide_item_choice({ name: 'c' });
  await click(chip);
  await pick(chip, m.main_machine_decide_use({ machine: 'sala' }));
  await click(m.main_machine_continue());
  await click(m.main_machine_decide_confirm());
  expect(posted(calls)).toMatchObject([{ machine: 'sala', path: 'differences/sync', entries: [{ entry: skill('c').entry, keep: 'here' }] }]);
});

it('com um Hangar antigo, o resumo avisa, o pedido vai sem lote e não há Desfazer', async () => {
  const mesa: FakeMachine = { choice, can_undo: false, differences: [skill('nova', 'only_main', { version: null })] };
  const calls = fakeNetwork({ casa: { choice, batches: [batchOf('velho')] }, mesa }, () => { mesa.differences = []; mesa.syncs = [{ id: 's', entry: skill('nova').entry, keep: 'main', state: 'done' }]; });
  await render(<Page />);
  expect(button(m.main_machine_decide_undo())).toBeUndefined();
  await click(m.main_machine_decide_open());
  await click(m.main_machine_continue());
  expect(container.textContent).toContain(m.main_machine_decide_summary_no_undo({ machines: 'mesa' }));
  await click(m.main_machine_decide_confirm());
  expect(posted(calls)).toEqual([{ machine: 'mesa', path: 'differences/copy', entries: [{ entry: skill('nova').entry, keep: 'main' }] }]);
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_done_body_final());
  expect(button(m.main_machine_decide_undo())).toBeUndefined();
});

/** Abre, manda tudo o que vem marcado e deixa o pedido andando. */
async function sendAll() {
  await render(<Page />);
  await click(m.main_machine_decide_open());
  await click(m.main_machine_continue());
  await click(m.main_machine_decide_confirm());
}

it('a falha aparece na linha com o motivo e o que o programa respondeu', async () => {
  const entry = 'claude_plugins/plugin:x';
  const mesa: FakeMachine = { choice, differences: [{ entry, kind: 'only_main', can_delete: true, version: null }] };
  fakeNetwork({ casa: { choice }, mesa }, () => { mesa.syncs = [{ id: 's', entry, keep: 'main', state: 'failed', code: 'config_sync_plugin_failed', detail: 'sem rede' }]; });
  await sendAll();
  expect(container.textContent).toContain(m.main_machine_decide_partial());
  expect(container.textContent).toContain(m.main_machine_not_received({ machine: 'mesa', reason: m.main_machine_err_plugin() }));
  expect(container.textContent).toContain('sem rede');
  await click(m.main_machine_decide_finish());
  expect(button(m.main_machine_decide_open())).toBeDefined();
});

it('sair no meio não perde o andamento: a página continua mostrando até terminar', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('nova', 'only_main')] };
  fakeNetwork({ casa: { choice }, mesa }, () => { mesa.syncs = [{ id: 's', entry: skill('nova').entry, keep: 'main', state: 'sending' }]; });
  await sendAll();
  await click(m.native_close());
  expect(useMainMachine.getState().deciding).toBeNull();
  expect(container.textContent).toContain(m.main_machine_decide_doing());
  mesa.differences = [];
  mesa.syncs = [{ id: 's', entry: skill('nova').entry, keep: 'main', state: 'done' }];
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_did_enter_one());
});

it('a máquina que cai no meio do envio continua em "Fazendo…" até responder', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('nova', 'only_main')] };
  const machines: Record<string, FakeMachine> = { casa: { choice }, mesa };
  fakeNetwork(machines, () => { mesa.syncs = [{ id: 's', entry: skill('nova').entry, keep: 'main', state: 'sending' }]; });
  await sendAll();
  delete machines.mesa;
  await tick(1_000);
  expect(button(m.main_machine_decide_doing())).toBeDefined();
  machines.mesa = { choice };
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_done());
});

it('lista vazia de quem reiniciou no meio do envio não conta como feito', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('nova', 'only_main')] };
  fakeNetwork({ casa: { choice }, mesa }, () => { mesa.syncs = [{ id: 's', entry: skill('nova').entry, keep: 'main', state: 'sending' }]; });
  await sendAll();
  Object.assign(mesa, { compared: false, differences: [], syncs: [] });
  await tick(1_000);
  expect(button(m.main_machine_decide_doing())).toBeDefined();
  mesa.compared = true;
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_decide_did_enter_one());
});

it('enquanto a máquina ainda envia, o que espera na fila não se dá por perdido; o que ela esqueceu avisa', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('a', 'only_main'), skill('b', 'only_main')] };
  fakeNetwork({ casa: { choice }, mesa }, () => { mesa.syncs = [{ id: 's', entry: skill('a').entry, keep: 'main', state: 'sending' }]; });
  await sendAll();
  await act(async () => { await vi.advanceTimersByTimeAsync(92_000); });
  expect(container.textContent).not.toContain(m.main_machine_send_lost({ name: 'b' }));
  mesa.syncs = [];
  await act(async () => { await vi.advanceTimersByTimeAsync(92_000); });
  expect(container.textContent).toContain(m.main_machine_send_lost({ name: 'b' }));
});

it('sem resposta por 60 s, a página volta a ler no ritmo normal', async () => {
  const machines: Record<string, FakeMachine> = { casa: { choice }, mesa: { choice, differences: [skill('nova', 'only_main')] } };
  const calls = fakeNetwork(machines);
  const reads = () => calls.filter((call) => call.machine === 'casa' && call.request === 'GET /api/main-machine').length;
  await sendAll();
  await click(m.native_close());
  delete machines.mesa;
  await tick(1_000);
  const before = reads();
  await tick(10_000);
  expect(reads() - before).toBeGreaterThan(5);
  await tick(52_000);
  const after = reads();
  await tick(10_000);
  expect(reads() - after).toBeLessThan(5);
  expect(container.textContent).toContain(m.main_machine_decide_doing());
});

it('com movimento, "Fazendo…" fica até o ícone chegar, por mais rápido que o servidor termine', async () => {
  moving.on = true;
  const mesa: FakeMachine = { choice, differences: [skill('nova', 'only_main')] };
  fakeNetwork({ casa: { choice }, mesa }, () => { mesa.differences = []; mesa.syncs = [{ id: 's', entry: skill('nova').entry, keep: 'main', state: 'done' }]; });
  await sendAll();
  await tick(TRIP_MS - 500);
  expect(button(m.main_machine_decide_doing())).toBeDefined();
  await tick(1_000);
  expect(button(m.main_machine_decide_finish())).toBeDefined();
});

it('a última mudança fica na página com o Desfazer, que diz quando a principal não responde', async () => {
  const machines: Record<string, FakeMachine> = { casa: { choice, batches: [batchOf('lote1')] }, mesa: { choice, batches: [batchOf('lote1')] } };
  const calls = fakeNetwork(machines, () => { throw new TypeError('offline'); });
  await render(<Page />);
  await click(m.main_machine_decide_undo());
  expect(posted(calls)).toEqual([{ machine: 'casa', path: 'undo', batch: 'lote1' }]);
  expect(container.textContent).toContain(m.main_machine_decide_undo_failed({ main: 'casa' }));
  machines.casa.batches = [];
  await tick(5_000);
  expect(button(m.main_machine_decide_undo())).toBeUndefined();
});

it('máquina ligada sem a escolha a recebe já, e a que recusa só é tentada de novo depois de um intervalo', async () => {
  const calls = fakeNetwork({ casa: { choice }, mesa: { choice: null, refuse: 'main_machine_unavailable' } });
  const saves = () => calls.filter((call) => call.machine === 'mesa' && call.request === 'PUT /api/main-machine');
  await render(<Page />);
  await tick(10_000);
  expect(saves().map((call) => call.body)).toEqual([{ main: 'casa', apart: [], version: { stamp: 10, origin: 'casa' } }]);
  await act(async () => { await vi.advanceTimersByTimeAsync(300_000); });
  expect(saves()).toHaveLength(2);
});

it('conflito fica na tela até o "Entendi"', async () => {
  const mesa: FakeMachine = { choice, conflicts: [{ entry: 'hangar_prefs/shortcuts', at: 7, backup: '~/backup' }] };
  const calls = fakeNetwork({ casa: { choice }, mesa }, () => { mesa.conflicts = []; });
  await render(<Page />);
  expect(container.textContent).toContain('~/backup');
  await click(m.main_machine_understood());
  expect(calls.find((call) => call.request === 'POST /api/main-machine/conflicts/seen')?.body).toEqual({ seen: [{ entry: 'hangar_prefs/shortcuts', at: 7 }] });
  expect(container.textContent).toBe('');
});

it('no detalhe, desligar "Receber ajustes" separa a máquina sem trocar a principal', async () => {
  const calls = fakeNetwork({ casa: { choice }, mesa: { choice } });
  await render(<Detail id="mesa" />);
  expect(button(m.main_machine_receive_toggle())?.getAttribute('aria-checked')).toBe('true');
  await click(m.main_machine_receive_toggle());
  expect(calls.find((call) => call.request === 'PUT /api/main-machine')).toMatchObject({ machine: 'casa', body: { main: 'casa', apart: ['mesa'], known: 10 } });
  await tick(1_000);
  expect(button(m.main_machine_receive_toggle())?.getAttribute('aria-checked')).toBe('false');
});

it('"Tornar principal" só grava depois de confirmar', async () => {
  const alert = vi.spyOn(Alert, 'alert').mockImplementation(() => {});
  const calls = fakeNetwork({ casa: { choice }, mesa: { choice } });
  const saves = () => calls.filter((call) => call.request === 'PUT /api/main-machine');
  await render(<Detail id="mesa" />);
  await click(m.main_machine_make_main());
  expect(saves()).toEqual([]);
  const [title, , buttons] = alert.mock.calls[0];
  expect(title).toBe(m.main_machine_make_main_confirm_title({ machine: 'mesa' }));
  await act(async () => { buttons!.find((one) => one.text === m.main_machine_make_main())!.onPress!(); await vi.advanceTimersByTimeAsync(0); });
  expect(saves()[0]).toMatchObject({ machine: 'mesa', body: { main: 'mesa', known: 10 } });
});

it('a falha ao gravar no detalhe de uma máquina não aparece no de outra', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  fakeNetwork({ casa: { choice, refuse: 'main_machine_unavailable' }, mesa: { choice }, sala: { choice } });
  await render(<Detail id="mesa" />);
  await click(m.main_machine_receive_toggle());
  expect(container.textContent).toContain(m.main_machine_err_unavailable());
  await render(<Detail id="sala" />);
  expect(button(m.main_machine_receive_toggle())).toBeDefined();
  expect(container.textContent).not.toContain(m.main_machine_err_unavailable());
});
