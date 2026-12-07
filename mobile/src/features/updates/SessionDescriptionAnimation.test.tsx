// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useLocalSearchParams: () => ({}) }));
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('../voice/LiveVoiceChatButton', () => ({ LiveVoiceChatButton: () => null }));
vi.mock('../pair/PairAccess', () => ({ PairAccessChips: () => null }));
vi.mock('../../stores/sessions', () => ({ useSessions: () => undefined }));
vi.mock('../../stores/servers', () => ({ useServers: () => undefined }));
vi.mock('../sessions/SessionAvatar', () => ({ SessionAvatar: () => null }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/MultilineInput', () => ({ MultilineInput: () => null }));
// O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

const { SessionDescriptionAnimation, frameAt } = await import('./SessionDescriptionAnimation');

it('movimento reduzido para na descrição já salva sob o nome, sem a folha', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(SessionDescriptionAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain('ABC-123');
    expect(text).toContain(m.news_session_description_demo());
    expect(text).not.toContain(m.comum_confirmar());
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro toca no ⋯, abre a folha, digita letra a letra, confirma e mostra a linha', () => {
  expect(frameAt(0.2, 'abc')).toEqual({ more: false, sheet: false, value: '', confirm: false, saved: false });
  expect(frameAt(0.8, 'abc')).toMatchObject({ more: true, sheet: false });
  expect(frameAt(1.2, 'abc')).toMatchObject({ sheet: true, value: '' });
  expect([1.52, 1.57, 1.62].map((t) => frameAt(t, 'abc').value)).toEqual(['a', 'ab', 'abc']);
  expect(frameAt(4, 'abc')).toMatchObject({ sheet: true, value: 'abc', confirm: true, saved: false });
  expect(frameAt(5, 'abc')).toEqual({ more: false, sheet: false, value: 'abc', confirm: false, saved: true });
});
