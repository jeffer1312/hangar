// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ back: [] as (() => boolean)[], push: vi.fn(), said: [] as string[], height: 844 }));
vi.mock('react-native-reanimated', async (original) => (await import('./motion.nativeSetup')).withMotion(await original<object>()));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  BackHandler: { addEventListener: (_event: string, run: () => boolean) => {
    h.back.push(run);
    return { remove: () => { h.back.splice(h.back.indexOf(run), 1); } };
  } },
  AccessibilityInfo: { announceForAccessibility: (text: string) => { h.said.push(text); } },
  useWindowDimensions: () => ({ width: 390, height: h.height, scale: 3, fontScale: 1 }),
}));
vi.mock('expo-router', () => ({ router: { push: h.push } }));
vi.mock('expo-secure-store', () => ({ getItemAsync: vi.fn(async () => null), setItemAsync: vi.fn(async () => {}), deleteItemAsync: vi.fn(async () => {}) }));
vi.mock('expo-constants', () => ({ default: { expoConfig: { version: '2.14.0' } } }));
vi.mock('expo-blur', async () => ({ BlurView: (await import('react-native')).View, BlurTargetView: (await import('react-native')).View }));
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('expo-file-system', () => ({ Directory: class {}, File: class {}, Paths: { cache: '/tmp', document: '/tmp' } }));
vi.mock('react-native-keyboard-controller', async () => ({ KeyboardAvoidingView: (await import('react-native')).View }));
vi.mock('@lodev09/react-native-true-sheet', () => ({ TrueSheet: () => null }));
vi.mock('sonner-native', () => ({ toast: { error: vi.fn(), success: vi.fn() }, Toaster: () => null }));

import { mainMachineLinkText } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { prefs } from '../../stores/prefs';
import { useServers } from '../../stores/servers';
import { fakeNetwork, fakeServer, STEPS_WAITING, type FakeMachine } from './fakeMachines.nativeSetup';
import { MainMachineGate } from './MainMachineGate';
import { moving } from './motion.nativeSetup';
import { stagePlaces } from './Stage';
import { askMainMachine, closeDecision, nextPace, retryMainMachine, startPace, STEP_MS, useMainMachine, _resetMainMachineForTests } from './store';

let root: Root;
let container: HTMLDivElement;
let asked: boolean;
/** Em passos: o React só roda os efeitos ao sair de cada `act`, e um passo da tela arma o tempo do seguinte. */
async function tick(ms = 0) {
  for (let left = ms; left >= 0; left -= 250) await act(async () => { await vi.advanceTimersByTimeAsync(Math.min(left, 250)); });
}
const button = (label: string) => [...container.querySelectorAll('button')].find((one) => one.getAttribute('aria-label') === label);
const click = async (label: string) => {
  const target = button(label);
  expect(target, label).toBeDefined();
  await act(async () => { target!.click(); await vi.advanceTimersByTimeAsync(0); });
};
/** Abre o app: a pergunta da abertura e a tela dela. */
async function start(servers = [fakeServer('casa'), fakeServer('mesa')]) {
  useServers.setState({ servers, activeId: servers[0].id, ready: true, vaultReadable: true, aviso: null });
  await act(async () => root.render(<MainMachineGate />));
  await act(async () => { void askMainMachine().then(() => { asked = true; }); await vi.advanceTimersByTimeAsync(0); });
}

