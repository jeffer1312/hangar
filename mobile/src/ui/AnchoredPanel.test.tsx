// @vitest-environment happy-dom
import { act, createElement, useEffect, useRef, type ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { createRoot } from 'react-dom/client';
import { Keyboard, type View, type ViewProps } from 'react-native';
import { AnchoredPanel, panelRoom } from './AnchoredPanel';

const keyboard = vi.hoisted(() => ({ value: 0 }));
vi.mock('react-native-keyboard-controller', () => ({ useReanimatedKeyboardAnimation: () => ({ height: keyboard }) }));
vi.mock('react-native', async (importOriginal) => {
  const native = await importOriginal<typeof import('react-native')>();
  return {
    ...native,
    View: ({ onLayout, ...props }: ViewProps) => {
      const layout = useRef(onLayout);
      useEffect(() => {
        layout.current?.({
          nativeEvent: { layout: { x: 0, y: 0, width: 390, height: 844 } },
        } as Parameters<NonNullable<ViewProps['onLayout']>>[0]);
      }, []);
      return createElement(native.View, props);
    },
  };
});
vi.mock('./Glass', () => ({
  Glass: ({ children }: { children: ReactNode }) => createElement('div', { role: 'dialog' }, children),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('abre abaixo do gatilho no topo e limita a altura pelo teclado', () => {
  const anchor = {
    measureInWindow: (cb: (x: number, y: number, width: number, height: number) => void) => cb(10, 72, 370, 48),
  } as unknown as View;
  const el = document.createElement('div');
  const root = createRoot(el);
  const props = {
    open: true, anchor, placement: 'below' as const, onClose: () => {},
    label: 'máquinas', closeLabel: 'fechar', children: 'conteúdo',
  };
  keyboard.value = -560;
  try {
    act(() => root.render(createElement(AnchoredPanel, props)));

    const panel = el.querySelector('[role="dialog"]')?.parentElement;
    expect(panel?.style.top).toBe('128px');
    expect(panel?.style.bottom).toBe('auto');
    expect(panel?.style.maxHeight).toBe('148px');
  } finally {
    act(() => root.unmount());
    keyboard.value = 0;
  }
});

it('mede o gatilho de novo quando o teclado fecha, e para de ouvir ao fechar o painel', () => {
  const listeners: Record<string, () => void> = {};
  const removed: string[] = [];
  vi.spyOn(Keyboard, 'addListener').mockImplementation(((event: string, cb: () => void) => {
    listeners[event] = cb;
    return { remove: () => removed.push(event) };
  }) as unknown as typeof Keyboard.addListener);
  // Teclado aberto: o chip está lá em cima; fechado, desce.
  const positions = [300, 700];
  const measureInWindow = vi.fn((cb: (x: number, y: number, w: number, h: number) => void) => cb(10, positions.shift() ?? 700, 80, 30));
  const anchor = { measureInWindow } as unknown as View;
  const el = document.createElement('div');
  const root = createRoot(el);
  const panel = (open: boolean) => createElement(AnchoredPanel, { open, anchor, onClose: () => {}, label: 'l', closeLabel: 'c', children: 'conteúdo' });

  act(() => root.render(panel(true)));
  expect(measureInWindow).toHaveBeenCalledTimes(1);
  act(() => listeners.keyboardDidHide());
  expect(measureInWindow).toHaveBeenCalledTimes(2);

  act(() => root.render(panel(false)));
  expect(removed).toEqual(expect.arrayContaining(['keyboardDidHide', 'keyboardDidShow']));
  act(() => root.unmount());
});

it('o espaço de cada lado desconta as áreas seguras e o teclado', () => {
  const at = { y: 300, height: 48, screen: 844, top: 59, bottom: 34 };
  expect(panelRoom({ ...at, keyboard: 0 })).toEqual({ above: 225, below: 446 });
  // O teclado toma o lugar da área segura de baixo, não soma com ela.
  expect(panelRoom({ ...at, keyboard: 336 })).toEqual({ above: 225, below: 144 });
  // Gatilho coberto pelo teclado: o painel sobe até a borda dele.
  expect(panelRoom({ ...at, y: 700, keyboard: 336 })).toEqual({ above: 433, below: -256 });
});

it('o painel do lado mais folgado troca de lado quando o teclado toma o espaço dele', () => {
  const anchor = { measureInWindow: (cb: (x: number, y: number, width: number, height: number) => void) => cb(10, 300, 370, 48) } as unknown as View;
  const el = document.createElement('div');
  const root = createRoot(el);
  const draw = (height: number) => {
    keyboard.value = -height;
    act(() => root.render(createElement(AnchoredPanel, {
      open: true, anchor, placement: 'roomier' as const, onClose: () => {}, label: 'pasta', closeLabel: 'fechar', maxHeightRatio: 1, children: 'conteúdo',
    })));
    const { top, bottom, maxHeight } = el.querySelector<HTMLElement>('[role="dialog"]')!.parentElement!.style;
    return { top, bottom, maxHeight };
  };
  try {
    expect(draw(0)).toEqual({ top: '356px', bottom: 'auto', maxHeight: '480px' });
    expect(draw(336)).toEqual({ top: 'auto', bottom: '552px', maxHeight: '284px' });
    expect(draw(0)).toEqual({ top: '356px', bottom: 'auto', maxHeight: '480px' });
  } finally {
    act(() => root.unmount());
    keyboard.value = 0;
  }
});
