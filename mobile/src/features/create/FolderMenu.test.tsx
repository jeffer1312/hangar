// @vitest-environment happy-dom
import { act, createElement, useEffect } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { FOLDER_PICK_MS } from './ChoiceStage';
import { CwdPicker } from './CwdPicker';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const calls = vi.hoisted(() => ({ roots: vi.fn(), scan: vi.fn(), keyboard: false }));
vi.mock('expo-router', () => ({ useFocusEffect: (effect: () => void | (() => void)) => useEffect(() => effect(), [effect]) }));
vi.mock('react-native-keyboard-controller', () => ({ useKeyboardState: (select: (state: { isVisible: boolean }) => unknown) => select({ isVisible: calls.keyboard }) }));
vi.mock('@hangar/core', async (original) => ({ ...await original<object>(), getRootsForServer: calls.roots, scanDirForServer: calls.scan }));

const server = { id: 'a', label: 'gyn', baseUrl: 'https://a.local', token: 'fixture' };
const entry = (path: string, is_git = false) => ({ name: path.split('/').pop()!, path, is_git, has_claude_md: false, mtime: null });
const folders: Record<string, ReturnType<typeof entry>[]> = {
  '/casa': [entry('/casa/projetos'), entry('/casa/fotos')],
  '/casa/projetos': [entry('/casa/projetos/hangar', true)],
  '/casa/projetos/hangar': [],
  '/docs': [entry('/docs/projeto-velho')],
};

let root: Root;
let el: HTMLDivElement;
const onPick = vi.fn();
const onDone = vi.fn();
const find = (label: string) => [...el.querySelectorAll('button')].find((button) => button.getAttribute('aria-label') === label);
const tap = async (label: string) => {
  expect(find(label), label).toBeTruthy();
  await act(async () => find(label)!.click());
};
const type = (label: string, text: string) => act(async () => {
  const field = el.querySelector<HTMLTextAreaElement>(`[aria-label="${label}"]`)!;
  field.value = text;
  field.dispatchEvent(new Event('input', { bubbles: true }));
});
const openLabel = (nome: string) => m.native_create_open({ nome });
const useLabel = (nome: string) => m.native_create_use_named({ nome });
const render = (selected: string | null = null) => act(async () => root.render(createElement(CwdPicker, {
  server, onPick, onDone, selected, autoSelect: false, machine: { name: 'gyn', icon: 'Laptop' },
})));

beforeEach(() => {
  calls.keyboard = false;
  calls.roots.mockReset().mockResolvedValue([{ name: 'casa', path: '/casa' }, { name: 'docs', path: '/docs' }]);
  calls.scan.mockReset().mockImplementation(async (_server: unknown, _root: string, path: string) => ({ entries: folders[path] ?? [] }));
  onPick.mockReset();
  onDone.mockReset();
  el = document.createElement('div');
  root = createRoot(el);
});
afterEach(() => act(() => root.unmount()));

it('tocar na linha escolhe a pasta e fecha depois de ela entrar no caminho', async () => {
  await render();
  await tap('projetos');
  expect(onPick.mock.calls).toEqual([['/casa/projetos', '/casa']]);
  expect(onDone.mock.calls).toEqual([[FOLDER_PICK_MS]]);
  // A raiz virou parada de trás: o caminho cresceu, e a lista continua na pasta aberta.
  expect(find(openLabel('casa'))).toBeTruthy();
  expect(find('fotos')).toBeTruthy();
});

it('"Abrir" entra na pasta sem escolher, e o quadrado do caminho volta até ela', async () => {
  await render();
  await tap(openLabel('projetos'));
  expect(onPick).not.toHaveBeenCalled();
  expect(find('hangar')).toBeTruthy();
  expect(find(useLabel('projetos'))).toBeTruthy();
  await tap(openLabel('casa'));
  expect(find('fotos')).toBeTruthy();
  expect(find(useLabel('casa'))).toBeTruthy();
});

it('"Usar" escolhe a pasta aberta e fecha na hora', async () => {
  await render();
  await tap(openLabel('projetos'));
  await tap(useLabel('projetos'));
  expect(onPick.mock.calls).toEqual([['/casa/projetos', '/casa']]);
  expect(onDone.mock.calls).toEqual([[0]]);
});

it('diz qual pasta tem Git, e na busca em qual pasta cada uma está', async () => {
  await render('/casa/projetos/hangar');
  expect(find('hangar')!.getAttribute('aria-description')).toBe(m.new_chat_folder_git());
  await type(m.native_create_search(), 'proj');
  expect(find('projetos')!.getAttribute('aria-description')).toBe(m.new_chat_folder_in({ pasta: 'casa' }));
  expect(find('projeto-velho')!.getAttribute('aria-description')).toBe(m.new_chat_folder_in({ pasta: 'docs' }));
  await tap('projeto-velho');
  expect(onPick.mock.calls).toEqual([['/docs/projeto-velho', '/docs']]);
});

it('tocar numa raiz sai da busca e abre a raiz, sem fechar', async () => {
  await render();
  await type(m.native_create_search(), 'proj');
  await tap('docs');
  expect(onPick.mock.calls).toEqual([['/docs', '/docs']]);
  expect(onDone).not.toHaveBeenCalled();
  expect(find(useLabel('docs'))).toBeTruthy();
  expect(find('projetos')).toBeUndefined();
});

it('"Digitar caminho" abre o campo, e o caminho digitado é escolhido sem raiz', async () => {
  await render();
  await tap(m.new_chat_folder_type());
  await type(m.native_create_path_aria(), '/outra/pasta');
  const use = [...el.querySelectorAll('button')].find((button) => button.textContent === m.native_create_use())!;
  await act(async () => use.click());
  expect(onPick.mock.calls).toEqual([['/outra/pasta', undefined]]);
  expect(onDone.mock.calls).toEqual([[0]]);
});

it('pasta que não abre diz o motivo, e a falha de rede deixa tentar de novo', async () => {
  calls.scan.mockRejectedValueOnce(new Error('fora do ar'));
  await render();
  expect(el.querySelector('[role="alert"]')!.textContent).toContain('fora do ar');
  await tap(m.native_retry());
  expect(el.querySelector('[role="alert"]')).toBeNull();
  expect(find('projetos')).toBeTruthy();
});

it('com o teclado aberto o palco cede o lugar e a busca fica', async () => {
  const hidden = (label: string) => {
    let at: HTMLElement | null = el.querySelector<HTMLElement>(`[aria-label="${label}"]`);
    expect(at, label).toBeTruthy();
    while (at && at.style.display !== 'none') at = at.parentElement;
    return at !== null;
  };
  await render();
  await tap(openLabel('projetos'));
  expect(hidden(openLabel('casa'))).toBe(false);
  calls.keyboard = true;
  await render();
  expect(hidden(openLabel('casa'))).toBe(true);
  expect(hidden(m.native_create_search())).toBe(false);
});
