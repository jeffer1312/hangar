// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

vi.mock('../config/colors', () => ({ useSettingsColors: () => ({ accentDim: '#111', accentText: '#eee', borderStrong: '#333' }) }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

import { PersonCircle } from './OrgPhoto';

function shown(size: number): string {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(PersonCircle, { uri: null, name: 'Ana Souza', size })));
  try {
    return container.textContent ?? '';
  } finally {
    act(() => root.unmount());
  }
}

it('o círculo pequeno do selo do par fica só com a cor; a partir de 20 px mostra as iniciais', () => {
  expect(shown(14)).toBe('');
  expect(shown(20)).toBe('AS');
  expect(shown(48)).toBe('AS');
});
