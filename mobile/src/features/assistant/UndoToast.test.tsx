// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const timing = vi.hoisted(() => ({ calls: [] as unknown[][] }));
vi.mock('react-native-reanimated', async (importOriginal) => {
  const real = await importOriginal<Record<string, unknown>>();
  return { ...real, withTiming: (...args: unknown[]) => { timing.calls.push(args); return args[0]; } };
});

vi.mock('expo-blur', async () => { const { View } = await import('react-native'); return { BlurTargetView: View, BlurView: View }; });
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('expo-linear-gradient', async () => ({ LinearGradient: (await import('react-native')).View }));

import { ReduceMotion } from 'react-native-reanimated';
import { UNDO_MS, UndoToast } from './UndoToast';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeEach(() => { vi.useFakeTimers(); timing.calls.length = 0; });
afterEach(() => { vi.useRealTimers(); });

const barFor = async (restartAt: number, duration: number) => {
  const root = createRoot(document.createElement('div'));
  await act(async () => { root.render(createElement(UndoToast, { text: 'x', restartAt, onUndo: () => {}, onDone: () => {} })); });
  const bar = timing.calls.find(([, config]) => (config as { duration?: number } | undefined)?.duration === duration);
  await act(async () => root.unmount());
  return bar?.[1];
};

it('a barra do Desfazer corre o prazo inteiro também com movimento reduzido', async () => {
  expect(await barFor(Date.now(), UNDO_MS)).toMatchObject({ reduceMotion: ReduceMotion.Never });
});

it('o aviso que reaparece noutro lugar corre só o que falta do prazo', async () => {
  expect(await barFor(Date.now() - 3000, UNDO_MS - 3000)).toMatchObject({ reduceMotion: ReduceMotion.Never });
});
