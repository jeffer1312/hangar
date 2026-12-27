// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('react-native-reanimated', async (original) => (await import('./motion.nativeSetup')).withMotion(await original<object>()));

import { moving } from './motion.nativeSetup';
import { useSharedValue } from 'react-native-reanimated';
import { DecideStage, TRIP_MS } from './Stage';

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

const stop = (id: string) => ({ id, name: id, icon: 'Monitor' as const, badge: null });
const cargo = [{ icon: 'Blocks' as const, from: 'mesa' }];
function Page({ busy }: { busy: boolean }) {
  return <DecideStage main={stop('casa')} others={[stop('mesa'), stop('sala')]} cargo={cargo} moving={busy} width={300} shrink={useSharedValue(1)} />;
}
/** Desenha, deixa passar `ms` e desenha de novo, para o estilo de agora chegar à página. */
async function show(busy: boolean, ms: number) {
  await act(async () => { root.render(<Page busy={busy} />); });
  await act(async () => { await vi.advanceTimersByTimeAsync(ms); });
  await act(async () => { root.render(<Page busy={busy} />); });
}
const halfway = () => [...container.querySelectorAll('div')].map((one) => Number(one.style.opacity || 1)).filter((opacity) => opacity > 0.01 && opacity < 0.99);

it('o ícone sai de onde está, repete a viagem enquanto envia e some quando termina', async () => {
  await show(false, 1_000);
  expect(halfway()).toEqual([]);
  await show(true, 50);
  expect(halfway()).not.toEqual([]);
  await show(true, TRIP_MS);
  await show(true, 50);
  expect(halfway()).not.toEqual([]);
  await show(false, 3_000);
  expect(halfway()).toEqual([]);
});
