// @vitest-environment happy-dom
import { act, createElement, useEffect, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

vi.mock('@react-native-menu/menu', async () => (await import('../../tests/nativeFakes')).menuModule);
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
type Handler = (event: { absoluteY: number; translationY: number }, success?: boolean) => void;
type Layout = (event: { nativeEvent: { layout: { height: number } } }) => void;
const native = vi.hoisted(() => ({ gestures: [] as Record<string, Handler>[], layouts: [] as Layout[], scrolls: true, edge: { setActive: vi.fn() } }));
// O gesto e a medida são do aparelho: o teste chama o dedo e dá as alturas.
vi.mock('react-native-gesture-handler', () => ({
  Gesture: { Pan: () => {
    const handlers: Record<string, Handler> = {};
    const pan: unknown = new Proxy({}, { get: (_target, key: string) => (arg: Handler) => { if (key.startsWith('on')) handlers[key] = arg; return pan; } });
    native.gestures.push(handlers);
    return pan;
  } },
  GestureDetector: ({ children }: { children: ReactNode }) => children,
}));
vi.mock('react-native-reanimated', async (original) => {
  const actual = await original<Record<string, unknown>>();
  const Box = ({ onLayout, children }: { onLayout?: Layout; children?: ReactNode }) => {
    useEffect(() => { if (onLayout) { native.layouts.push(onLayout); onLayout({ nativeEvent: { layout: { height: 100 } } }); } }, []);
    return createElement('div', null, children);
  };
  const ScrollView = ({ scrollEnabled, children }: { scrollEnabled: boolean; children: ReactNode }) => { native.scrolls = scrollEnabled; return createElement('div', null, children); };
  return { ...actual, default: { ...(actual.default as object), View: Box, ScrollView }, useFrameCallback: () => native.edge,
    withTiming: (value: number, _config: unknown, done?: (finished: boolean) => void) => { done?.(true); return value; } };
});

import * as m from '@hangar/core/src/paraglide/messages';
import { menuIn } from '../../tests/nativeFakes';
import type { PieceContent } from './BoardParts';
import { PieceList } from './PieceList';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const piece = (id: string): PieceContent => ({ id, title: `peca-${id}`, rows: [], ready: true, error: '', onRetry: () => {}, empty: 'vazia' });
const onMove = vi.fn();
let host: HTMLDivElement;
let root: Root;
beforeEach(() => { onMove.mockReset(); native.edge.setActive.mockReset(); native.gestures.length = 0; native.layouts.length = 0; host = document.createElement('div'); root = createRoot(host); });
afterEach(async () => { await act(async () => root.unmount()); });
const show = (ids: string[], move: typeof onMove | null = onMove) =>
  act(async () => root.render(createElement(PieceList, { pieces: ids.map(piece), header: () => null, onMove: move })));
const menu = (id: string) => menuIn(host, m.assistant_board_move_piece({ piece: `peca-${id}` }));
const finger = (translationY: number) => ({ absoluteY: 300 + translationY, translationY });
/** O gesto de cada peça na última ordem desenhada. */
const held = (index: number, total = 3) => native.gestures.slice(-total)[index];

it('o menu Mover leva a peça ao lugar vizinho, e a ponta só tem um sentido', async () => {
  await show(['a', 'b', 'c']);
  expect(menu('a')?.ids).toEqual(['down']);
  expect(menu('c')?.ids).toEqual(['up']);
  await act(async () => menu('b')?.pick('up'));
  await act(async () => menu('b')?.pick('down'));
  expect(onMove.mock.calls).toEqual([['b', 0], ['b', 2]]);
});

it('sozinha, ou com as peças só para ler, não há para onde mover', async () => {
  await show(['a']);
  expect(menu('a')).toBeNull();
  await show(['a', 'b'], null);
  expect(menu('a')).toBeNull();
});

it('pegar trava a rolagem, e soltar leva a peça ao lugar que se abriu', async () => {
  await show(['a', 'b', 'c']);
  const pan = held(2);
  await act(async () => pan.onStart(finger(0)));
  expect(native.scrolls).toBe(false);
  await act(async () => pan.onUpdate(finger(-200)));
  await act(async () => pan.onFinalize(finger(-200), true));
  expect(onMove.mock.calls).toEqual([['c', 0]]);
  expect(native.scrolls).toBe(true);
});

it('a vizinha que cresce depois do último movimento conta ao soltar', async () => {
  await show(['a', 'b', 'c']);
  const pan = held(0);
  await act(async () => { pan.onStart(finger(0)); pan.onUpdate(finger(100)); });
  await act(async () => native.layouts[1]({ nativeEvent: { layout: { height: 400 } } }));
  await act(async () => pan.onFinalize(finger(100), true));
  expect(onMove).not.toHaveBeenCalled();
  expect(native.scrolls).toBe(true);
});

it('o gesto cancelado devolve a peça sem mudar a ordem', async () => {
  await show(['a', 'b', 'c']);
  const pan = held(2);
  await act(async () => { pan.onStart(finger(0)); pan.onUpdate(finger(-200)); });
  await act(async () => pan.onFinalize(finger(-200), false));
  expect(onMove).not.toHaveBeenCalled();
  expect(native.scrolls).toBe(true);
});

it('a ordem que muda no meio do arraste o encerra, e o dedo que continua não move nada', async () => {
  await show(['a', 'b', 'c']);
  const pan = held(2);
  await act(async () => { pan.onStart(finger(0)); pan.onUpdate(finger(-200)); });
  await show(['c', 'a', 'b']);
  expect(native.scrolls).toBe(true);
  expect(native.edge.setActive).toHaveBeenLastCalledWith(false);
  await act(async () => { pan.onUpdate(finger(-260)); pan.onFinalize(finger(-260), true); });
  expect(onMove).not.toHaveBeenCalled();
});
