// @vitest-environment happy-dom
import { act, createElement, StrictMode, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Server } from '@hangar/core';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const calls = vi.hoisted(() => ({ setGroupTag: vi.fn(), fetch: vi.fn(), ok: vi.fn(), error: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  setGroupTag: calls.setGroupTag,
  getGroupTag: calls.fetch,
}));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children, open }: { children: ReactNode; open: boolean }) => (open ? createElement('div', { role: 'dialog' }, children) : null) }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: calls.ok, erro: calls.error } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn(), error: vi.fn() } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  TextInput: ({ value, onChangeText, accessibilityLabel }: { value: string; onChangeText: (v: string) => void; accessibilityLabel?: string }) =>
    createElement('input', { value, 'aria-label': accessibilityLabel, onChange: (e: { target: { value: string } }) => onChangeText(e.target.value) }),
}));

import { GroupTagSheet } from './GroupTagSheet';
import * as m from '@hangar/core/src/paraglide/messages';

const server = { id: 'nb', label: 'notebook', baseUrl: 'http://nb', token: 't' } as Server;
const target = { server, name: 'ABC-1-front', gid: 'g1', tag: { label: 'velha', color: 'blue' as const } };
let root: Root;
let container: HTMLDivElement;
const onClose = vi.fn();
// Promessas já resolvidas pelo mock: o act assíncrono esvazia a fila de microtarefas.
const settle = () => act(async () => {});
const input = () => container.querySelector<HTMLInputElement>('input')!;
const button = (label: string) => [...container.querySelectorAll<HTMLButtonElement>('button')]
  .find((b) => b.textContent === label || b.getAttribute('aria-label') === label)!;
const type = (value: string) => act(() => {
  const el = input();
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(el, value);
  el.dispatchEvent(new Event('input', { bubbles: true }));
});

beforeEach(() => {
  vi.clearAllMocks();
  calls.fetch.mockResolvedValue({ label: 'bulas', color: 'pink' });
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(() => act(() => root.unmount()));

describe('folha da etiqueta do grupo', () => {
  it('mostra que carrega e depois a etiqueta gravada no grupo', async () => {
    let answer!: (v: unknown) => void;
    calls.fetch.mockReturnValue(new Promise((r) => { answer = r; }));
    act(() => root.render(createElement(GroupTagSheet, { target, onClose })));
    expect(container.textContent).toContain(m.group_tag_loading());
    expect(calls.fetch).toHaveBeenCalledWith('ABC-1-front', server);
    await act(async () => answer({ label: 'bulas', color: 'pink' }));
    expect(container.textContent).not.toContain(m.group_tag_loading());
    expect(input().value).toBe('bulas');
  });

  it('remontada (StrictMode), ainda aplica a etiqueta lida e sai do carregando', async () => {
    act(() => root.render(createElement(StrictMode, null, createElement(GroupTagSheet, { target, onClose }))));
    await settle();
    expect(container.textContent).not.toContain(m.group_tag_loading());
    expect(input().value).toBe('bulas');
  });

  it('salva o texto aparado e a cor escolhida, avisa e fecha', async () => {
    calls.setGroupTag.mockResolvedValue({ tag: { label: 'front', color: 'green' }, version: 2 });
    act(() => root.render(createElement(GroupTagSheet, { target, onClose })));
    await settle();
    type('  front ');
    act(() => button(m.tags_color_green()).click());
    await act(async () => button(m.group_tag_save()).click());
    expect(calls.setGroupTag).toHaveBeenCalledWith('ABC-1-front', { label: 'front', color: 'green' }, server);
    expect(calls.ok).toHaveBeenCalledWith(m.group_tag_saved());
    expect(onClose).toHaveBeenCalled();
  });

  it('remover manda a etiqueta vazia', async () => {
    calls.setGroupTag.mockResolvedValue({ tag: null, version: 3 });
    act(() => root.render(createElement(GroupTagSheet, { target, onClose })));
    await settle();
    await act(async () => button(m.group_tag_remove()).click());
    expect(calls.setGroupTag).toHaveBeenCalledWith('ABC-1-front', { label: null, color: null }, server);
  });

  it('remover segue a etiqueta lida do grupo, não a da lista', async () => {
    act(() => root.render(createElement(GroupTagSheet, { target: { ...target, tag: null }, onClose })));
    await settle();
    expect(button(m.group_tag_remove())).toBeDefined();
    act(() => root.unmount());
    root = createRoot(container);
    calls.fetch.mockResolvedValue(null);
    act(() => root.render(createElement(GroupTagSheet, { target, onClose })));
    await settle();
    expect(button(m.group_tag_remove())).toBeUndefined();
  });

  it('máquina sem a rota: diz que precisa atualizar e não fecha', async () => {
    calls.setGroupTag.mockResolvedValue(null);
    act(() => root.render(createElement(GroupTagSheet, { target, onClose })));
    await settle();
    await act(async () => button(m.group_tag_save()).click());
    expect(container.textContent).toContain(m.group_tag_server_outdated());
    expect(onClose).not.toHaveBeenCalled();
  });

  it('texto acima do limite não sai do aparelho', async () => {
    act(() => root.render(createElement(GroupTagSheet, { target, onClose })));
    await settle();
    type('treze letras!');
    expect(container.textContent).toContain(m.group_tag_limit({ max: 12 }));
    expect(button(m.group_tag_save()).disabled).toBe(true);
  });

  it('recusa do servidor aparece na folha', async () => {
    calls.setGroupTag.mockRejectedValue(new Error('A máquina dona do grupo está fora'));
    act(() => root.render(createElement(GroupTagSheet, { target, onClose })));
    await settle();
    await act(async () => button(m.group_tag_save()).click());
    expect(container.textContent).toContain('A máquina dona do grupo está fora');
    expect(onClose).not.toHaveBeenCalled();
  });

  it('falha ao ler a etiqueta mostra o erro e deixa editar com a da lista', async () => {
    calls.fetch.mockRejectedValue(new Error('sem rede'));
    act(() => root.render(createElement(GroupTagSheet, { target, onClose })));
    await settle();
    expect(container.textContent).toContain('sem rede');
    expect(input().value).toBe('velha');
  });
});
