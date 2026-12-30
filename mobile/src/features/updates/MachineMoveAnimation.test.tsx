// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));

import { MachineMoveAnimation, frameAt } from './MachineMoveAnimation';
import { animationFor } from './animations';

it('movimento reduzido para no grupo escolhido, antes de ir', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(MachineMoveAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    for (const part of [m.news_rows_sample_machine(), m.news_rename_sample_name(), m.news_tags_sample_session(), m.news_tags_sample_session_other(), m.machine_move_here()]) expect(text).toContain(part);
    expect([...container.querySelectorAll('[role="checkbox"]')].map((card) => card.getAttribute('aria-checked'))).toEqual(['true', 'true', 'true']);
    expect(text).not.toContain(m.machine_move_step_queued());
  } finally {
    act(() => root.unmount());
  }
});

it('as sessões saem uma de cada vez e todas chegam antes do fim', () => {
  expect(frameAt(1)).toMatchObject({ group: false, going: false });
  expect(frameAt(2.5)).toMatchObject({ group: true, going: false });
  expect(frameAt(4.2).steps.map((step) => step.kind)).toEqual(['sending', 'queued', 'queued']);
  expect(frameAt(5.4).steps.map((step) => step.kind)).toEqual(['done', 'sending', 'queued']);
  expect(frameAt(8)).toMatchObject({ done: true, steps: [{ kind: 'done' }, { kind: 'done' }, { kind: 'done' }] });
});

it('os dois nomes de novidade abrem esta animação', () => {
  for (const name of ['levar-o-grupo', 'continuar-em-outra-maquina']) expect(animationFor(name)).toBe(MachineMoveAnimation);
});
