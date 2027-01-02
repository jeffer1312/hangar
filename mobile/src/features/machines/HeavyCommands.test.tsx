// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ push: vi.fn(), copy: vi.fn(), focused: true }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: h.push }), useIsFocused: () => h.focused }));
vi.mock('expo-clipboard', () => ({ setStringAsync: h.copy }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {} }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: React.ReactNode }) => <div>{children}</div> }));
vi.mock('../../stores/sessions', async () => {
  const { create } = await import('zustand');
  return { useSessions: create(() => ({ rows: [], byServer: [], tags: {}, retain: () => () => {} })) };
});

import { AppState } from 'react-native';
import { configureApi, _limparEsfriamentoParaTestes, _resetRotasForTests, parkServer, registrarFalha, type HeavyMachine, type HeavyRole, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import HeavyCommands from './HeavyCommands';
import { HEAVY_OUT_READ_MS, HEAVY_READ_MS, _resetHeavyForTests } from './heavyMachines';

const GB = 1024 ** 3;
const NOW = new Date('2026-12-30T15:00:00Z');
const seconds = NOW.getTime() / 1000;
const base: HeavyMachine = {
  role: 'off', supported: true, os: 'linux', packages_ready: false, packages_command: 'sudo hangar-server remote-run-allow-packages',
  running: [], last_at: null, disk_free: 100 * GB, disk_needed: 15 * GB, cpu_pct: 7, mem_total: 32 * GB, mem_available: 24 * GB,
};
interface Fake {
  view: HeavyMachine | Record<string, unknown>;
  /** O nome que ela dá a si mesma; sem ele, o do endereço. */
  ident?: string;
  status?: number;
  down?: boolean;
  /** A gravação é recusada. */
  refuse?: boolean;
  holdGet?: Promise<void>;
  holdPut?: Promise<void>;
}
let machines: Record<string, Fake>;
let calls: string[];
let root: Root;
let container: HTMLDivElement;

const server = (id: string, extra: Partial<Server> = {}): Server => ({ id, label: id, baseUrl: `https://${id}.test`, token: `token-${id}`, ...extra });
const own = (...servers: Server[]) => useServers.setState({ servers, activeId: servers[0].id, ready: true, vaultReadable: true, aviso: null });
const tick = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const text = () => container.textContent ?? '';
const reads = (id: string) => calls.filter((call) => call === `GET ${id}`).length;
const button = (label: string) => [...container.querySelectorAll('button')].find((one) => one.getAttribute('aria-label') === label);
const radio = (name: string, role: string) => [...container.querySelectorAll('[role="radiogroup"]')]
  .find((one) => one.getAttribute('aria-label') === name)?.querySelector<HTMLButtonElement>(`[aria-label="${role}"]`);
const cards = () => [...container.querySelectorAll('[role="radiogroup"]')].map((one) => one.getAttribute('aria-label'));
const chosen = (name: string) => [...container.querySelectorAll('[role="radiogroup"]')]
  .find((one) => one.getAttribute('aria-label') === name)?.querySelector('[aria-checked="true"]')?.getAttribute('aria-label');
async function press(target: HTMLElement | null | undefined) {
  expect(target).toBeTruthy();
  await act(async () => { target!.click(); await vi.advanceTimersByTimeAsync(0); });
}
async function open() {
  await act(async () => { root.render(<HeavyCommands />); await vi.advanceTimersByTimeAsync(0); });
  await tick();
}
function gate() {
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  return { held, release };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  h.push.mockReset();
  h.copy.mockReset().mockResolvedValue(true);
  h.focused = true;
  _resetHeavyForTests();
  _limparEsfriamentoParaTestes();
  _resetRotasForTests();
  configureApi({ getBaseUrl: () => 'https://active.test', getToken: () => 'active', origin: null, onUnauthorized: () => {}, createEventSource: vi.fn() });
  machines = {};
  calls = [];
  vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (input, init) => {
    const url = new URL(String(input));
    const id = url.host.replace('.test', '');
    const machine = machines[id];
    const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
    if (!machine || machine.down) throw new TypeError('Failed to fetch');
    if (url.pathname === '/api/peers/identificador') return json({ identificador: machine.ident ?? id });
    if (url.pathname !== '/api/remote-runs/config') return json({}, 404);
    const method = init?.method ?? 'GET';
    calls.push(`${method} ${id}`);
    if (method === 'PUT') {
      await machine.holdPut;
      if (machine.refuse) return json({ detail: 'disco' }, 500);
      machine.view = { ...machine.view, role: (JSON.parse(String(init!.body)) as { role: HeavyRole }).role };
      return json(machine.view);
    }
    // A resposta é a da hora do pedido, mesmo que chegue bem depois.
    const body = JSON.stringify(machine.view);
    await machine.holdGet;
    return new Response(body, { status: machine.status ?? 200 });
  }));
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

