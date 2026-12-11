/** @vitest-environment happy-dom */
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import React, { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import * as m from '@hangar/core/src/paraglide/messages';
vi.mock('../../stores/aparencia', () => ({
  useAparencia: (select: (s: { destaquePergunta: string }) => unknown) => select({ destaquePergunta: 'accent' }),
}));

import { AskReopenPill } from './AskReopenPill';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let container: HTMLDivElement;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

test('a pílula mostra em que pergunta a pessoa parou e reabre a folha ao toque', async () => {
  const onPress = vi.fn();
  await act(async () => root.render(React.createElement(AskReopenPill, { total: 2, step: 1, onPress })));
  const pill = container.querySelector<HTMLButtonElement>(`[aria-label="${m.ask_pilula_reabrir()}"]`);
  expect(pill).not.toBeNull();
  expect(pill!.textContent).toContain(m.ask_pilula_pergunta());
  expect(pill!.textContent).toContain('2/2');
  await act(async () => pill!.click());
  expect(onPress).toHaveBeenCalledOnce();
});

test('pergunta única não mostra contador', async () => {
  await act(async () => root.render(React.createElement(AskReopenPill, { total: 1, step: 0, onPress: vi.fn() })));
  expect(container.textContent).not.toContain('1/1');
});
