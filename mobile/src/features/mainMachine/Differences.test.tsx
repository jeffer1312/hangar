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
import * as m from '@hangar/core/src/paraglide/messages';
import { prefs } from '../../stores/prefs';
import { useServers } from '../../stores/servers';
import { fakeNetwork, fakeServer, type FakeMachine } from './fakeMachines.nativeSetup';
import { MachineDifferences, MachineSync, useMainMachineOverview } from './Differences';
import { moving } from './motion.nativeSetup';
import { useClock } from './Stage';
import { _resetMainMachineForTests, pageReadMs, useMainMachineFollow } from './store';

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

/** `paced`: no ritmo da página de verdade. */
function Page({ paced = false }: { paced?: boolean }) {
  const { progress, cards } = useMainMachineOverview();
  useMainMachineFollow(true, paced ? pageReadMs(progress, cards) : 1_000);
  return <MachineDifferences progress={progress} cards={cards} clock={useClock(false)} />;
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

const skill = (name: string, kind = 'only_here') => ({ entry: `claude_skills/skills/${name}`, kind, can_delete: true, version: name });

it('uma skill nova: um toque manda, e o cartão diz que ficou igual', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('hooked-ux')] };
  const calls = fakeNetwork({ casa: { choice }, mesa }, () => { mesa.syncs = [{ id: 'sync-1', entry: 'claude_skills/skills/hooked-ux', keep: 'here', state: 'sending' }]; });
  await render(<Page />);
  expect(container.textContent).toContain(m.main_machine_new_claude_skills({ machine: 'mesa' }));
  await click(m.main_machine_sync());
  expect(calls.find((call) => call.request === 'POST /api/main-machine/differences/copy')).toEqual({
    machine: 'mesa', request: 'POST /api/main-machine/differences/copy', body: { entries: [{ entry: 'claude_skills/skills/hooked-ux', keep: 'here' }] },
  });
  expect(button(m.main_machine_sending())).toBeDefined();
  mesa.syncs = [{ id: 'sync-1', entry: 'claude_skills/skills/hooked-ux', keep: 'here', state: 'done' }];
  mesa.differences = [];
  await tick(1_000);
  expect(button(m.main_machine_synced())).toBeDefined();
  expect(container.textContent).toContain(m.main_machine_sent_all());
});

it('a máquina que cai no meio do envio continua em "Enviando…" até responder', async () => {
  const entry = 'claude_skills/skills/hooked-ux';
  const mesa: FakeMachine = { choice, differences: [skill('hooked-ux')] };
  const machines: Record<string, FakeMachine> = { casa: { choice }, mesa };
  fakeNetwork(machines, () => { mesa.syncs = [{ id: 'sync-1', entry, keep: 'here', state: 'sending' }]; });
  await render(<Page />);
  await click(m.main_machine_sync());
  delete machines.mesa;
  await tick(1_000);
  expect(button(m.main_machine_sending())).toBeDefined();
  expect(button(m.main_machine_synced())).toBeUndefined();
  machines.mesa = { choice };
  await tick(1_000);
  expect(button(m.main_machine_synced())).toBeDefined();
});

it('sem resposta por 60 s, a leitura volta ao ritmo normal e o cartão segue em "Enviando…"', async () => {
  const machines: Record<string, FakeMachine> = { casa: { choice }, mesa: { choice, differences: [skill('hooked-ux')] } };
  const calls = fakeNetwork(machines);
  const reads = () => calls.filter((call) => call.machine === 'casa' && call.request === 'GET /api/main-machine').length;
  await render(<Page paced />);
  await click(m.main_machine_sync());
  delete machines.mesa;
  await tick(1_000);
  const before = reads();
  await tick(10_000);
  expect(reads() - before).toBeGreaterThan(5);
  await tick(52_000);
  const after = reads();
  await tick(10_000);
  expect(reads() - after).toBeLessThan(5);
  expect(button(m.main_machine_sending())).toBeDefined();
});