beforeEach(() => {
  vi.useFakeTimers();
  prefs.clearAll();
  _resetMainMachineForTests();
  h.back = [];
  h.push.mockClear();
  h.said = [];
  h.height = 844;
  asked = false;
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => root.unmount());
  moving.on = false;
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const known = (id: string) => fakeServer(id, { lan: { url: '', id } });
const blank = (): FakeMachine => ({ choice: null });

describe('a pergunta obrigatória', () => {
  it('o voltar não fecha, e as perguntas seguintes esperam', async () => {
    fakeNetwork({ casa: blank(), mesa: blank() });
    await start();
    expect(container.textContent).toContain(m.main_machine_choose_title());
    expect(h.back).toHaveLength(1);
    expect(h.back[0]()).toBe(true);
    await tick();
    expect(container.textContent).toContain(m.main_machine_choose_title());
    expect(asked).toBe(false);
  });

  it('com uma máquina só não pergunta nem consulta', async () => {
    const calls = fakeNetwork({ casa: blank() });
    await start([fakeServer('casa')]);
    expect(container.textContent).toBe('');
    expect(asked).toBe(true);
    expect(calls).toEqual([]);
  });

  it('a escolha já feita dispensa a pergunta sem esperar a máquina que demora', async () => {
    fakeNetwork({ casa: { choice: { main: 'casa', apart: [], stamp: 10, origin: 'casa' } }, mesa: { ...blank(), hang: true } });
    await start();
    expect(asked).toBe(true);
    expect(container.textContent).toBe('');
  });

  it('quem chegou depois recebe a escolha com a mesma versão', async () => {
    const calls = fakeNetwork({ casa: { choice: { main: 'casa', apart: [], stamp: 10, origin: 'casa' } }, mesa: blank() });
    await start();
    await tick();
    expect(container.textContent).toBe('');
    expect(calls.find((call) => call.machine === 'mesa' && call.request === 'PUT /api/main-machine')?.body)
      .toEqual({ main: 'casa', apart: [], version: { stamp: 10, origin: 'casa' } });
  });

  it('ao reabrir com a principal desligada, a escolha já vista dispensa a pergunta e vai a quem não a tem', async () => {
    const choice = { main: 'casa', apart: [], stamp: 10, origin: 'casa' };
    const servers = [fakeServer('casa', { lan: { url: '', id: 'casa' } }), fakeServer('mesa')];
    fakeNetwork({ casa: { choice }, mesa: { ...blank(), hang: true } });
    await start(servers);
    _resetMainMachineForTests();
    asked = false;
    const calls = fakeNetwork({ mesa: blank() });
    await start(servers);
    await tick(1_000);
    expect(asked).toBe(true);
    expect(container.textContent).toBe('');
    expect(calls.find((call) => call.machine === 'mesa' && call.request === 'PUT /api/main-machine')?.body)
      .toEqual({ main: 'casa', apart: [], version: { stamp: 10, origin: 'casa' } });
  });

  it('na volta do fundo, a máquina que estava desligada recebe a escolha', async () => {
    const machines: Record<string, FakeMachine> = { casa: { choice: { main: 'casa', apart: [], stamp: 10, origin: 'casa' } } };
    const calls = fakeNetwork(machines);
    await start([known('casa'), known('mesa')]);
    machines.mesa = blank();
    await act(async () => { await retryMainMachine(); });
    await tick(250);
    expect(calls.find((call) => call.machine === 'mesa' && call.request === 'PUT /api/main-machine')?.body)
      .toEqual({ main: 'casa', apart: [], version: { stamp: 10, origin: 'casa' } });
  });

  it('a escolha feita em outro aparelho fecha a tela', async () => {
    const machines = { casa: blank(), mesa: blank() };
    fakeNetwork(machines);
    await start();
    machines.casa.choice = { main: 'casa', apart: [], stamp: 10, origin: 'casa' };
    await tick(6_000);
    expect(container.textContent).toBe('');
    expect(asked).toBe(true);
  });

  it('com movimento, a saída anima e só então solta as perguntas seguintes', async () => {
    moving.on = true;
    const machines = { casa: blank(), mesa: blank() };
    fakeNetwork(machines);
    await start();
    machines.casa.choice = { main: 'casa', apart: [], stamp: 10, origin: 'casa' };
    await tick(5_000);
    expect(asked).toBe(false);
    await tick(1_000);
    expect(container.textContent).toBe('');
    expect(asked).toBe(true);
  });

  it('a máquina que demora não segura a pergunta, e o tour espera a conferência', async () => {
    fakeNetwork({ casa: blank(), mesa: { ...blank(), hang: true } });
    await start([known('casa'), known('mesa')]);
    await tick(2_000);
    expect(container.textContent).toBe('');
    expect(useMainMachine.getState().checked).toBe(false);
    await tick(1_500);
    expect(container.textContent).toContain(m.main_machine_choose_title());
  });

  it('todas fora do ar: sai da frente e volta quando alguma pode ser escolhida', async () => {
    const machines: Record<string, FakeMachine> = { casa: blank(), mesa: blank() };
    fakeNetwork(machines);
    await start([known('casa'), known('mesa')]);
    delete machines.casa;
    delete machines.mesa;
    await tick(6_000);
    expect(container.textContent).toBe('');
    expect(asked).toBe(true);
    machines.casa = blank();
    await tick(20_000);
    expect(container.textContent).toContain(m.main_machine_choose_title());
  });

  it('aberto sem rede, o app fica livre, e a volta do fundo pergunta', async () => {
    const machines: Record<string, FakeMachine> = {};
    fakeNetwork(machines);
    await start([known('casa'), known('mesa')]);
    expect(container.textContent).toBe('');
    expect(asked).toBe(true);
    machines.casa = blank();
    machines.mesa = blank();
    await act(async () => { void retryMainMachine(); await vi.advanceTimersByTimeAsync(0); });
    expect(container.textContent).toContain(m.main_machine_choose_title());
  });

  it('na tela baixa o palco some, e só o botão fica fora da rolagem', async () => {
    const times = () => container.textContent!.split('zelo').length - 1;
    fakeNetwork({ casa: blank(), zelo: blank() });
    await start([fakeServer('casa'), fakeServer('zelo')]);
    expect(times()).toBe(2);
    h.height = 380;
    await act(async () => root.render(<MainMachineGate key="low" />));
    expect(times()).toBe(1);
    const row = button('zelo')!;
    let shared: Element = container.querySelector('[role="header"]')!;
    while (!shared.contains(row)) shared = shared.parentElement!;
    expect(shared.contains(button(m.main_machine_pick())!)).toBe(false);
  });

  it('o leitor de tela diz o estado de cada máquina junto do nome', async () => {
    fakeNetwork({ casa: blank(), mesa: { ...blank(), deny: true } });
    await start();
    expect(button('casa')?.getAttribute('aria-valuetext')).toBe(m.main_machine_on());
    expect(button('mesa')?.getAttribute('aria-valuetext')).toBe(m.main_machine_refused());
  });

  it('escolhe a principal, separa uma e volta atrás tocando na principal', async () => {
    fakeNetwork({ casa: blank(), mesa: blank(), sala: blank() });
    await start([fakeServer('casa'), fakeServer('mesa'), fakeServer('sala')]);
    expect(button('casa')?.getAttribute('role')).toBe('radio');
    await click('casa');
    expect(container.textContent).toContain(m.main_machine_receive_title());
    expect(button('mesa')?.getAttribute('aria-checked')).toBe('true');
    expect(button(mainMachineLinkText('casa', 2))).toBeDefined();
    await click('sala');
    expect(button('sala')?.getAttribute('aria-checked')).toBe('false');
    expect(container.textContent).toContain(m.main_machine_apart());
    expect(button(mainMachineLinkText('casa', 1))).toBeDefined();
    await click('casa');
    expect(container.textContent).toContain(m.main_machine_choose_title());
    expect(button(m.main_machine_pick())?.disabled).toBe(true);
  });
});

describe('ligar', () => {
  it('falha ao gravar mostra "Tentar de novo", e a nova tentativa vai até o fim', async () => {
    const machines: Record<string, FakeMachine> = { casa: { ...blank(), refuse: 'main_machine_unavailable' }, mesa: blank() };
    fakeNetwork(machines);
    await start();
    await click('casa');
    await click(mainMachineLinkText('casa', 1));
    await tick(100);
    expect(container.textContent).toContain(m.main_machine_save_failed({ machines: 'casa' }));
    expect(container.textContent).toContain(m.main_machine_err_unavailable());
    expect(h.said.at(-1)).toContain(m.main_machine_err_unavailable());
    expect(button(m.main_machine_continue())).toBeUndefined();
    delete machines.casa.refuse;
    await click(m.main_machine_retry());
    expect(container.textContent).toContain(m.main_machine_linking_title());
    await tick(8_000);
    expect(container.textContent).toContain(m.main_machine_done_title());
    expect(h.said).toContain(`${m.main_machine_step_keys()}. ${m.main_machine_sent()}`);
    expect(asked).toBe(false);
    await click(m.main_machine_continue());
    expect(container.textContent).toBe('');
    expect(asked).toBe(true);
  });

  it('com diferença, a de decidir entra no lugar, e as perguntas da abertura esperam também por ela', async () => {
    fakeNetwork({ casa: blank(), mesa: { ...blank(), differences: [{ entry: 'claude_skills/skills/foto', kind: 'only_here', can_delete: true, version: 'x' }] } });
    await start();
    await click('casa');
    await click(mainMachineLinkText('casa', 1));
    await tick(8_000);
    expect(container.textContent).toContain(m.main_machine_done_title());
    await click(m.main_machine_continue());
    expect(container.textContent).toBe('');
    expect(useMainMachine.getState().deciding).toBe('gate');
    expect(asked).toBe(false);
    await act(async () => { closeDecision(); await vi.advanceTimersByTimeAsync(0); });
    expect(asked).toBe(true);
  });

  it('falhou de novo: dá para continuar sem escolha, e a pergunta volta na próxima abertura', async () => {
    fakeNetwork({ casa: { ...blank(), refuse: 'main_machine_unavailable' }, mesa: blank() });
    await start();
    await click('casa');
    await click(mainMachineLinkText('casa', 1));
    await tick(100);
    await click(m.main_machine_retry());
    await tick(100);
    await click(m.main_machine_continue());
    expect(container.textContent).toBe('');
    expect(asked).toBe(true);
    await act(async () => { await retryMainMachine(); });
    await tick(20_000);
    expect(container.textContent).toBe('');
    _resetMainMachineForTests();
    await start();
    expect(container.textContent).toContain(m.main_machine_choose_title());
  });

  it('demorou e não gravou: nunca oferece continuar no lugar de tentar de novo', async () => {
    let release = () => {};
    const hold = new Promise<void>((resolve) => { release = resolve; });
    fakeNetwork({ casa: { ...blank(), hold, refuse: 'main_machine_unavailable' }, mesa: blank() });
    await start();
    await click('casa');
    await click(mainMachineLinkText('casa', 1));
    await tick(21_000);
    expect(button(m.main_machine_continue())).toBeUndefined();
    await act(async () => { release(); await vi.advanceTimersByTimeAsync(0); });
    expect(button(m.main_machine_retry())).toBeDefined();
    expect(button(m.main_machine_continue())).toBeUndefined();
  });

  it('demora: passados 20 s a pessoa pode continuar', async () => {
    fakeNetwork({ casa: blank(), mesa: { ...blank(), steps: STEPS_WAITING } });
    await start();
    await click('casa');
    await click(mainMachineLinkText('casa', 1));
    await tick(15_000);
    expect(button(m.main_machine_continue())).toBeUndefined();
    await tick(6_000);
    expect(container.textContent).toContain(m.main_machine_slow_body());
    await click(m.main_machine_continue());
    expect(asked).toBe(true);
  });

  it('máquina sem a senha neste aparelho aparece como "Falta ligar" e leva à ligação dela', async () => {
    fakeNetwork({ casa: blank(), mesa: { ...blank(), main_known: false, error: 'main_machine_not_linked', steps: STEPS_WAITING } });
    await start([fakeServer('casa', { credential: 'device' }), fakeServer('mesa')]);
    await click('casa');
    await click(mainMachineLinkText('casa', 1));
    await tick(3_000);
    expect(container.textContent).toContain(m.main_machine_partial_title());
    expect(container.textContent).toContain(m.main_machine_unlinked());
    await act(async () => { [...container.querySelectorAll('button')].find((one) => one.textContent === m.main_machine_open_machines())!.click(); });
    expect(h.push).toHaveBeenCalledWith({ pathname: '/config/maquina', params: { id: 'mesa', view: 'peers' } });
    expect(asked).toBe(true);
  });
});

describe('o passo a passo', () => {
  type State = 'waiting' | 'sending' | 'done' | 'failed';
  const progress = (settings: State, keys: State = 'waiting') => {
    const steps = { settings, keys, rules: 'waiting' as State };
    return { steps, machines: [{ server: 'mesa', name: 'mesa', role: 'receives' as const, state: 'sending' as const, steps, reason: '', differences: 0 }] };
  };

  it('só parte quando a etapa começou de verdade', () => {
    const pace = startPace(0);
    expect(nextPace(pace, progress('waiting'), 5)).toEqual({ pace, wait: null });
    expect(nextPace(pace, progress('sending'), 5).pace.steps.settings).toBe('sending');
  });

  it('a etapa instantânea fica na tela o tempo do voo, e a demorada espera a confirmação', () => {
    const sent = nextPace(startPace(0), progress('done'), 0).pace;
    expect(nextPace(sent, progress('done'), STEP_MS - 1)).toEqual({ pace: sent, wait: 1 });
    expect(nextPace(sent, progress('sending'), STEP_MS * 9)).toEqual({ pace: sent, wait: null });
    const next = nextPace(sent, progress('done', 'done'), STEP_MS).pace;
    expect(next).toMatchObject({ index: 1, since: null, steps: { settings: 'done', keys: 'waiting' } });
    expect(nextPace(next, progress('done', 'done'), STEP_MS).pace).toBe(next);
  });
});

it('a principal vai ao centro, quem recebe se espalha e a separada fica onde estava', () => {
  const places = stagePlaces([{ role: 'receives' }, { role: 'main' }, { role: 'receives' }, { role: 'apart' }], 400);
  expect(places[1].to.x).toBe(200);
  expect(places[0].to.x).toBeLessThan(200);
  expect(places[2].to.x).toBeGreaterThan(200);
  expect(places[0].to.y).toBeGreaterThan(places[1].to.y);
  expect(places[3].to).toEqual(places[3].from);
});
