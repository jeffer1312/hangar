// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('../../stores/aparencia', () => ({
  useAparencia: (select: (s: { destaquePergunta: string }) => unknown) => select({ destaquePergunta: 'accent' }),
}));

const { PendingQuestionPillAnimation, sheetOpenAt } = await import('./PendingQuestionPillAnimation');

it('movimento reduzido para na conversa à vista, com a pílula da pergunta no canto', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(PendingQuestionPillAnimation, { width: 340 })));
  try {
    expect(container.textContent).toContain(m.news_ask_pill_contexto());
    expect(container.textContent).toContain(`${m.ask_pilula_pergunta()}2/2`);
    expect(container.textContent).not.toContain(m.news_ask_pill_opcao_sim());
  } finally {
    act(() => root.unmount());
  }
});

it('a folha fecha para a leitura e volta depois do toque na pílula', () => {
  expect([0.5, 3, 6].map(sheetOpenAt)).toEqual([true, false, true]);
});