it('o envio que a máquina esqueceu avisa e devolve os botões', async () => {
  fakeNetwork({ casa: { choice }, mesa: { choice, differences: [skill('hooked-ux')] } });
  await render(<Page />);
  await click(m.main_machine_sync());
  expect(button(m.main_machine_sending())).toBeDefined();
  await act(async () => { await vi.advanceTimersByTimeAsync(92_000); });
  expect(container.textContent).toContain(m.main_machine_send_lost({ name: 'hooked-ux' }));
  expect(button(m.main_machine_retry())).toBeDefined();
});

it('a falha some quando a máquina responde já sem a diferença', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('hooked-ux')] };
  fakeNetwork({ casa: { choice }, mesa }, () => { throw new TypeError('offline'); });
  await render(<Page />);
  await click(m.main_machine_sync());
  expect(button(m.main_machine_retry())).toBeDefined();
  mesa.differences = [];
  await tick(1_000);
  expect(container.textContent).toBe('');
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

it('com movimento, "Enviando…" fica até o ícone chegar, por mais rápido que o servidor termine', async () => {
  moving.on = true;
  const mesa: FakeMachine = { choice, differences: [skill('hooked-ux')] };
  fakeNetwork({ casa: { choice }, mesa }, () => { mesa.syncs = [{ id: 'sync-1', entry: 'claude_skills/skills/hooked-ux', keep: 'here', state: 'sending' }]; });
  await render(<Page />);
  await click(m.main_machine_sync());
  mesa.syncs = [{ id: 'sync-1', entry: 'claude_skills/skills/hooked-ux', keep: 'here', state: 'done' }];
  mesa.differences = [];
  await tick(1_000);
  expect(button(m.main_machine_sending())).toBeDefined();
  await tick(500);
  expect(button(m.main_machine_synced())).toBeDefined();
});

it('"Deixar como está" que falhou se repete como "Deixar como está", sem mandar o item às outras', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('hooked-ux')] };
  let down = true;
  const calls = fakeNetwork({ casa: { choice }, mesa }, () => {
    if (down) throw new TypeError('offline');
    mesa.differences = [];
  });
  await render(<Page />);
  await click(m.main_machine_leave());
  expect(button(m.main_machine_retry())).toBeDefined();
  down = false;
  await click(m.main_machine_retry());
  expect(container.textContent).toBe('');
  expect(calls.filter((call) => /\/differences\/(sync|copy)$/.test(call.request))).toEqual([]);
});

it('envio que falhou mostra o motivo, o que o programa respondeu e "Tentar de novo"', async () => {
  const mesa: FakeMachine = { choice, differences: [{ entry: 'claude_plugins/plugin:x', kind: 'only_main', can_delete: true, version: null }] };
  fakeNetwork({ casa: { choice }, mesa }, () => {
    mesa.syncs = [{ id: 'sync-1', entry: 'claude_plugins/plugin:x', keep: 'main', state: 'failed', code: 'config_sync_plugin_failed', detail: 'sem rede' }];
  });
  await render(<Page />);
  await click(m.main_machine_sync());
  expect(container.textContent).toContain(m.main_machine_not_received({ machine: 'mesa', reason: m.main_machine_err_plugin() }));
  expect(container.textContent).toContain('sem rede');
  expect(button(m.main_machine_retry())).toBeDefined();
});

it('"Deixar como está" tira a diferença da tela', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('hooked-ux')] };
  fakeNetwork({ casa: { choice }, mesa }, (_machine, path) => { if (path.endsWith('/ignore')) mesa.differences = []; });
  await render(<Page />);
  await click(m.main_machine_leave());
  expect(container.textContent).toBe('');
});

