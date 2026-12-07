// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { composeLettered } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown }: { markdown: string }) => createElement('article', null, markdown) }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({}) }));
vi.mock('../../chat/ComposerField', () => ({ ComposerBox: ({ children }: { children: React.ReactNode }) => createElement('section', null, children) }));

const { LetteredAnswersAnimation, picksAt } = await import('./LetteredAnswersAnimation');

it('movimento reduzido para nas duas letras marcadas, cada linha sob a sua pergunta, a resposta na caixa e o Enviar', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(LetteredAnswersAnimation, { width: 340 })));
  try {
    const questions = [...container.querySelectorAll('article')].map((a) => a.textContent ?? '');
    // Duas perguntas, a resposta inteira repartida entre elas.
    expect(questions).toHaveLength(2);
    expect(questions.join('\n\n')).toBe(m.native_news_lettered_sample());
    const buttons = [...container.querySelectorAll('button')];
    expect(buttons).toHaveLength(5);
    expect(buttons[4].textContent).toBe(m.mobile_lettered_send());
    expect(container.querySelector('section')?.textContent).toBe('1A 2B');
    expect(container.textContent).not.toContain(m.composer_mensagem_para({ nome: 'Claude' }));
  } finally {
    act(() => root.unmount());
  }
});

it('cada toque do roteiro acrescenta a sua letra, e o ciclo termina com a caixa vazia', () => {
  expect([0.5, 2, 4, 6.5].map((t) => composeLettered(picksAt(t)))).toEqual(['', '1A', '1A 2B', '']);
});
