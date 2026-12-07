// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, vi } from 'vitest';
import { railItems, remoteBad } from '../status/machines';
import { MachineRailAnimation, remoteAt, samples } from './MachineRailAnimation';

vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
// O retrato de amostra vem da animação `saude-do-hangar`, que puxa os blocos da tela de Status.
vi.mock('expo-router', () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock('../usage/ReportUI', () => ({ useChartColors: () => ['#1', '#2', '#3', '#4', '#5', '#6', '#7'], Composition: () => null }));
vi.mock('../usage/CostsVisuals', () => ({
  Panel: ({ title, children }: { title: string; children: ReactNode }) => createElement('section', null, createElement('h3', null, title), children),
  GrowFill: () => null,
}));
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 420);

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('saude-outras-maquinas', () => {
  it('três máquinas no trilho; só o notebook tem o problema sério', () => {
    const { local, peers } = samples();
    const items = railItems(local, peers)!;
    expect(items.map((it) => [it.label, it.bad])).toEqual([['este-pc', 0], ['notebook', 1], ['vm-delphi', 0]]);
    expect(remoteBad(items)).toBe(1);
    expect([0.5, 2.2, 3, 5.5].map(remoteAt)).toEqual([false, false, true, false]);
  });

  // O mock padrão do reanimated responde movimento reduzido: o quadro parado é o do notebook escolhido.
  it('parado no notebook, com a memória quase no fim', () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    act(() => root.render(createElement(MachineRailAnimation, { width: 340 })));
    try {
      expect(container.textContent).toContain('notebook');
      expect(container.textContent).toContain('chrome');
    } finally {
      act(() => root.unmount());
    }
  });
});
