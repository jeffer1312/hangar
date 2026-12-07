// @vitest-environment happy-dom
import React, { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('expo-constants', () => ({ default: { deviceName: 'fixture-phone' } }));
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

import * as m from '@hangar/core/src/paraglide/messages';
import { overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';
import { ConnectDevicesAnimation, frameAt } from './ConnectDevicesAnimation';

overwriteGetLocale(() => 'pt');

it('movimento reduzido para nas listas com cidade, uso e a linha dos aparelhos de teste', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(ConnectDevicesAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.connect_devices_all());
    expect(text).toContain(m.news_connect_devices_sample_city());
    expect(text).toContain(m.connect_used({ when: m.connect_ago_min({ n: 5 }) }));
    expect(text).toContain(m.connect_phones_test({ n: 3 }));
    expect(text).toContain(m.connect_phones_test_revoke({ n: 3 }));
    expect(text).toContain(m.connect_seen_in({ when: m.connect_ago_days({ n: 6 }) }));
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro mostra as listas, destaca a legenda e tira a linha de teste', () => {
  expect(frameAt(0.2)).toEqual({ shown: false, legend: false, tapped: false, gone: false });
  expect(frameAt(2)).toEqual({ shown: true, legend: true, tapped: false, gone: false });
  expect(frameAt(3.6)).toEqual({ shown: true, legend: false, tapped: true, gone: false });
  expect(frameAt(5)).toEqual({ shown: true, legend: false, tapped: false, gone: true });
});