it('a escolha vale na hora, diz que está gravando e fica quando a máquina grava', async () => {
  const put = gate();
  machines.casa = { view: base, holdPut: put.held };
  own(server('casa'));
  await open();
  expect(chosen('casa')).toBe(m.heavy_role_off());
  await press(radio('casa', m.heavy_role_help()));
  expect(chosen('casa')).toBe(m.heavy_role_help());
  expect(text()).toContain(m.heavy_saving());
  // Enquanto grava, outra escolha não sai por cima.
  await press(radio('casa', m.heavy_role_sandbox()));
  put.release();
  await tick();
  expect(text()).not.toContain(m.heavy_saving());
  expect(text()).toContain(m.heavy_role_help_desc());
  expect(calls.filter((call) => call.startsWith('PUT'))).toEqual(['PUT casa']);
});

it('a que não gravou volta à anterior, avisa, e tentar de novo grava', async () => {
  machines.casa = { view: base, refuse: true };
  own(server('casa'));
  await open();
  await press(radio('casa', m.heavy_role_help()));
  await tick();
  expect(chosen('casa')).toBe(m.heavy_role_off());
  expect(text()).toContain(m.heavy_failed_title());
  expect(text()).toContain(m.heavy_failed_body({ role: m.heavy_role_off() }));
  // A releitura não apaga o aviso.
  await tick(HEAVY_READ_MS);
  expect(text()).toContain(m.heavy_failed_title());
  machines.casa.refuse = false;
  await press(button(`${m.heavy_retry()}, casa`));
  await tick();
  expect(chosen('casa')).toBe(m.heavy_role_help());
  expect(text()).not.toContain(m.heavy_failed_title());
});

it('a leitura pedida antes da escolha não a desfaz ao chegar depois', async () => {
  machines.casa = { view: base };
  own(server('casa'));
  await open();
  const old = gate();
  machines.casa.holdGet = old.held;
  await tick(HEAVY_READ_MS);
  expect(reads('casa')).toBe(2);
  await press(radio('casa', m.heavy_role_help()));
  await tick();
  expect(text()).toContain(m.heavy_role_help_desc());
  machines.casa.holdGet = undefined;
  old.release();
  await tick();
  expect(chosen('casa')).toBe(m.heavy_role_help());
  await tick(HEAVY_READ_MS);
  expect(reads('casa')).toBe(3);
  expect(chosen('casa')).toBe(m.heavy_role_help());
});

it('quem não pode ajudar fica no fim, com o motivo e o que fazer', async () => {
  machines = {
    casa: { view: base }, estudio: { view: { ...base, supported: false, os: 'macos' } }, mesa: { view: { ...base, supported: false, os: 'windows' } },
    sala: { view: { ...base, role: 'help' }, down: true }, garagem: { view: {}, status: 404 }, porao: { view: { role: 'help', supported: true } },
  };
  own(...Object.keys(machines).map((id) => server(id)));
  await open();
  expect(text().indexOf(m.heavy_cannot())).toBeGreaterThan(text().indexOf(m.heavy_role_off_desc()));
  for (const reason of [m.heavy_not_linux_mac(), m.heavy_not_linux_windows(), m.heavy_offline()]) expect(text().split(reason)).toHaveLength(2);
  expect(text().split(m.heavy_outdated())).toHaveLength(3);
  expect(container.querySelectorAll('[role="radiogroup"]')).toHaveLength(1);

  await press(button(`${m.heavy_update()}, garagem`));
  expect(h.push).toHaveBeenCalledWith({ pathname: '/config/maquina', params: { id: 'garagem', view: 'maintenance' } });

  machines.sala.down = false;
  await press(button(`${m.heavy_try()}, sala`));
  await tick();
  expect(text()).not.toContain(m.heavy_offline());
  expect(chosen('sala')).toBe(m.heavy_role_help());
});

it('mostra um comando por linha, de quem veio, o tempo correndo e o total no topo', async () => {
  machines = {
    casa: { view: base },
    oficina: { view: { ...base, role: 'help', cpu_pct: 81, running: [
      { id: 'a', command: 'cargo test', from: 'casa', started_at: seconds - 7 }, { id: 'b', command: 'cargo clippy', from: 'fora', started_at: seconds - 65 },
    ] } },
  };
  own(server('casa', { label: 'notebook' }), server('oficina'));
  await open();
  expect(text()).toContain(m.heavy_running_many({ n: 2 }));
  expect(text()).toContain(`cargo test ${m.heavy_from({ machine: 'notebook' })}`);
  expect(text()).toContain(`cargo clippy ${m.heavy_from({ machine: 'fora' })}`);
  expect(text()).toContain('0:07');
  expect(text()).toContain('1:05');
  expect(text()).toContain('81%');
  await tick(1_000);
  expect(text()).toContain('0:08');
});

