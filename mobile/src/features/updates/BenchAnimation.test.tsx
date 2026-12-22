// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

const { BenchAnimation, doneAt } = await import('./BenchAnimation');

it('movimento reduzido mostra a rodada no meio e a linha do veredito juntas', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(BenchAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.native_bench_run_now());
    expect(text).toContain(m.bench_mobile_progress({ feitas: '9', total: '12', tempo: '' }).trim());
    expect(text).toContain(m.bench_mobile_last_run());
    expect(text).toContain(m.bench_mobile_line_tie());
    expect(text).toContain(m.bench_mobile_line_scores({ a: m.news_bench_agent_a(), nota_a: '82%', b: m.news_bench_agent_b(), nota_b: '79%' }));
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro conta a rodada até o fim e depois mostra o veredito', () => {
  expect(doneAt(0)).toBe(3);
  expect(doneAt(0.7)).toBe(5);
  expect(doneAt(2.6)).toBe(12);
  expect(doneAt(3.1)).toBeNull();
});
