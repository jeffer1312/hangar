// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MemoryPlaces, Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({ sources: vi.fn() }));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  memoryClaudeSources: calls.sources,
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
  Pill: ({ label, onPress }: { label: string; onPress: () => void }) => createElement('button', { onClick: onPress }, label),
  Row: ({ title, onPress }: { title: string; onPress?: () => void }) => createElement('button', { 'aria-label': title, onClick: onPress }, title),
}));
vi.mock('./MemorySheets', async (original) => ({
  ...await original<typeof import('./MemorySheets')>(),
  ChoiceSheet: () => null,
}));

import { MemoryTransferBlock } from './MemoryTransferBlock';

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

    const back = await mount();
    await openPaste(back);
    expect(area(back).value).toBe('# Notas\n- decisão');
  });
});
