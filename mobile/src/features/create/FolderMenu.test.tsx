// @vitest-environment happy-dom
import { act, createElement, useEffect } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { FOLDER_PICK_MS } from './ChoiceStage';
import { SearchMatch } from './ChoiceParts';
import { CwdPicker } from './CwdPicker';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const calls = vi.hoisted(() => ({ roots: vi.fn(), scan: vi.fn(), keyboard: false }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {} }));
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
const onStay = vi.fn();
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
const resize = (height: number) => act(async () => {
  const menu = el.querySelector('[testid="folder-menu"]')!;
  const props = Object.entries(menu).find(([key]) => key.startsWith('__reactProps'))![1] as { onLayout: (event: unknown) => void };
  props.onLayout({ nativeEvent: { layout: { width: 340, height } } });
});
const hiddenNode = (node: HTMLElement) => {
  for (let at: HTMLElement | null = node; at; at = at.parentElement) if (at.style.display === 'none') return true;
  return false;
};
/** Os botões com este nome que estão à vista. */
const inSight = (label: string) => [...el.querySelectorAll('button')].filter((button) => button.getAttribute('aria-label') === label && !hiddenNode(button));
const openLabel = (nome: string) => m.native_create_open({ nome });
const useLabel = (nome: string) => m.native_create_use_named({ nome });
const render = (selected: string | null = null) => act(async () => root.render(createElement(CwdPicker, {
  server, onPick, onDone, onStay, selected, autoSelect: false, machine: { name: 'gyn', icon: 'Laptop' },
})));

beforeEach(() => {
  calls.keyboard = false;
  calls.roots.mockReset().mockResolvedValue([{ name: 'casa', path: '/casa' }, { name: 'docs', path: '/docs' }]);
  calls.scan.mockReset().mockImplementation(async (_server: unknown, _root: string, path: string) => ({ entries: folders[path] ?? [] }));
  onPick.mockReset();
  onDone.mockReset();
  onStay.mockReset();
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
  expect(inSight(openLabel('casa'))).toHaveLength(1);
});

it('sem o palco, um botão volta à pasta de cima sem trocar a escolhida', async () => {
  await render();
  await resize(450);
  expect(inSight(openLabel('casa'))).toHaveLength(0);
  await tap(openLabel('projetos'));
  expect(find('hangar')).toBeTruthy();
  onStay.mockClear();
  const [up, ...others] = inSight(openLabel('casa'));
  expect(others).toHaveLength(0);
  await act(async () => up.click());
  expect(find('fotos')).toBeTruthy();
  expect(onStay).toHaveBeenCalled();
  expect(onPick).not.toHaveBeenCalled();
  expect(inSight(openLabel('casa'))).toHaveLength(0);
  await tap(openLabel('projetos'));
  await resize(700);
  expect(inSight(openLabel('casa'))).toHaveLength(1);
});

it.each([
  ['abrir uma pasta', () => tap(openLabel('fotos'))],
  ['trocar de raiz', () => tap('docs')],
  ['buscar', () => type(m.native_create_search(), 'fo')],
] as const)('depois de escolher, %s desiste do fechamento marcado', async (_name, keepGoing) => {
  await render();
  await tap('projetos');
  expect(onStay).not.toHaveBeenCalled();
  await keepGoing();
  expect(onStay).toHaveBeenCalled();
  expect(onDone).toHaveBeenCalledOnce();
});

it('o destaque da busca não liga para acento', () => {
  act(() => root.render(createElement(SearchMatch, { label: 'feat/João-voz', search: 'joao' })));
  expect(el.textContent).toBe('feat/João-voz');
  expect(el.querySelector('span')!.textContent).toBe('João');
});

it('com pouca altura livre saem o palco e o título, e a lista, "Usar" e os atalhos continuam', async () => {
  const title = () => [...el.querySelectorAll<HTMLElement>('[role="header"]')].find((one) => one.textContent === m.new_chat_folder_title())!;
  await render();
  await resize(700);
  expect(hiddenNode(title())).toBe(false);
  for (const height of [450, 300]) {
    await resize(height);
    expect(hiddenNode(title())).toBe(true);
    for (const label of ['projetos', useLabel('casa'), m.arquivo_nova_pasta(), m.new_chat_folder_type()]) expect(hiddenNode(find(label)!), label).toBe(false);
  }
  await resize(700);
  expect(hiddenNode(title())).toBe(false);
});
