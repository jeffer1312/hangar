// @vitest-environment happy-dom
import { act, createElement, type ComponentProps, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { useModelFavorites } from '../../stores/modelFavorites';
import { useOpenCodePicker } from '../../stores/openCodePicker';
import { ModelPicker, pickerRow } from './ModelPicker';
import { modelItemKey } from './pills';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, getBoolean: () => undefined, set: () => {} }) }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));

const rows = [
  { agent: 'opencode', id: 'openai/luna', label: 'Luna', group: 'OpenAI', selected: true },
  { agent: 'opencode', id: 'router/luna', label: 'Luna', group: 'Router', free: true },
  { agent: 'codex', id: 'sol', label: 'Sol' },
];
const roots: Root[] = [];
async function mount(props: Partial<ComponentProps<typeof ModelPicker>> = {}) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  const onPick = vi.fn();
  const render = (next: Partial<ComponentProps<typeof ModelPicker>>) => act(async () => root.render(createElement(ModelPicker, {
    tabs: [{ id: 'favorites' }, { id: 'opencode' }, { id: 'codex' }], tab: 'opencode', onTab: vi.fn(), rows, onPick, ...props, ...next,
  })));
  await render({});
  return { container, onPick, render };
}
const labels = (container: HTMLElement, role: string) =>
  [...container.querySelectorAll(`[role="${role}"]`)].map((node) => node.getAttribute('aria-label') ?? node.textContent);
const action = (container: HTMLElement, label: string) => container.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!;

beforeEach(() => { useModelFavorites.setState({ ids: new Set() }); useOpenCodePicker.setState({ filter: 'all', recents: [] }); });
afterEach(async () => { await act(async () => roots.splice(0).forEach((root) => root.unmount())); });

it('separa o mesmo modelo por provedor, sem mostrar o id cru', async () => {
  const { container, onPick } = await mount();
  expect(labels(container, 'radio')).toEqual(['Luna, OpenAI', `Luna, Router, ${m.model_picker_free()}`]);
  expect(container.textContent).not.toContain('router/luna');
  await act(async () => action(container, `Luna, Router, ${m.model_picker_free()}`).click());
  expect(onPick).toHaveBeenCalledExactlyOnceWith(rows[1]);
});

