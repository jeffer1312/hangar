// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, vi } from 'vitest';
import { healthOf } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { HealthIconAnimation, memoryAt, sample } from './HealthIconAnimation';

vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: vi.fn() }) }));
// Os painéis de custos puxam stores com módulo nativo; aqui basta o título e o conteúdo.
vi.mock('../usage/CostsVisuals', () => ({
  Panel: ({ title, children }: { title: string; children: ReactNode }) => createElement('section', null, createElement('h3', null, title), children),
  GrowFill: () => null,
  Segmented: () => null,
}));
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 560);
vi.mock('../usage/ReportUI', () => ({ useChartColors: () => ['#1', '#2', '#3', '#4', '#5', '#6', '#7'], Composition: () => null }));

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
