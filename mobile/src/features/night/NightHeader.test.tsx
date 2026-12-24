// @vitest-environment happy-dom
import { act, createElement, type ComponentType, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

vi.mock('react-native', async (original) => {
  const actual = await original<typeof import('react-native')>();
  const view = actual.View as ComponentType<Record<string, unknown>>;
  const list = () => createElement(view, { 'data-list': true });
  return { ...actual, ScrollView: list, SectionList: list, Switch: () => null,
    View: ({ collapsable, ...props }: Record<string, unknown>) => createElement(view, { ...props, 'data-collapsable': collapsable }) };
});
vi.mock('react-native-gesture-handler', async () => {
  const { ScrollView } = await import('react-native');
  return { ScrollView, GestureHandlerRootView: ({ children }: { children: ReactNode }) => children };
});
vi.mock('expo-router', () => ({ useRouter: () => ({}), useFocusEffect: () => {} }));
vi.mock('./NightDial', () => ({ NightDial: () => null }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../stores/servers', () => {
  const state = { servers: [] };
  return { useServers: Object.assign((select: (value: typeof state) => unknown) => select(state), { getState: () => state }) };
});
vi.mock('../sessions/useListedRows', () => ({ listedNow: () => [] }));
vi.mock('../../stores/sessions', () => ({ useSessions: { getState: () => ({ rows: [] }) } }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

import { NightMachines } from './NightMachines';
import { NightSessions } from './NightSessions';
import { NightSheet } from './NightSheet';

// A folha do iPhone só desconta da rolagem o cabeçalho que é o único irmão antes dela e que não se desfaz na tela.
it.each<[string, ComponentType<{ onBack: () => void }>]>([['início', NightSheet], ['sessões', NightSessions], ['máquinas', NightMachines]])(
  '%s: um cabeçalho só, não colapsável, antes da rolagem', async (_name, Page) => {
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(createElement(Page, { onBack: () => {} })));
    const [header, list] = [...container.children] as HTMLElement[];
    expect(header.dataset.collapsable).toBe('false');
    expect(list.dataset.list).toBe('true');
    act(() => root.unmount());
  });
