// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import type { GestureResponderEvent, ViewProps } from 'react-native';
import { expect, it, vi } from 'vitest';
import { SelectionPressable } from './SelectionPressable.android';

type Click = { target: number; currentTarget: number; nativeEvent: { pointerType?: string } };
const native = vi.hoisted(() => ({ view: {} as ViewProps & { onClick?: (event: Click) => void } }));
vi.mock('react-native', async (original) => {
  const rn = await original<typeof import('react-native')>();
  return { ...rn, View: (props: ViewProps) => { native.view = props; return null; } };
});

function touch(pageX: number, timestamp: number) {
  return { nativeEvent: { pageX, pageY: 10, timestamp, touches: [{}] } } as GestureResponderEvent;
}

it('Android deixa o texto receber o gesto e só responde ao toque curto', async () => {
  const root = createRoot(document.createElement('div'));
  const pick = vi.fn();
  try {
    await act(async () => root.render(createElement(SelectionPressable, { onPress: pick })));
    const view = native.view;
    expect(view.onStartShouldSetResponder).toBeUndefined();
    view.onTouchStart?.(touch(10, 0));
    view.onTouchEnd?.(touch(10, 900));
    view.onTouchStart?.(touch(10, 1000));
    view.onTouchMove?.(touch(70, 1050));
    view.onTouchEnd?.(touch(10, 1100));
    view.onTouchStart?.(touch(10, 2000));
    view.onTouchCancel?.(touch(10, 2050));
    view.onTouchEnd?.(touch(10, 2100));
    expect(pick).not.toHaveBeenCalled();
    view.onTouchStart?.(touch(10, 3000));
    view.onTouchEnd?.(touch(10, 3100));
    view.onClick?.({ target: 1, currentTarget: 1, nativeEvent: { pointerType: 'touch' } });
    view.onClick?.({ target: 2, currentTarget: 1, nativeEvent: {} });
    expect(pick).toHaveBeenCalledTimes(1);
    view.onClick?.({ target: 1, currentTarget: 1, nativeEvent: {} });
    expect(pick).toHaveBeenCalledTimes(2);
  } finally { await act(async () => root.unmount()); }
});