it('sem liberação mostra o comando para copiar; liberada, diz que está; sem disco, avisa', async () => {
  machines = { casa: { view: { ...base, role: 'sandbox' } }, deposito: { view: { ...base, role: 'help', disk_free: 9.4 * GB } } };
  own(server('casa'), server('deposito'));
  await open();
  expect(text()).toContain(m.heavy_disk_title({ free: 9 }));
  expect(text()).toContain(m.heavy_disk_body({ needed: 15 }));
  expect(text()).toContain(m.heavy_no_room());
  await press(button(`${m.heavy_copy()}, casa`));
  expect(h.copy).toHaveBeenCalledWith(base.packages_command);
  expect(button(`${m.heavy_copied()}, casa`)).toBeDefined();
  machines.casa.view = { ...machines.casa.view, packages_ready: true };
  await tick(HEAVY_READ_MS);
  expect(text()).not.toContain(m.heavy_unlock_title());
  expect(text()).toContain(m.heavy_unlocked());
});

it('só as máquinas do dono, uma vez cada', async () => {
  machines = { casa: { view: base }, casavpn: { view: base, ident: 'casa' }, amigo: { view: base } };
  own(server('casa'), server('casavpn'), server('amigo', { invite: true }));
  await open();
  await tick();
  expect(cards()).toEqual(['casa']);
  expect(reads('amigo')).toBe(0);
});

it('pergunta de novo o nome da máquina que não o disse', async () => {
  machines = { casa: { view: base }, casavpn: { view: base, ident: '' } };
  own(server('casa'), server('casavpn'));
  await open();
  await tick();
  expect(cards()).toEqual(['casa', 'casavpn']);
  machines.casavpn.ident = 'casa';
  await tick(HEAVY_READ_MS);
  await tick();
  expect(cards()).toEqual(['casa']);
});

it('com o primeiro endereço fora do ar, a máquina segue no cartão e a escolha vai pelo outro', async () => {
  machines = { casa: { view: base }, casavpn: { view: base, ident: 'casa' } };
  own(server('casa'), server('casavpn'));
  await open();
  await tick();
  expect([reads('casa'), reads('casavpn')]).toEqual([1, 1]);
  machines.casa.down = true;
  await tick(HEAVY_READ_MS);
  await tick(HEAVY_READ_MS);
  await tick();
  expect(cards()).toEqual(['casa']);
  expect(text()).not.toContain(m.heavy_offline());
  await press(radio('casa', m.heavy_role_help()));
  await tick();
  expect(calls.filter((call) => call.startsWith('PUT'))).toEqual(['PUT casavpn']);
  expect(chosen('casa')).toBe(m.heavy_role_help());

  machines.casavpn.down = true;
  await tick(HEAVY_READ_MS);
  await tick(HEAVY_READ_MS);
  await tick();
  expect(cards()).toEqual([]);
  expect(text().split(m.heavy_offline())).toHaveLength(2);
});

it.each([['down', () => m.heavy_offline()], ['status', () => m.heavy_failed_read()]] as const)('a primeira leitura perdida (%s) não tira o cartão; a segunda tira', async (how, reason) => {
  machines.casa = { view: base };
  own(server('casa'));
  await open();
  if (how === 'down') machines.casa.down = true; else machines.casa.status = 500;
  await tick(HEAVY_READ_MS);
  await tick();
  expect(cards()).toEqual(['casa']);
  expect(text()).not.toContain(reason());
  await tick(HEAVY_READ_MS);
  await tick();
  expect(cards()).toEqual([]);
  expect(text()).toContain(reason());
  // Ninguém respondeu: não se afirma que nada roda.
  expect(text()).not.toContain(m.heavy_running_none());

  machines.casa.down = false;
  machines.casa.status = undefined;
  await press(button(`${m.heavy_try()}, casa`));
  await tick();
  expect(cards()).toEqual(['casa']);
  // De volta, o ritmo é o da que responde.
  const before = reads('casa');
  await tick(HEAVY_READ_MS);
  expect(reads('casa')).toBe(before + 1);
});

it('uma leitura boa entre duas perdidas recomeça a conta', async () => {
  machines.casa = { view: base };
  own(server('casa'));
  await open();
  for (const status of [500, undefined, 500]) {
    machines.casa.status = status;
    await tick(HEAVY_READ_MS);
    await tick();
    expect(cards()).toEqual(['casa']);
  }
});

it('a espera das outras telas após falha não segura a segunda tentativa', async () => {
  machines.casa = { view: base };
  own(server('casa'));
  await open();
  machines.casa.down = true;
  await tick(HEAVY_READ_MS);
  await tick();
  // A lista de sessões também falhou com ela: a espera passa do ritmo da página.
  await tick(2_000);
  registrarFalha('casa');
  machines.casa.down = false;
  await tick(HEAVY_READ_MS - 2_000);
  await tick();
  expect(reads('casa')).toBe(2);
  expect(cards()).toEqual(['casa']);
});

