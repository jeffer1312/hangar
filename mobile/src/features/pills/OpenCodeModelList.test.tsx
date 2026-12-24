// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { useOpenCodeFavorites } from '../../stores/openCodeFavorites';
import { OpenCodeModelList } from './OpenCodeModelList';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, getBoolean: () => undefined, set: () => {} }) }));

const items = [
  { id: '', label: 'padrao', selected: true },
  { id: 'opencode/big-pickle', label: 'Big Pickle', provider: 'OpenCode', free: true },
  { id: 'kimi/k3', label: 'Kimi K3', provider: 'Kimi' },
];
const roots: Root[] = [];
async function mount(onPick = vi.fn()) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  await act(async () => root.render(createElement(OpenCodeModelList, { items, onPick, style: {} })));
  return { container, onPick };
}
const labels = (container: HTMLElement, role: string) =>
  [...container.querySelectorAll(`[role="${role}"]`)].map((node) => node.getAttribute('aria-label') ?? node.textContent);
const star = (container: HTMLElement, action: string) => container.querySelector<HTMLButtonElement>(`[aria-label="${action}: Kimi K3"]`)!;

beforeEach(() => useOpenCodeFavorites.setState({ ids: new Set() }));
afterEach(async () => { await act(async () => roots.splice(0).forEach((root) => root.unmount())); });

it('mostra o provedor como título e escolhe pelo id do modelo', async () => {
  const { container, onPick } = await mount();
  expect(labels(container, 'header')).toEqual(['OpenCode', 'Kimi']);
  expect(labels(container, 'radio')).toEqual(['padrao', `Big Pickle, OpenCode, ${m.model_picker_free()}`, 'Kimi K3, Kimi']);
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Kimi K3, Kimi"]')!.click());
  expect(onPick).toHaveBeenCalledExactlyOnceWith('kimi/k3');
});

it('a estrela põe e tira o modelo dos favoritos, sem escolher', async () => {
  const { container, onPick } = await mount();
  await act(async () => star(container, m.native_picker_favorite()).click());
  expect(labels(container, 'header')).toEqual([m.native_picker_favorites(), 'OpenCode', 'Kimi']);
  await act(async () => star(container, m.native_picker_unfavorite()).click());
  expect(labels(container, 'header')).toEqual(['OpenCode', 'Kimi']);
  expect(onPick).not.toHaveBeenCalled();
});

it('a busca filtra pelo provedor', async () => {
  const { container } = await mount();
  const field = container.querySelector('textarea')!;
  await act(async () => { field.value = 'kimi'; field.dispatchEvent(new Event('input', { bubbles: true })); });
  expect(labels(container, 'radio')).toEqual(['Kimi K3, Kimi']);
});
