// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
type Native = { onSlidingStart: () => void; onValueChange: (v: number) => void; onSlidingComplete: (v: number) => void };
const native = vi.hoisted(() => ({ props: null as unknown }));
vi.mock('@react-native-community/slider', () => ({ default: (props: unknown) => { native.props = props; return null; } }));

import { Slider } from './Slider';

it('o passo do leitor de tela já é a escolha; o do arrasto só vale ao soltar', async () => {
  const onChange = vi.fn();
  const onMove = vi.fn();
  const root = createRoot(document.createElement('div'));
  await act(async () => root.render(createElement(Slider, { valor: 550, min: 100, max: 1000, step: 50, label: 'limite', onChange, onMove })));
  const props = native.props as Native;
  props.onValueChange(600);
  expect(onChange.mock.calls).toEqual([[600]]);
  props.onSlidingStart();
  props.onValueChange(650);
  expect(onChange.mock.calls).toEqual([[600]]);
  props.onSlidingComplete(700);
  expect(onChange.mock.calls).toEqual([[600], [700]]);
  expect(onMove.mock.calls).toEqual([[600], [650]]);
  act(() => root.unmount());
});
