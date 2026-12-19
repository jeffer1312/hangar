// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MemoryPlaces, Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({ sources: vi.fn(), preview: vi.fn(), import: vi.fn() }));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  memoryClaudeSources: calls.sources,
  memoryPlace: () => ({ preview: calls.preview, import: calls.import, undo: vi.fn(), export: vi.fn() }),
}));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: ReactNode }) => createElement('section', null, children) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn(), notice: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: () => {}, success: () => {}, error: () => {} } }));
vi.mock('../assistant/AssistantPageParts', () => ({ usePalette: () => ({}) }));
vi.mock('./pageParts', () => ({
  CLAUDE_BRAND: '#000',
  Section: ({ children }: { children: ReactNode }) => createElement('div', null, children),
  Group: ({ children }: { children: ReactNode }) => createElement('div', null, children),
  StateRow: ({ text }: { text: string }) => createElement('p', null, text),
  Pill: ({ label, onPress, disabled }: { label: string; onPress: () => void; disabled?: boolean }) => createElement('button', { onClick: onPress, disabled }, label),
  Row: ({ title, onPress }: { title: string; onPress?: () => void }) => createElement('button', { 'aria-label': title, onClick: onPress }, title),
}));
vi.mock('./MemorySheets', async (original) => ({
  ...await original<typeof import('./MemorySheets')>(),
  ChoiceSheet: () => null,
}));

import { MemoryTransferBlock } from './MemoryTransferBlock';
import { resetKept } from '../config/keptState';

const places = { projects: [] } as unknown as MemoryPlaces;
const roots = new Set<Root>();
async function mount() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(createElement(MemoryTransferBlock, { server: a, places, onChanged: () => {} })));
  return container;
}
async function unmountAll() {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
}
async function openPaste(c: HTMLElement) {
  await act(async () => c.querySelector<HTMLButtonElement>(`[aria-label="${m.mobile_memory_paste()}"]`)!.click());
  const target = [...c.querySelectorAll<HTMLButtonElement>('section button')][0]!;
  await act(async () => target.click());
}
const area = (c: HTMLElement) => c.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.mobile_memory_paste()}"]`)!;

beforeEach(() => {
  vi.resetAllMocks();
  calls.sources.mockResolvedValue({ groups: [] });
});
afterEach(unmountAll);

describe('Memória › colar Markdown: sair e voltar', () => {
  it('o texto colado volta com a folha', async () => {
    const first = await mount();
    await openPaste(first);
    await act(async () => {
      const input = area(first);
      input.value = '# Notas\n- decisão';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await unmountAll();

    // A folha aberta volta aberta, com o texto.
    const back = await mount();
    expect(area(back).value).toBe('# Notas\n- decisão');
  });

  it('a importação que falha com a folha fechada volta aberta, mostrando o erro e o texto', async () => {
    resetKept();
    calls.preview.mockResolvedValue({ digest: 'd1', entries: [{ id: 'n1', title: 'decisão' }] });
    let fail: (e: Error) => void = () => {};
    calls.import.mockReturnValue(new Promise((_, reject) => { fail = reject; }));
    const first = await mount();
    await openPaste(first);
    await act(async () => {
      const input = area(first);
      input.value = '# Notas';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    const press = async (c: HTMLElement, label: string) => {
      const target = [...c.querySelectorAll<HTMLButtonElement>('section button')].find((b) => b.textContent === label)!;
      await act(async () => target.click());
    };
    await press(first, m.mobile_memory_paste_review());
    await press(first, m.mobile_memory_paste_import());
    expect(calls.import).toHaveBeenCalledTimes(1);
    await unmountAll();

    // Voltou com a importação em curso: a folha reabre, sem deixar importar de novo.
    const during = await mount();
    const again = [...during.querySelectorAll<HTMLButtonElement>('section button')].find((b) => b.textContent === m.mobile_memory_paste_import());
    expect(again?.disabled).toBe(true);
    await unmountAll();

    await act(async () => fail(new Error('fixture-import-failed')));
    const back = await mount();
    expect(back.querySelector('section')?.textContent).toContain('fixture-import-failed');
  });
});
