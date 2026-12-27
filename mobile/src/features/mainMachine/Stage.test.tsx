// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('react-native-reanimated', async (original) => (await import('./motion.nativeSetup')).withMotion(await original<object>()));

import { moving } from './motion.nativeSetup';
import { MiniStage, useClock, type MiniState } from './Stage';

let root: Root;
let container: HTMLDivElement;
beforeEach(() => {
  vi.useFakeTimers();
  moving.on = true;
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => root.unmount());
  moving.on = false;
  vi.useRealTimers();
});

const stops = [{ id: 'mesa', name: 'mesa', icon: 'Monitor' as const, main: false }, { id: 'casa', name: 'casa', icon: 'Monitor' as const, main: true }];
function Page({ state }: { state: MiniState }) {
  return <MiniStage stops={stops} icons={['Blocks']} state={state} width={300} clock={useClock(false)} />;
}
/** Desenha, deixa passar `ms` e desenha de novo, para o estilo de agora chegar à página. */
async function show(state: MiniState, ms: number) {
  await act(async () => { root.render(<Page state={state} />); });
  await act(async () => { await vi.advanceTimersByTimeAsync(ms); });
  await act(async () => { root.render(<Page state={state} />); });
}
const halfway = () => [...container.querySelectorAll('div')].map((one) => Number(one.style.opacity || 1)).filter((opacity) => opacity > 0.01 && opacity < 0.99);

it('o clarão de quem recebe termina, mesmo com o envio saindo da tela no meio dele', async () => {
  await show('idle', 1_000);
  expect(halfway()).toEqual([]);
  await show('sending', 1_100);
  expect(halfway()).not.toEqual([]);
  await show('done', 3_000);
  expect(halfway()).toEqual([]);
});
