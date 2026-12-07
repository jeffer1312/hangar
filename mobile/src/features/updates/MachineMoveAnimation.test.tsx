// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('../sessions/SessionRow', () => ({ SessionRow: () => null }));

const { MachineMoveAnimation, frameAt } = await import('./MachineMoveAnimation');

it('movimento reduzido para na janela com o que vai junto e o que some', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(MachineMoveAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.news_rows_sample_machine());
    expect(text).toContain(m.machine_move_status_offline());
    expect(text).toContain(m.machine_move_goes());
    expect(text).toContain(m.machine_move_deleted({ files: '.env, dados-locais.sqlite' }));
    expect(text).toContain(m.machine_move_go());
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro confere as máquinas, aperta Continuar lá e a linha passa pelas fases até a outra máquina', () => {
  expect(frameAt(0.3)).toEqual({ sheet: true, ready: false, pressing: false, phase: null });
  expect(frameAt(1.5)).toMatchObject({ sheet: true, ready: true, pressing: false });
  expect(frameAt(3.6)).toMatchObject({ sheet: true, pressing: true });
  expect([4.4, 5.2, 6.0, 7.0].map((t) => frameAt(t).phase)).toEqual(['waiting_idle', 'sent', 'opening', 'complete']);
  expect(frameAt(4.4).sheet).toBe(false);
});