const eraseLabel = (name: string) => m.main_machine_more({ name });
/** Responde "Apagar em todas" na pergunta aberta. */
async function confirmDeletion(alert: { mock: { calls: Parameters<typeof Alert.alert>[] } }, name: string) {
  const [title, body, buttons] = alert.mock.calls.at(-1)!;
  expect([title, body]).toEqual([m.main_machine_delete_confirm_title({ name }), m.main_machine_delete_confirm_body()]);
  await act(async () => { buttons!.find((one) => one.text === m.main_machine_delete_all())!.onPress!(); await vi.advanceTimersByTimeAsync(0); });
}

it('apagado numa máquina: a pessoa escolhe entre trazer de volta e apagar em todas, que pede confirmação', async () => {
  const alert = vi.spyOn(Alert, 'alert').mockImplementation(() => {});
  const mesa: FakeMachine = { choice, differences: [{ ...skill('velha', 'gone_here'), version: null }] };
  const calls = fakeNetwork({ casa: { choice }, mesa });
  await render(<Page />);
  expect(container.textContent).toContain(m.main_machine_gone_title({ machine: 'mesa' }));
  expect(button(m.main_machine_bring_back())).toBeDefined();
  await click(eraseLabel('velha'));
  expect(calls.filter((call) => call.request.startsWith('POST'))).toEqual([]);
  await confirmDeletion(alert, 'velha');
  expect(calls.find((call) => call.request.startsWith('POST'))?.body).toEqual({ entries: [{ entry: 'claude_skills/skills/velha', keep: 'delete' }] });
  expect(button(m.main_machine_deleting())).toBeDefined();
  mesa.differences = [];
  await tick(1_000);
  expect(button(m.main_machine_deleted())).toBeDefined();
  expect(container.textContent).toContain(m.main_machine_deleted_all());
});

it('só numa máquina também se apaga em todas, e a falha não vira um "Tentar de novo" que mandaria o item às outras', async () => {
  const alert = vi.spyOn(Alert, 'alert').mockImplementation(() => {});
  const mesa: FakeMachine = { choice, differences: [skill('velha')] };
  const calls = fakeNetwork({ casa: { choice }, mesa }, () => {
    mesa.syncs = [{ id: 'sync-1', entry: 'claude_skills/skills/velha', keep: 'delete', state: 'failed', code: 'config_sync_io' }];
  });
  await render(<Page />);
  await click(eraseLabel('velha'));
  await confirmDeletion(alert, 'velha');
  expect(calls.find((call) => call.request.startsWith('POST'))?.body).toEqual({ entries: [{ entry: 'claude_skills/skills/velha', keep: 'delete' }] });
  expect(container.textContent).toContain(m.main_machine_err_write());
  expect(button(m.main_machine_retry())).toBeUndefined();
  expect(button(m.main_machine_sync())).toBeDefined();
  expect(button(eraseLabel('velha'))).toBeDefined();
});

const posted = (calls: ReturnType<typeof fakeNetwork>) => calls.filter((call) => call.request.startsWith('POST')).map((call) => call.body.entries);
/** A linha de um tipo de ajuste: o rótulo leva junto o número ou o andamento. */
const group = (label: string) => [...container.querySelectorAll('button')].map((one) => one.getAttribute('aria-label') ?? '').find((one) => one.startsWith(`${label}, `));

it('muitas: um toque copia só o que falta, fora o que foi desmarcado, e a versão diferente não vai junto', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('a'), skill('b'), skill('c'), skill('d', 'changed')] };
  const calls = fakeNetwork({ casa: { choice }, mesa }, () => { mesa.syncs = ['a', 'c'].map((name) => ({ id: 'sync-1', entry: skill(name).entry, keep: 'here', state: 'sending' })); });
  await render(<Page />);
  expect(container.textContent).toContain(m.main_machine_match_title());
  await click(group(m.main_machine_group_skills())!);
  await click('b');
  await click(m.main_machine_match_go());
  // Apagar também está nas opções delas, e nunca entra aqui.
  expect(posted(calls)).toEqual([[{ entry: skill('a').entry, keep: 'here' }, { entry: skill('c').entry, keep: 'here' }]]);
  expect(group(m.main_machine_group_skills())).toContain(m.main_machine_group_progress({ done: 0, total: 2 }));
  mesa.syncs = [{ id: 'sync-1', entry: skill('a').entry, keep: 'here', state: 'done' }, { id: 'sync-1', entry: skill('c').entry, keep: 'here', state: 'sending' }];
  mesa.differences = [skill('b'), skill('c'), skill('d', 'changed')];
  await tick(1_000);
  expect(group(m.main_machine_group_skills())).toContain(m.main_machine_group_progress({ done: 1, total: 2 }));
});

