// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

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

it('a barra do Desfazer corre o prazo inteiro também com movimento reduzido', async () => {
  const root = createRoot(document.createElement('div'));
  await act(async () => { root.render(createElement(UndoToast, { text: 'x', restartAt: 1, onUndo: () => {}, onDone: () => {} })); });
  const bar = timing.calls.find(([, config]) => (config as { duration?: number } | undefined)?.duration === UNDO_MS);
  expect(bar?.[1]).toMatchObject({ reduceMotion: ReduceMotion.Never });
  await act(async () => root.unmount());
});
