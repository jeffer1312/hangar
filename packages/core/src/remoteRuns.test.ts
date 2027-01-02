import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import * as m from './paraglide/messages';
import { heavyElapsed, heavyHeadline, heavyIdleText, heavyMemoryPct, heavyShortDisk, readHeavyMachine, saveHeavyRole, type HeavyMachine } from './remoteRuns';

const GB = 1024 ** 3;
const pc = { id: 'pc-app', label: 'PC', baseUrl: 'https://pc.test', token: 't1' };
const machine: HeavyMachine = {
  role: 'help', supported: true, os: 'linux', packages_ready: false, packages_command: 'sudo hangar-server remote-run-allow-packages',
  running: [], last_at: null, disk_free: 100 * GB, disk_needed: 15 * GB, cpu_pct: 7, mem_total: 32 * GB, mem_available: 24 * GB,
};
const run = { id: 'a', command: 'cargo test', from: 'nb', started_at: 100 };

beforeEach(() => {
  _resetApiEnvForTests();
  _limparEsfriamentoParaTestes();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

const answers = (status: number, body: unknown) =>
  vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } }));

it('separa quem pode ajudar de quem não pode, com o motivo', async () => {
  answers(200, machine);
  expect(await readHeavyMachine(pc)).toEqual({ machine });
  answers(200, { ...machine, supported: false, os: 'macos' });
  expect(await readHeavyMachine(pc)).toEqual({ out: 'mac' });
  answers(200, { ...machine, supported: false, os: 'windows' });
  expect(await readHeavyMachine(pc)).toEqual({ out: 'windows' });
  answers(404, { detail: 'Not Found' });
  expect(await readHeavyMachine(pc)).toEqual({ out: 'outdated' });
  answers(200, { role: 'help', supported: true });
  expect(await readHeavyMachine(pc)).toEqual({ out: 'outdated' });
  answers(500, { detail: 'disco' });
  expect(await readHeavyMachine(pc)).toEqual({ out: 'failed' });
  vi.spyOn(globalThis, 'fetch').mockRejectedValue(new TypeError('Failed to fetch'));
  expect(await readHeavyMachine(pc)).toEqual({ out: 'offline' });
});

it('a escolha que não gravou sobe como erro', async () => {
  answers(500, { detail: 'disco' });
  await expect(saveHeavyRole(pc, 'sandbox')).rejects.toMatchObject({ status: 500 });
});

it('diz o que roda, o último e a falta de disco', () => {
  const time = (seconds: number) => `h${seconds}`;
  expect(heavyHeadline([{ machine }, { out: 'offline' }])).toBe(m.heavy_running_none());
  expect(heavyHeadline([{ machine: { ...machine, running: [run] } }])).toBe(m.heavy_running_one());
  expect(heavyHeadline([{ machine: { ...machine, running: [run, run] } }])).toBe(m.heavy_running_many({ n: 2 }));
  expect(heavyHeadline([{ out: 'offline' }, { out: 'failed' }, { out: 'outdated' }])).toBe('');
  expect(heavyHeadline([{ out: 'outdated' }, { out: 'mac' }])).toBe(m.heavy_running_none());
  const now = new Date(2027, 0, 2, 16, 30).getTime() / 1000;
  expect(heavyIdleText(machine, now, time)).toBe(m.heavy_free());
  expect(heavyIdleText({ ...machine, last_at: now - 120 }, now, time)).toBe(m.heavy_free_last({ time: `h${now - 120}` }));
  expect(heavyIdleText({ ...machine, last_at: now - 86_400 }, now, time)).toBe(m.heavy_free());
  const full = { ...machine, disk_free: 9.7 * GB };
  expect(heavyShortDisk(full)).toEqual({ free: 9, needed: 15 });
  expect(heavyIdleText(full, now, time)).toBe(m.heavy_no_room());
  expect(heavyShortDisk({ ...full, role: 'off' })).toBeNull();
  expect(heavyMemoryPct(machine)).toBe(25);
});

it('passa as horas da máquina para o relógio daqui', async () => {
  vi.useFakeTimers({ now: 1_000_000 });
  answers(200, { ...machine, now: 960, last_at: 950, running: [run] });
  try {
    expect(await readHeavyMachine(pc)).toMatchObject({ machine: { last_at: 990, running: [{ started_at: 140 }] } });
  } finally { vi.useRealTimers(); }
});

it('conta o tempo sem ficar negativo', () => {
  expect([heavyElapsed(100, 107.9), heavyElapsed(100, 850), heavyElapsed(100, 3825), heavyElapsed(100, 40)]).toEqual(['0:07', '12:30', '1:02:05', '0:00']);
});
