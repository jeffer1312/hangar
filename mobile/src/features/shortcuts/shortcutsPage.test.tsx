// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({ get: vi.fn(), patch: vi.fn(), import: vi.fn() }));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getConfigForServer: calls.get,
  patchConfigForServer: calls.patch,
  importShortcuts: calls.import,
}));
vi.mock('../../stores/servers', () => ({
  useServers: (selector: (s: { active: () => Server }) => unknown) => selector({ active: () => a }),
}));
vi.mock('expo-document-picker', () => ({ getDocumentAsync: vi.fn() }));
vi.mock('expo-file-system', () => ({ Directory: { pickDirectoryAsync: vi.fn() }, File: class { size = 16; async text() { return '{"version":1}'; } } }));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  Switch: () => null,
}));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../config/SectionCard', () => ({ SectionCard: ({ children }: { children: ReactNode }) => createElement('article', null, children) }));
vi.mock('../config/Segmented', () => ({ Segmented: () => null }));
vi.mock('../config/PageHeader', () => ({
  Pill: ({ label, onPress }: { label: string; onPress: () => void }) => createElement('button', { onClick: onPress }, label),
  PageHeader: () => null,
}));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('./ShortcutIcon', () => ({ ShortcutIcon: () => null, GLYPHS: [], NATIVE_LABEL: new Proxy({}, { get: () => () => 'nativo' }), NATIVE_ICON: {} }));

import * as DocumentPicker from 'expo-document-picker';
import ShortcutsScreen from '../../../app/config/shortcuts';

const roots = new Set<Root>();
async function mount() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(createElement(ShortcutsScreen)));
  return container;
}
async function unmountAll() {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
}
const field = (c: HTMLElement, label: string) => c.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`);

beforeEach(() => {
  vi.resetAllMocks();
  calls.get.mockResolvedValue({ campos: { shortcuts: { valor: '' } } });
});
afterEach(unmountAll);

describe('Atalhos: sair e voltar', () => {
  it('o atalho sendo criado volta com a tela', async () => {
    const first = await mount();
    await act(async () => [...first.querySelectorAll('button')].find((b) => b.textContent === m.native_shortcuts_add())!.click());
    await act(async () => {
      const input = field(first, m.native_shortcuts_label())!;
      input.value = 'Deploy';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await unmountAll();

    const back = await mount();
    expect(field(back, m.native_shortcuts_label())?.value).toBe('Deploy');
  });

  it('a falha de gravar que chegou com a tela fechada aparece ao voltar', async () => {
    let fail: (e: Error) => void = () => {};
    calls.patch.mockReturnValue(new Promise((_, reject) => { fail = reject; }));
    const first = await mount();
    await act(async () => first.querySelector<HTMLButtonElement>(`[aria-label="${m.native_shortcuts_down()}"]`)!.click());
    expect(calls.patch).toHaveBeenCalledTimes(1);
    await unmountAll();

    await act(async () => fail(new Error('disco cheio')));
    const back = await mount();
    expect(back.querySelector('[role="alert"]')?.textContent).toBe('disco cheio');
  });

  it('gravar antes de a releitura da volta chegar não deixa o "carregando" preso', async () => {
    await mount();
    await unmountAll();
    let answer: (v: unknown) => void = () => {};
    calls.get.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    calls.patch.mockReturnValue(new Promise(() => {}));
    const back = await mount();
    expect(back.textContent).toContain(m.native_shortcuts_loading());

    await act(async () => back.querySelector<HTMLButtonElement>(`[aria-label="${m.native_shortcuts_down()}"]`)!.click());
    expect(calls.patch).toHaveBeenCalledTimes(1);
    await act(async () => answer({ campos: { shortcuts: { valor: '' } } }));
    expect(back.textContent).not.toContain(m.native_shortcuts_loading());
  });

  it('a importação que volta sem os segredos já digitados pede todos de novo antes de importar', async () => {
    vi.mocked(DocumentPicker.getDocumentAsync).mockResolvedValue({ canceled: false, assets: [{ uri: 'file:///pacote.json' }] } as never);
    calls.import.mockResolvedValue({ placeholders: [{ id: 'deploy', label: 'Deploy', names: ['TOKEN'] }], warnings: [] });
    calls.patch.mockResolvedValue({});
    const secret = (c: HTMLElement) => c.querySelector<HTMLTextAreaElement>('[aria-label="Deploy: TOKEN"]')!;
    const apply = (c: HTMLElement) => c.querySelector<HTMLElement>(`[role="button"][aria-label="${m.native_shortcuts_import()}"]`)!;
    const typeSecret = (c: HTMLElement, value: string) => act(async () => {
      secret(c).value = value;
      secret(c).dispatchEvent(new Event('input', { bubbles: true }));
    });
    const first = await mount();
    await act(async () => [...first.querySelectorAll('button')].find((b) => b.textContent === m.native_shortcuts_import())!.click());
    // Sem sair, o campo de atalho sem script pode ficar em branco, como antes.
    expect(apply(first).getAttribute('aria-disabled')).not.toBe('true');
    await typeSecret(first, 'segredo');
    await unmountAll();

    const back = await mount();
    expect(back.textContent).toContain(m.mobile_shortcuts_import_secrets_again());
    expect(secret(back).value).toBe('');
    await act(async () => apply(back).click());
    expect(calls.import).toHaveBeenCalledTimes(1);
    await typeSecret(back, 'segredo');
    await act(async () => apply(back).click());
    expect(calls.import).toHaveBeenLastCalledWith(expect.objectContaining({ apply: true, secrets: { deploy: { TOKEN: 'segredo' } } }), a);
  });
});
