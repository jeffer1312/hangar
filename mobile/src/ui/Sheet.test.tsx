// @vitest-environment happy-dom
import React, { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
const native = vi.hoisted(() => ({ finishPresent: () => {}, dismiss: vi.fn(async () => {}) }));
vi.mock('@lodev09/react-native-true-sheet', async () => {
  const { Component } = await import('react');
  return { TrueSheet: class extends Component<{ children: ReactNode }> {
    present() { return new Promise<void>((resolve) => { native.finishPresent = resolve; }); }
    dismiss() { return native.dismiss(); }
    render() { return this.props.children; }
  } };
});
vi.mock('expo-glass-effect', () => ({ isLiquidGlassAvailable: () => false }));
vi.mock('./Glass', () => ({ alphaDoVidro: () => 1, useReduceTransparency: () => false }));
vi.mock('./Toast', () => ({ toast: { erro: vi.fn() } }));
import { Sheet } from './Sheet';
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let root: Root;
const render = (open: boolean) => act(async () => root.render(React.createElement(Sheet, { open, children: 'conteúdo' })));
beforeEach(() => { native.dismiss.mockClear(); root = createRoot(document.createElement('div')); });
afterEach(async () => { await act(async () => root.unmount()); });

it('pedido de fechar durante a entrada fecha a folha assim que ela termina de entrar', async () => {
  await render(true);
  await render(false);
  expect(native.dismiss).not.toHaveBeenCalled();
  await act(async () => native.finishPresent());
  expect(native.dismiss).toHaveBeenCalledTimes(1);
});
