// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it } from 'vitest';
import { healthOf } from '@hangar/core';
import * as m from '../../paraglide/messages';
import { HealthIconAnimation, memoryAt, sample } from './HealthIconAnimation';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('saude-do-hangar', () => {
  it('a memória sobe até o problema sério e o aviso leve não acende o número', () => {
    expect([0.5, 2.5, 3.5, 6.9].map(memoryAt)).toEqual([58, 76, 89, 95]);
    expect(healthOf(sample(58))).toEqual({ bad: 0, warn: 0, glow: 'ok' });
    expect(healthOf(sample(89))).toEqual({ bad: 0, warn: 1, glow: 'warn' });
    expect(healthOf(sample(95))).toEqual({ bad: 1, warn: 0, glow: 'bad' });
  });

  // O mock padrão do reanimated responde movimento reduzido: o quadro parado é o do problema sério.
  it('para no problema sério, com o programa de fora e o Hangar em si', () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    act(() => root.render(createElement(HealthIconAnimation, { width: 340 })));
    try {
      expect(container.textContent).toContain('chrome');
      expect(container.textContent).toContain(m.status_parts_title());
    } finally {
      act(() => root.unmount());
    }
  });
});
