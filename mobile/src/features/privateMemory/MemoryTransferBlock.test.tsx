// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { memoryPlaceName, type MemoryPlaces, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({ sources: vi.fn(), preview: vi.fn(), import: vi.fn(), undo: vi.fn() }));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  memoryClaudeSources: calls.sources,
  memoryPlace: () => ({ preview: calls.preview, import: calls.import, undo: calls.undo, export: vi.fn() }),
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
  StateRow: ({ text, onRetry, retryLabel, onDismiss, dismissLabel }: { text: string; onRetry?: () => void; retryLabel?: string; onDismiss?: () => void; dismissLabel?: string }) =>
    createElement('p', null, text, onRetry && createElement('button', { onClick: onRetry }, retryLabel), onDismiss && createElement('button', { onClick: onDismiss }, dismissLabel)),
  Pill: ({ label, onPress, disabled }: { label: string; onPress: () => void; disabled?: boolean }) => createElement('button', { onClick: onPress, disabled }, label),
  Row: ({ title, onPress }: { title: string; onPress?: () => void }) => createElement('button', { 'aria-label': title, onClick: onPress }, title),
}));
vi.mock('./MemorySheets', async (original) => ({
  ...await original<typeof import('./MemorySheets')>(),
  ChoiceSheet: () => null,
}));

import { MemoryTransferBlock } from './MemoryTransferBlock';
import { resetKept } from '../config/keptState';
import { toast } from '../../ui/Toast';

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

describe('Memória › o que ficou de fora e o que não voltou', () => {
  it('ficam no bloco depois de sair e voltar, até resolver ou dispensar', async () => {
    resetKept();
    calls.preview.mockResolvedValue({ digest: 'd1', entries: [{ id: 'n1', title: 'decisão' }, { id: 'n2', title: 'regra' }] });
    calls.import.mockResolvedValue({ batch: 'b1', imported: 1, skipped_notes: [{ source: '', file: 'regra', reason: 'destination_unreadable' }] });
    const press = async (c: HTMLElement, label: string) => {
      const target = [...c.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === label)!;
      await act(async () => target.click());
    };
    const first = await mount();
    await openPaste(first);
    await act(async () => {
      const input = area(first);
      input.value = '# Notas';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await press(first, m.mobile_memory_paste_review());
    await press(first, m.mobile_memory_paste_import());
    calls.undo.mockResolvedValue({ undone: true, not_restored: ['notes/x'] });
    const action = vi.mocked(toast.notice).mock.calls.at(-1)![2]!;
    await act(async () => action.onPress());
    await unmountAll();

    const skipped = m.memory_claude_skipped_destination_unreadable();
    const left = m.memory_undo_not_restored({ notes: 'notes/x' });
    const back = await mount();
    expect(back.textContent).toContain(skipped);
    expect(back.textContent).toContain(left);
    await press(back, m.session_dismiss());
    expect(back.textContent).not.toContain(skipped);

    calls.undo.mockResolvedValue({ undone: true });
    await press(back, m.mobile_memory_undo());
    expect(calls.undo).toHaveBeenLastCalledWith('b1');
    expect(back.textContent).not.toContain(left);

    // O texto que não entrou inteiro continua no rascunho.
    await openPaste(back);
    expect(area(back).value).toBe('# Notas');
  });

  it('no Conhecimento, o mesmo título noutro tema não tira o aviso nem o rascunho', async () => {
    resetKept();
    calls.preview.mockResolvedValue({ digest: 'd1', entries: [{ id: 'n1', title: 'Regra' }] });
    const type = async (input: HTMLTextAreaElement, value: string) => act(async () => {
      input.value = value;
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    const press = async (c: HTMLElement, label: string) => {
      const target = [...c.querySelectorAll<HTMLButtonElement>('section button')].find((b) => b.textContent === label)!;
      await act(async () => target.click());
    };
    const open = async () => {
      await unmountAll();
      const c = await mount();
      await act(async () => c.querySelector<HTMLButtonElement>(`[aria-label="${m.mobile_memory_paste()}"]`)!.click());
      await press(c, memoryPlaceName('conhecimento'));
      return c;
    };
    const paste = async (topic: string, skipped: boolean) => {
      calls.import.mockResolvedValue({ batch: '', imported: skipped ? 0 : 1, skipped_notes: skipped ? [{ source: '', file: 'Regra', reason: 'destination_unreadable' }] : [] });
      const c = await open();
      await type(c.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.mobile_memory_topic_title()}"]`)!, topic);
      await type(area(c), '# Regra');
      await press(c, m.mobile_memory_paste_review());
      await press(c, m.mobile_memory_paste_import());
    };
    const notice = m.memory_claude_skipped_destination_unreadable();

    await paste('git', true);
    await paste('testes', false);
    const other = await open();
    expect(other.textContent).toContain(notice);
    expect(area(other).value).toBe('# Regra');
    await press(other, m.comum_cancelar());

    await paste('git', false);
    const done = await open();
    expect(calls.import).toHaveBeenCalledTimes(3);
    expect(done.textContent).not.toContain(notice);
    expect(area(done).value).toBe('');
  });
});