it('muitas: enquanto a máquina ainda envia, a que espera na fila não se dá por perdida', async () => {
  const mesa: FakeMachine = { choice, differences: [skill('a'), skill('b')] };
  fakeNetwork({ casa: { choice }, mesa }, () => { mesa.syncs = [{ id: 'sync-1', entry: skill('a').entry, keep: 'here', state: 'sending' }]; });
  await render(<Page />);
  await click(m.main_machine_match_go());
  await act(async () => { await vi.advanceTimersByTimeAsync(92_000); });
  expect(button(m.main_machine_copying())).toBeDefined();
  expect(group(m.main_machine_group_skills())).toContain(m.main_machine_group_progress({ done: 0, total: 2 }));
});

it('muitas: a máquina que desliga no meio não segura o que ainda dá para copiar das outras', async () => {
  useServers.setState({ servers: [fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')] });
  const machines: Record<string, FakeMachine> = { casa: { choice }, mesa: { choice, differences: [skill('a')] }, sala: { choice, differences: [skill('b')] } };
  const calls = fakeNetwork(machines);
  await render(<Page />);
  await click(group(m.main_machine_group_skills())!);
  await click('b');
  await click(m.main_machine_match_go());
  expect(button(m.main_machine_copying())).toBeDefined();
  delete machines.mesa;
  await tick(1_000);
  await click(group(m.main_machine_group_skills())!);
  await click('b');
  await click(m.main_machine_match_go());
  expect(calls.filter((call) => call.request.startsWith('POST')).map((call) => [call.machine, call.body.entries[0].entry])).toEqual([['mesa', skill('a').entry], ['sala', skill('b').entry]]);
});

it('versões diferentes: nada vai sem escolher, e usar a da principal em todas pede confirmação', async () => {
  const alert = vi.spyOn(Alert, 'alert').mockImplementation(() => {});
  const mesa: FakeMachine = { choice, differences: [skill('c', 'changed'), skill('d', 'changed')] };
  const calls = fakeNetwork({ casa: { choice }, mesa });
  await render(<Page />);
  expect(container.textContent).toContain(m.main_machine_choices_title());
  expect(button(m.main_machine_match_go())).toBeUndefined();
  await click('c');
  expect(button(m.main_machine_version_of({ machine: 'casa' }))).toBeDefined();
  expect(button(m.main_machine_version_of({ machine: 'mesa' }))).toBeDefined();
  await click(m.main_machine_choices_main({ machine: 'casa' }));
  expect(posted(calls)).toEqual([]);
  const [title, , buttons] = alert.mock.calls[0];
  expect(title).toBe(m.main_machine_choices_main_confirm_title({ machine: 'casa', count: 2 }));
  await act(async () => { buttons!.find((one) => one.text === m.main_machine_choices_main_go())!.onPress!(); await vi.advanceTimersByTimeAsync(0); });
  expect(posted(calls)).toEqual([[{ entry: skill('c').entry, keep: 'main' }, { entry: skill('d').entry, keep: 'main' }]]);
  mesa.differences = [];
  await tick(1_000);
  expect(container.textContent).toContain(m.main_machine_all_equal());
  expect(container.textContent).not.toContain(m.main_machine_choices_title());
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
