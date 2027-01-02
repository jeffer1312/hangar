import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { OutsideAppsView } from '@hangar/core';
import { keptGet, keptKey, serverScope } from '../config/keptState';
import { fakeHangar, MUSE, SERVER } from './fakeHangar.nativeSetup';
import { readNow, RETRY_MS, watchOutsideApps } from './store';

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
