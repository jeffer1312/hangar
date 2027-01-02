import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { disconnectOutsideApp, type OutsideAppsView } from '@hangar/core';
import { keptGet, keptKey, serverScope } from '../config/keptState';
import { fakeHangar, MUSE, SERVER } from './fakeHangar.nativeSetup';
import { closeWindow, readNow, RETRY_MS, watchOutsideApps } from './store';

const k = (field: string) => keptKey('outside_apps', serverScope(SERVER), field);
const view = () => keptGet<OutsideAppsView | null>(k('view'), null);
const failure = () => keptGet(k('failure'), '');
/** As leituras correm em sequência: cada volta deixa a resposta de uma chegar. */
async function pass(ms = 0) {
  await vi.advanceTimersByTimeAsync(ms);
  for (let i = 0; i < 5; i++) await vi.advanceTimersByTimeAsync(0);
}
let stop = () => {};

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { stop(); stop = () => {}; vi.unstubAllGlobals(); vi.useRealTimers(); });

describe('a espera por mudança', () => {
  it('lê na hora, espera a partir do que já tem e mostra a mudança', async () => {
    const hangar = fakeHangar();
    stop = watchOutsideApps(SERVER, k);
    await pass();
    expect(hangar.requests()).toEqual(['GET /', 'GET /?since=1']);
    hangar.change({ apps: [MUSE] });
    await pass();
    expect(view()?.apps).toHaveLength(1);
    expect(hangar.requests().at(-1)).toBe('GET /?since=2');
  });

  it('num Hangar sem esta tela, diz isso e não insiste', async () => {
    const hangar = fakeHangar();
    hangar.readStatus = 404;
    stop = watchOutsideApps(SERVER, k);
    await pass(RETRY_MS * 3);
    expect(failure()).toBe('outdated');
    expect(hangar.calls).toHaveLength(1);
  });

  it('a falha espera antes de repetir, e a volta limpa o aviso', async () => {
    const hangar = fakeHangar();
    hangar.readStatus = 500;
    stop = watchOutsideApps(SERVER, k);
    await pass();
    expect(failure()).toBe('failed');
    expect(hangar.calls).toHaveLength(1);
    hangar.readStatus = 200;
    await pass(RETRY_MS);
    expect(failure()).toBe('');
    expect(view()?.rev).toBe(1);
  });

  it('com a lista à vista, só a segunda falha seguida aparece', async () => {
    const hangar = fakeHangar();
    stop = watchOutsideApps(SERVER, k);
    await pass();
    hangar.readStatus = 500;
    hangar.change({});
    await pass();
    expect(failure()).toBe('');
    await pass(RETRY_MS);
    expect(failure()).toBe('failed');
    expect(view()).not.toBeNull();
  });

  it('parada, não lê mais', async () => {
    const hangar = fakeHangar();
    watchOutsideApps(SERVER, k)();
    await pass();
    const before = hangar.calls.length;
    hangar.change({ apps: [MUSE] });
    await pass(RETRY_MS * 2);
    expect(hangar.calls).toHaveLength(before);
  });
});

it('a leitura que começou antes não cobre a mais nova', async () => {
  const release: ((value: OutsideAppsView) => void)[] = [];
  const hangar = fakeHangar();
  vi.stubGlobal('fetch', vi.fn<typeof fetch>(() => new Promise((resolve) => { release.push((value) => resolve(new Response(JSON.stringify(value)))); })));
  const older = readNow(SERVER, k);
  const newer = readNow(SERVER, k);
  await pass();
  release[1]({ ...hangar.view, rev: 3, apps: [MUSE] });
  await newer;
  release[0]({ ...hangar.view, rev: 2 });
  await older;
  expect(view()?.rev).toBe(3);
});

it('a espera descartada por uma leitura mais nova continua do que está na tela', async () => {
  const pending: { url: string; answer: (value: OutsideAppsView) => void }[] = [];
  const hangar = fakeHangar();
  vi.stubGlobal('fetch', vi.fn<typeof fetch>((input) => new Promise((resolve) => {
    pending.push({ url: new URL(String(input)).search, answer: (value) => resolve(new Response(JSON.stringify(value))) });
  })));
  stop = watchOutsideApps(SERVER, k);
  await pass();
  const refresh = readNow(SERVER, k);
  await pass();
  pending[1].answer({ ...hangar.view, rev: 4 });
  await refresh;
  // A que começou antes traz o rev mais novo: fora da tela, ele não pode contar como visto.
  pending[0].answer({ ...hangar.view, rev: 5, apps: [MUSE] });
  await pass();
  expect(view()?.rev).toBe(4);
  expect(pending[2].url).toBe('?since=4');
});

describe('o que não teve resposta', () => {
  it('fecha a entrada de novo quando quem recusou foi o caminho, e não a máquina', async () => {
    const hangar = fakeHangar();
    hangar.writeStatus = 503;
    const closing = closeWindow(SERVER, 'minha');
    await pass();
    hangar.writeStatus = 200;
    await pass(1_000);
    await closing;
    expect(hangar.requests()).toEqual(['DELETE /window/minha', 'DELETE /window/minha']);
  });

  it('desconectar quem já saiu dá certo, e outra recusa não', async () => {
    const hangar = fakeHangar();
    hangar.writeStatus = 404;
    hangar.writeCode = 'outside_app_unknown';
    await expect(disconnectOutsideApp(SERVER, 'muse-1')).resolves.toEqual({ ok: true });
    hangar.writeStatus = 500;
    hangar.writeCode = '';
    await expect(disconnectOutsideApp(SERVER, 'muse-1')).rejects.toBeDefined();
  });
});
