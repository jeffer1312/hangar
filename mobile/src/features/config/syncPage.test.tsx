// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Server, SyncSetup } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({ get: vi.fn(), setup: vi.fn(), disable: vi.fn() }));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getSyncSetupForServer: calls.get,
  setupSyncForServer: calls.setup,
  disableSyncForServer: calls.disable,
}));
vi.mock('../../stores/servers', () => ({
  useServers: (selector: (s: { active: () => Server }) => unknown) => selector({ active: () => a }),
}));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('./Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('./SectionCard', () => ({ SectionCard: ({ children }: { children: ReactNode }) => createElement('article', null, children) }));
vi.mock('./PageHeader', () => ({
  Pill: ({ label, onPress }: { label: string; onPress: () => void }) => createElement('button', { onClick: onPress }, label),
  PageHeader: () => null,
}));

import SyncPage from '../../../app/config/sync';
import { resetKept } from './keptState';

const off = { enabled: false, registered: true, user: 'ana' } as SyncSetup;
const on = { enabled: true, registered: true, user: 'ana' } as SyncSetup;
const roots = new Set<Root>();
async function mount() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(createElement(SyncPage)));
  return container;
}
async function unmountAll() {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
}
const button = (c: HTMLElement, label: string) => [...c.querySelectorAll('button')].find((b) => b.textContent === label);

beforeEach(() => {
  vi.resetAllMocks();
  calls.get.mockResolvedValue(off);
});
afterEach(unmountAll);

describe('Sincronização: sair e voltar', () => {
  it('reativar segue com a tela fechada e "ativada" aparece ao voltar', async () => {
    let finish: (s: SyncSetup) => void = () => {};
    calls.setup.mockReturnValue(new Promise<SyncSetup>((resolve) => { finish = resolve; }));
    const first = await mount();
    await act(async () => button(first, m.native_sync_config_reativar())!.click());
    await unmountAll();

    calls.get.mockResolvedValue(on);
    await act(async () => finish(on));
    const back = await mount();
    expect(back.textContent).toContain(m.native_sync_config_ativada());
  });

  it('a conferência da gravação que falhou segue na releitura de quem volta no meio dela', async () => {
    resetKept();
    calls.setup.mockRejectedValue(new Error('caiu a resposta'));
    const first = await mount();
    calls.get.mockReturnValue(new Promise<SyncSetup>(() => {}));
    await act(async () => button(first, m.native_sync_config_reativar())!.click());
    await unmountAll();

    // A gravação tinha valido: a releitura de quem volta confirma e tira o erro.
    calls.get.mockResolvedValue(on);
    const back = await mount();
    expect(back.textContent).toContain(m.native_sync_config_ativada());
    expect(back.querySelector('[role="alert"]')).toBeNull();
  });

  it('o erro que chegou com a tela fechada continua à vista ao voltar', async () => {
    let fail: (e: Error) => void = () => {};
    calls.setup.mockReturnValue(new Promise<SyncSetup>((_, reject) => { fail = reject; }));
    const first = await mount();
    await act(async () => button(first, m.native_sync_config_reativar())!.click());
    await unmountAll();

    await act(async () => fail(new Error('sem rede')));
    const back = await mount();
    expect(back.querySelector('[role="alert"]')?.textContent).toBe('sem rede');
  });
});
