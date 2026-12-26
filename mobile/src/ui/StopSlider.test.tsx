// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { compactStops } from '../features/compactLimit/CompactLimit';
import { stopStrength, StopSlider } from './StopSlider';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('./Icon', () => ({ Icon: () => null }));
const native = vi.hoisted(() => ({ onLayout: null as null | ((e: unknown) => void), thumbX: Number.NaN }));
// No aparelho, a escrita feita pelo JS só vale depois do evento que a fez.
vi.mock('react-native-reanimated', async (original) => {
  const actual = await original<Record<string, unknown> & { default: { View: (props: never) => unknown } }>();
  const { createElement: h, useRef } = await import('react');
  const late = (initial: unknown) => { let now = initial; return { get value() { return now; }, set value(next) { queueMicrotask(() => { now = next; }); } }; };
  const View = ({ onLayout, ...props }: { onLayout?: (e: unknown) => void; style?: unknown }) => {
    if (onLayout) native.onLayout = onLayout;
    for (const style of [props.style].flat(3) as ({ transform?: Record<string, number>[] } | null)[]) {
      if (style?.transform?.some((it) => 'rotate' in it)) native.thumbX = style.transform[0].translateX;
    }
    return h(actual.default.View as never, props);
  };
  return { ...actual, default: { ...actual.default, View }, useSharedValue: (initial: unknown) => {
    const ref = useRef<ReturnType<typeof late> | null>(null);
    return (ref.current ??= late(initial));
  } };
});

const cleanup: (() => void)[] = [];
afterEach(() => { cleanup.splice(0).forEach((run) => run()); });

const stops = ['Padrão', 'Baixo', 'Alto'].map((label) => ({ id: label, label }));
async function mount(props: Partial<Parameters<typeof StopSlider>[0]>) {
  const container = document.createElement('div');
  const root = createRoot(container);
  cleanup.push(() => act(() => root.unmount()));
  await act(async () => root.render(createElement(StopSlider, { label: 'Raciocínio', stops, index: 0, onChange: () => {}, ...props })));
  const redraw = () => act(async () => root.render(createElement(StopSlider, { label: 'Raciocínio', stops, index: 0, onChange: () => {}, ...props })));
  const bar = () => container.querySelector<HTMLElement>('[role="adjustable"]')!;
  return { bar, redraw, press: (key: string) => act(async () => { bar().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true })); }) };
}

describe('stopStrength', () => {
  it('a última parada é sempre a mais forte, e a força nunca desce no caminho', () => {
    for (const count of [2, 3, 5, 6, 7]) {
      const steps = Array.from({ length: count }, (_, i) => stopStrength(i, count, false));
      expect(steps.at(-1)).toBe(5);
      expect(steps).toEqual([...steps].sort((a, b) => a - b));
      expect(steps.slice(0, -1).every((it) => it >= 1 && it < 5)).toBe(true);
    }
  });
  it('sem escolha não tem força', () => {
    expect(stopStrength(0, 6, true)).toBe(0);
    expect([1, 2, 3, 4, 5].map((i) => stopStrength(i, 6, true))).toEqual([1, 2, 3, 4, 5]);
  });
});

describe('StopSlider', () => {
  it('cada passo escolhe a parada ao lado e não passa das pontas', async () => {
    const onChange = vi.fn();
    const { press } = await mount({ index: 1, onChange });
    await press('ArrowRight');
    await press('ArrowLeft');
    expect(onChange.mock.calls).toEqual([[2], [0]]);
    const end = await mount({ index: 2, onChange });
    onChange.mockClear();
    await end.press('ArrowRight');
    expect(onChange).not.toHaveBeenCalled();
  });
  it('mostra a escolha enquanto ela é gravada e volta se ela falhar', async () => {
    let fail!: (error: Error) => void;
    const { bar, press } = await mount({ index: 0, onChange: () => new Promise((_yes, no) => { fail = no; }) });
    await press('ArrowRight');
    expect(bar().getAttribute('aria-valuetext')).toBe('Baixo');
    await act(async () => fail(new Error('offline')));
    expect(bar().getAttribute('aria-valuetext')).toBe('Padrão');
  });
  it('aberta já com um nível escolhido, a bolinha nasce na parada dele', async () => {
    const { redraw } = await mount({ index: 2 });
    await act(async () => native.onLayout!({ nativeEvent: { layout: { width: 244 } } }));
    await redraw();
    // Centro na última parada: a largura menos a meia altura da barra (22), menos meia bolinha (21).
    expect(native.thumbX).toBe(244 - 22 - 21);
  });
  it('desligada não anda', async () => {
    const onChange = vi.fn();
    const { press } = await mount({ disabled: true, onChange });
    await press('ArrowRight');
    expect(onChange).not.toHaveBeenCalled();
  });
});

describe('compactStops', () => {
  it('começa sem limite e dá uma parada, em ordem, ao valor gravado fora das fixas', () => {
    expect(compactStops(null)).toEqual([null, 200, 400, 600, 800, 1000]);
    expect(compactStops(600)).toEqual([null, 200, 400, 600, 800, 1000]);
    expect(compactStops(350)).toEqual([null, 200, 350, 400, 600, 800, 1000]);
  });
});
