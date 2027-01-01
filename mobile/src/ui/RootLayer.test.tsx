// @vitest-environment happy-dom
import { act, createElement, Fragment, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const back = vi.hoisted(() => ({ handlers: [] as (() => boolean)[] }));
vi.mock('react-native', async (original) => ({ ...await original<object>(), BackHandler: {
  addEventListener: (_name: string, handler: () => boolean) => {
    back.handlers.push(handler);
    return { remove: () => { back.handlers = back.handlers.filter((h) => h !== handler); } };
  },
} }));

import { RootLayer, RootLayerHost } from './RootLayer';

// O Android chama do último registrado para o primeiro, até um tratar.
const pressBack = () => act(async () => { [...back.handlers].reverse().some((h) => h()); });

it('the last layer opened stays on top, answers the back button first and keeps its place when redrawn', async () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  const closed: string[] = [];
  const draw = (viewer: string | null, full: string | null) => {
    const layer = (key: string, text: string | null): ReactNode =>
      text && createElement(RootLayer, { key, onClose: () => { closed.push(key); }, children: createElement('p', null, text) });
    return act(async () => root.render(createElement(Fragment, null, layer('viewer', viewer), layer('full', full), createElement(RootLayerHost))));
  };
  const shown = () => [...container.querySelectorAll('p')].map((p) => p.textContent);
  await draw('viewer', null);
  await draw('viewer', 'full');
  await draw('viewer 2', 'full');
  expect(shown()).toEqual(['viewer 2', 'full']);
  await pressBack();
  expect(closed).toEqual(['full']);
  await draw('viewer 2', null);
  await pressBack();
  expect(closed).toEqual(['full', 'viewer']);
  await draw(null, null);
  expect(shown()).toEqual([]);
  expect(back.handlers).toHaveLength(0);
  await act(async () => root.unmount());
});