it('a busca acha o modelo de outro agente e some com a barra de agentes', async () => {
  const { container, onPick } = await mount();
  await act(async () => {
    const field = action(container, m.model_picker_search()) as unknown as HTMLTextAreaElement;
    field.value = 'sol';
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(action(container, m.native_picker_favorites())).toBeNull();
  await act(async () => action(container, 'Sol, Codex').click());
  expect(onPick).toHaveBeenCalledExactlyOnceWith(rows[2]);
});

it('a estrela guarda o modelo e a aba de favoritos o mostra com o agente', async () => {
  const { container, render } = await mount({ tab: 'codex' });
  await act(async () => action(container, `${m.native_picker_favorite()}: Sol`).click());
  await render({ tab: 'favorites' });
  expect(labels(container, 'radio')).toEqual(['Sol, Codex']);
});

const offer = (provider: string, provider_name: string, more: object = {}) => ({ provider, provider_name, same: 'luna', family: 'Luna', released: 1, price: [4, 20] as [number, number], ...more });
const offers = [
  { agent: 'opencode', id: 'venice/luna', label: 'Luna', group: 'Venice AI', offer: offer('venice', 'Venice AI') },
  { agent: 'opencode', id: 'opencode-go/luna', label: 'Luna', group: 'OpenCode Go', offer: offer('opencode-go', 'OpenCode Go') },
  { agent: 'opencode', id: 'venice/arlen', label: 'Arlen', group: 'Venice AI', offer: offer('venice', 'Venice AI', { same: 'arlen', family: 'Arlen' }) },
  { agent: 'codex', id: 'sol', label: 'Sol' },
];

it('o modelo de dois provedores aparece uma vez, sai pelo plano e troca no "Usar por"', async () => {
  const { container, onPick, render } = await mount({ rows: offers, footer: 'pe' });
  const luna = `Luna, OpenCode Go, ${m.model_picker_go_plan()}`;
  expect(labels(container, 'radio')).toEqual(expect.arrayContaining([luna]));
  expect(labels(container, 'radio')).toHaveLength(2);
  await act(async () => action(container, luna).click());
  expect(onPick).toHaveBeenLastCalledWith(offers[1]);
  await render({ selectedKey: 'opencode-go/luna' });
  await act(async () => action(container, 'Venice AI, US$ 4 / 20').click());
  expect(onPick).toHaveBeenLastCalledWith(offers[0]);
});

it('o filtro de um provedor esconde os outros, também na busca', async () => {
  const { container } = await mount({ rows: offers });
  await act(async () => action(container, 'Go, 1').click());
  expect(labels(container, 'radio')).toHaveLength(1);
  await act(async () => {
    const field = action(container, m.model_picker_search()) as unknown as HTMLTextAreaElement;
    field.value = 'arlen';
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(labels(container, 'radio')).toEqual([]);
  await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.model_picker_search_all({ n: 1 }))!.click());
  expect(labels(container, 'radio')).toEqual(['Arlen, Venice AI, US$ 4 / 20']);
});

it('com filtro, a busca conta o que só outro agente tem, e o agente da conversa vem antes', async () => {
  useOpenCodePicker.setState({ filter: 'opencode-go' });
  const search = (container: HTMLElement, value: string) => act(async () => {
    const field = action(container, m.model_picker_search()) as unknown as HTMLTextAreaElement;
    field.value = value;
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  const { container } = await mount({ rows: offers });
  await search(container, 'sol');
  expect(container.textContent).toContain(m.model_picker_search_all({ n: 1 }));
  const codex = await mount({ rows: [{ ...offers[3], label: 'Luna do Codex', selected: true }, ...offers.slice(0, 3)], tab: 'codex' });
  await search(codex.container, 'luna');
  expect(labels(codex.container, 'radio')).toEqual(['Luna do Codex, Codex', `Luna, OpenCode Go, ${m.model_picker_go_plan()}`]);
});

it('leitura que falhou mostra a causa e tenta de novo', async () => {
  const onRetry = vi.fn();
  const { container } = await mount({ rows: [], error: 'catalog-offline', onRetry });
  expect(container.textContent).toContain('catalog-offline');
  await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.native_ctl_retry())!.click());
  expect(onRetry).toHaveBeenCalledOnce();
  await act(async () => {
    const field = action(container, m.model_picker_search()) as unknown as HTMLTextAreaElement;
    field.value = 'sol';
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(container.textContent).toContain('catalog-offline');
});

it('falha dos outros agentes aparece nos favoritos sem esconder os que vieram', async () => {
  useModelFavorites.setState({ ids: new Set(['codex:sol']) });
  const onRetryOthers = vi.fn();
  const { container, render } = await mount({ tab: 'favorites', othersError: 'others-offline', onRetryOthers });
  expect(labels(container, 'radio')).toEqual(['Sol, Codex']);
  expect(container.textContent).toContain('others-offline');
  await act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === m.native_ctl_retry())!.click());
  expect(onRetryOthers).toHaveBeenCalledOnce();
  await render({ tab: 'opencode' });
  expect(container.textContent).not.toContain('others-offline');
});

it.each([
  { key: 'id', items: [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }] },
  { key: 'hint', items: [{ label: 'Modelo', hint: 'x/a' }, { label: 'Modelo', hint: 'y/b' }] },
  { key: 'label', items: [{ label: 'A' }, { label: 'B' }] },
  { key: 'empty-id', items: [{ id: '', label: 'padrao' }, { id: 'b', label: 'B' }] },
])('clique na mesma linha após reordenar escolhe o modelo original por $key', async ({ items }) => {
  const own = items.map((item) => pickerRow('pi', item));
  const { container, onPick, render } = await mount({ tab: 'pi', rows: own });
  const first = container.querySelector<HTMLButtonElement>('[role="radio"]')!;
  const label = first.getAttribute('aria-label');
  await render({ rows: [own[1], own[0]] });
  await act(async () => [...container.querySelectorAll<HTMLButtonElement>('[role="radio"]')].find((row) => row.getAttribute('aria-label') === label)!.click());
  expect(onPick.mock.calls[0][0].id).toBe(modelItemKey(items[0]));
});