it('para a máquina parada nada sai sozinho; Tentar a consulta', async () => {
  machines.casa = { view: base };
  own(server('casa'));
  parkServer('casa');
  await open();
  await tick(HEAVY_OUT_READ_MS);
  expect(vi.mocked(fetch).mock.calls.filter(([url]) => /remote-runs|identificador/.test(String(url)))).toEqual([]);
  await press(button(`${m.heavy_try()}, casa`));
  await tick();
  expect(cards()).toEqual(['casa']);
});

it('a que não pode ajudar é relida a cada dez segundos', async () => {
  machines = { estudio: { view: { ...base, supported: false, os: 'macos' } }, garagem: { view: {}, status: 404 }, porao: { view: {}, status: 500 } };
  own(...Object.keys(machines).map((id) => server(id)));
  await open();
  await tick(HEAVY_OUT_READ_MS - 1);
  expect(Object.keys(machines).map(reads)).toEqual([1, 1, 1]);
  await tick(1);
  expect(Object.keys(machines).map(reads)).toEqual([2, 2, 2]);
});

it('avisos na ordem falha, disco, liberação; gravando, disco e liberação são os da escolha anterior', async () => {
  const put = gate();
  machines.casa = { view: { ...base, role: 'sandbox', disk_free: 9.4 * GB }, refuse: true, holdPut: put.held };
  own(server('casa'));
  await open();
  await press(radio('casa', m.heavy_role_off()));
  expect(text()).toContain(m.heavy_saving());
  expect(text()).toContain(m.heavy_disk_title({ free: 9 }));
  expect(text()).toContain(m.heavy_unlock_title());
  put.release();
  await tick();
  const order = [m.heavy_failed_title(), m.heavy_disk_title({ free: 9 }), m.heavy_unlock_title()].map((title) => text().indexOf(title));
  expect(order.every((at) => at >= 0)).toBe(true);
  expect(order).toEqual([...order].sort((a, b) => a - b));
});

it('a carga fica entre 0 e 100%, e sem medida mostra um traço', async () => {
  machines = { casa: { view: { ...base, cpu_pct: 140 } }, oficina: { view: { ...base, cpu_pct: null } } };
  own(server('casa'), server('oficina'));
  await open();
  const cpu = [...container.querySelectorAll('[role="progressbar"]')].filter((one) => one.getAttribute('aria-label') === m.heavy_cpu());
  expect(cpu.map((one) => one.getAttribute('aria-valuetext'))).toEqual(['100%', '–']);
});

it('o recuo da opção não soma na largura, que é a do fundo que desliza', async () => {
  machines.casa = { view: base };
  own(server('casa'));
  await open();
  const option = radio('casa', m.heavy_role_off());
  expect(option).toBeTruthy();
  expect(option?.getAttribute('style') ?? '').not.toContain('padding');
});

it('relê a cada três segundos sem sobrepor leituras, e para ao sair da tela', async () => {
  machines.casa = { view: base };
  own(server('casa'));
  await open();
  expect(reads('casa')).toBe(1);
  await tick(HEAVY_READ_MS);
  expect(reads('casa')).toBe(2);
  const slow = gate();
  machines.casa.holdGet = slow.held;
  await tick(HEAVY_READ_MS);
  await tick(2 * HEAVY_READ_MS);
  expect(reads('casa')).toBe(3);
  slow.release();
  machines.casa.holdGet = undefined;
  await tick();
  h.focused = false;
  await act(async () => root.render(<HeavyCommands key="covered" />));
  await tick(4 * HEAVY_READ_MS);
  expect(reads('casa')).toBe(3);
});

it('em segundo plano para de ler, e a leitura cortada não vira "não respondeu"', async () => {
  let change!: (state: 'active' | 'background') => void;
  vi.spyOn(AppState, 'addEventListener').mockImplementation(((_event: string, listener: typeof change) => { change = listener; return { remove: () => {} }; }) as never);
  machines.casa = { view: base };
  own(server('casa'));
  await open();
  const cut = gate();
  machines.casa.holdGet = cut.held.then(() => { throw new TypeError('Failed to fetch'); });
  machines.casa.holdGet.catch(() => {});
  await tick(HEAVY_READ_MS);
  await act(async () => change('background'));
  cut.release();
  await tick(4 * HEAVY_READ_MS);
  expect(reads('casa')).toBe(2);
  expect(text()).not.toContain(m.heavy_offline());
  machines.casa.holdGet = undefined;
  await act(async () => change('active'));
  await tick();
  expect(reads('casa')).toBe(3);
  expect(chosen('casa')).toBe(m.heavy_role_off());
});
