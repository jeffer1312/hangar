// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

const keyboard = vi.hoisted(() => ({ dismiss: vi.fn() }));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(), Keyboard: keyboard, PanResponder: { create: () => ({ panHandlers: {} }) },
}));
import { OverlayPanel } from './OverlayPanel';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('solta o teclado da tela de baixo e fecha pela alça e pelo toque fora, não pelo conteúdo', async () => {
  const onClose = vi.fn();
  const el = document.createElement('div');
  const root = createRoot(el);
  await act(async () => root.render(createElement(OverlayPanel, { onClose, children: createElement('p', null, 'conteúdo') })));
  try {
    expect(keyboard.dismiss).toHaveBeenCalledOnce();
    await act(async () => el.querySelector('p')!.click());
    expect(onClose).not.toHaveBeenCalled();
    const handle = el.querySelector<HTMLElement>(`[aria-label="${m.native_close()}"]`)!;
    await act(async () => handle.click());
    expect(onClose).toHaveBeenCalledTimes(1);
    const backdrop = [...el.querySelectorAll('button')].find((button) => button !== handle)!;
    await act(async () => backdrop.click());
    expect(onClose).toHaveBeenCalledTimes(2);
  } finally { await act(async () => root.unmount()); }
});
