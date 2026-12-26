// @vitest-environment happy-dom
import { act, createElement, useEffect } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({
  frame: null as ((frame: { timestamp: number }) => void) | null,
  values: [] as { value: unknown }[],
}));
vi.mock('react-native', async (original) => {
  const rn = await original<typeof import('react-native')>();
  return { ...rn, View: ({ onLayout, ...props }: React.ComponentProps<typeof rn.View>) => {
    useEffect(() => { onLayout?.({ nativeEvent: { layout: { width: 100 } } } as never); }, []);
    return createElement(rn.View, props);
  } };
});
vi.mock('react-native-reanimated', async (original) => {
  const reanimated = await original<typeof import('react-native-reanimated')>();
  return { ...reanimated,
    useSharedValue: (initial: unknown) => {
      const value = reanimated.useSharedValue(initial);
      if (!h.values.includes(value)) h.values.push(value);
      return value;
    },
    useFrameCallback: (callback: typeof h.frame) => { h.frame = callback; },
  };
});
vi.mock('@react-native-menu/menu', async () => (await import('../tests/nativeFakes')).menuModule);
vi.mock('./Icon', () => ({ Icon: () => null }));
import { RecordingWave } from './RecordingWave';
import { menuIn } from '../tests/nativeFakes';
import * as m from '@hangar/core/src/paraglide/messages';

const roots: ReturnType<typeof createRoot>[] = [];
afterEach(() => {
  act(() => { roots.splice(0).forEach((root) => root.unmount()); });
  vi.useRealTimers(); h.values = []; h.frame = null;
});

it('a onda avança com nível constante sem depender de um render React', async () => {
  const root = createRoot(document.createElement('div')); roots.push(root);
  await act(async () => { root.render(createElement(RecordingWave, { rms: { value: 0.5 } as never })); });
  const levels = h.values.find((value) => Array.isArray(value.value))!;
  h.frame!({ timestamp: 55 }); h.frame!({ timestamp: 110 }); h.frame!({ timestamp: 165 });
  expect(levels.value).toEqual([0.5, 0.5, 0.5]);
  for (let timestamp = 220; timestamp <= 2200; timestamp += 55) h.frame!({ timestamp });
  expect(levels.value).toHaveLength(20);
});

it('mostra texto legível, tempo e Cancelar com área de toque de 44 pontos', async () => {
  vi.useFakeTimers();
  const container = document.createElement('div');
  const root = createRoot(container); roots.push(root);
  const onCancel = vi.fn();
  await act(async () => { root.render(createElement(RecordingWave, { rms: { value: 0 } as never, onCancel })); });
  await act(async () => { vi.advanceTimersByTime(2000); });
  expect(container.textContent).toContain('0:02');
  const label = [...container.querySelectorAll('span')].find((node) => node.textContent === m.dictation_recording())!;
  expect(Number.parseFloat(label.style.fontSize)).toBeGreaterThanOrEqual(15);
  const cancel = container.querySelector('button')!;
  expect(Number.parseFloat(cancel.style.minHeight)).toBeGreaterThanOrEqual(44);
  expect(Number.parseFloat(cancel.style.minWidth)).toBeGreaterThanOrEqual(44);
  act(() => cancel.click());
  expect(onCancel).toHaveBeenCalledTimes(1);
});

async function withLimit(elapsedMs: number, minutes: number, lastMinute = false) {
  vi.useFakeTimers();
  const container = document.createElement('div');
  const root = createRoot(container); roots.push(root);
  const change = vi.fn();
  const limit = { startedAt: Date.now() - elapsedMs, ceilingMs: minutes * 60_000, lastMinute, change };
  await act(async () => { root.render(createElement(RecordingWave, { rms: { value: 0 } as never, limit })); });
  await act(async () => { vi.advanceTimersByTime(1000); });
  const more = [...container.querySelectorAll('button')].find((node) => node.textContent?.startsWith('+'));
  return { container, change, more, menu: menuIn(container, m.native_voice_dictation_max())! };
}

it('mostra o decorrido e o máximo, que abre o menu para trocar o limite', async () => {
  const { container, change, more, menu } = await withLimit(66_000, 10);
  expect(container.textContent).toContain('1:07/ 10:00');
  expect(menu.ids).toEqual(['5', '10', '15', '20', '30']);
  expect(menu.current).toBe('10');
  act(() => menu.pick('10'));
  expect(change).not.toHaveBeenCalled();
  act(() => menu.pick('15'));
  expect(change).toHaveBeenCalledExactlyOnceWith(15);
  expect(more).toBeUndefined();
});

it('o menu não oferece o tempo que a gravação já passou', async () => {
  const { menu } = await withLimit(359_000, 15);
  expect(menu.ids).toEqual(['10', '15', '20', '30']);
});

it('no último minuto diz quanto falta e oferece mais 5 minutos', async () => {
  const { container, change, more } = await withLimit(551_000, 10, true);
  expect(container.textContent).toContain(m.dictation_time_left({ time: '0:48' }));
  act(() => more!.click());
  expect(change).toHaveBeenCalledExactlyOnceWith(15);
});

it.each([[27, 30], [30, null]])('limite de %s min: o botão vai até %s', async (minutes, next) => {
  const { change, more } = await withLimit(minutes * 60_000 - 30_000, minutes, true);
  if (next === null) return expect(more).toBeUndefined();
  act(() => more!.click());
  expect(change).toHaveBeenCalledExactlyOnceWith(next);
});
