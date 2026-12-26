// @vitest-environment happy-dom
import React, { act, useEffect, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const calls = vi.hoisted(() => ({
  openDrawer: vi.fn(), closeDrawer: vi.fn(), dismiss: vi.fn(), push: vi.fn(),
  tablet: false, focused: true, back: null as null | (() => boolean),
  params: {} as { compose?: string | string[] }, setParams: vi.fn(),
  pan: null as null | { onMoveShouldSetPanResponder: (e: unknown, g: { dx: number; dy: number }) => boolean; onPanResponderRelease: (e: unknown, g: { dy: number }) => void },
}));
const menu = vi.hoisted(() => ({ last: null as null | { actions: { id: string }[]; onPressAction: (e: { nativeEvent: { event: string } }) => void } }));
vi.mock('@react-native-menu/menu', () => ({ MenuView: (props: { children: ReactNode; actions: { id: string }[]; onPressAction: (e: { nativeEvent: { event: string } }) => void }) => { menu.last = props; return props.children; } }));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  Keyboard: { dismiss: calls.dismiss },
  BackHandler: { addEventListener: (_event: string, callback: () => boolean) => {
    calls.back = callback;
    return { remove: () => { if (calls.back === callback) calls.back = null; } };
  } },
  PanResponder: { create: (handlers: typeof calls.pan) => { calls.pan = handlers; return { panHandlers: {} }; } },
}));
vi.mock('expo-router', () => ({
  useRouter: () => ({ push: calls.push, setParams: calls.setParams }),
  useLocalSearchParams: () => calls.params,
  useIsFocused: () => true,
  useFocusEffect: (callback: () => void | (() => void)) => useEffect(() => calls.focused ? callback() : undefined, [callback, calls.focused]),
}));
vi.mock('../../stores/servers', async () => {
  const { create } = await import('zustand');
  return { useServers: create(() => ({ activeId: 'server', servers: [{ id: 'server', label: 'casa', baseUrl: 'http://10.0.0.1:8765', token: 'token' }] })) };
});
vi.mock('../../stores/sessions', async () => {
  const { create } = await import('zustand');
  return { useSessions: create(() => ({ rows: [{ state: 'working' }, { state: 'idle' }, { state: 'dead' }], retain: () => () => {} })) };
});
vi.mock('../../stores/aparencia', async () => {
  const { create } = await import('zustand');
  return { useAparencia: create(() => ({ homeScreen: 'sessions' })) };
});
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => children }));
vi.mock('../tablet/layout', () => ({ useTabletLandscape: () => calls.tablet }));
vi.mock('../demo/InstallScreen', () => ({ InstallSteps: () => React.createElement('div', { 'data-install-steps': true }) }));
vi.mock('../tablet/TabletShell', () => ({ TabletShell: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Icon', () => ({ Icon: ({ name }: { name: string }) => React.createElement('span', { 'data-icon': name }) }));
vi.mock('../voice/LiveVoiceChatButton', () => ({ LiveVoiceChatButton: () => null }));
// O ícone tem testes próprios em Status; aqui só a navegação da inicial.
vi.mock('../status/HealthIcon', () => ({ HealthIcon: () => null }));
// O botão do Assistente tem testes próprios e pergunta às máquinas; aqui só a navegação da inicial.
vi.mock('../assistant/AssistantButton', () => ({ AssistantButton: () => null }));
vi.mock('../sessions/SessionList', () => ({ SessionList: ({ variant, onClose }: { variant?: string; onClose: () => void }) => React.createElement('div', { 'data-list': variant },
  React.createElement('button', { 'aria-label': 'leave-list', onClick: onClose })) }));
vi.mock('../sessions/ServerSheet', () => ({ ServerSheet: () => null }));
vi.mock('../sessions/SessionsDrawer', () => ({
  SessionsDrawer: ({ ref, children }: { ref: React.RefObject<unknown>; children: ReactNode }) => {
    React.useImperativeHandle(ref, () => ({ openDrawer: calls.openDrawer, closeDrawer: calls.closeDrawer }));
    return React.createElement('div', null, children);
  },
}));
vi.mock('./CreateSessionSheet', () => ({
  CreateSessionSheet: ({ home }: { home?: { mode: string; focusRequest: number; sessions: ReactNode; onNewConversation: (focus: boolean) => void } }) =>
    React.createElement('div', { 'data-mode': home?.mode, 'data-focus': home?.focusRequest }, home?.sessions,
      React.createElement('button', { 'aria-label': 'open-text', onClick: () => home?.onNewConversation(true) }),
      React.createElement('button', { 'aria-label': 'open-mic', onClick: () => home?.onNewConversation(false) })),
}));
vi.mock('@hangar/core/src/paraglide/messages', async (importOriginal) => ({ ...await importOriginal<object>(), native_sessions: () => 'Sessões', maquinas_este_aparelho: () => 'machines', config_modal_titulo: () => 'settings', nav_custos: () => 'costs',
  native_review_title: () => 'reviews', native_settings_row_layout_open: () => 'row-layout', maquinas_titulo: () => 'servers', mobile_machines_more: () => 'more', native_tours_button: () => 'tours' }));

import Index from '../../../app/index';
import { useAparencia } from '../../stores/aparencia';
import { useServers } from '../../stores/servers';
import { DEMO_BASE_URL } from '../../net/demo';
const machine = { id: 'server', label: 'casa', baseUrl: 'http://10.0.0.1:8765', token: 'token' };
let root: Root;
let container: HTMLDivElement;
const click = (label: string) => container.querySelector<HTMLElement>(`button[aria-label="${label}"], [role="button"][aria-label="${label}"]`)!.click();
const mode = () => container.querySelector('[data-mode]')?.getAttribute('data-mode');
beforeEach(() => {
  vi.clearAllMocks();
  calls.tablet = false;
  calls.focused = true;
  calls.back = null;
  calls.params = {};
  useServers.setState({ servers: [machine] });
  calls.setParams.mockImplementation((params) => { calls.params = { ...calls.params, ...params }; });
  useAparencia.setState({ homeScreen: 'sessions' });
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(async () => { await act(async () => root.unmount()); });

describe('inicial Expo', () => {
  it('Custos abre pelo menu ⋯ em sessões e Nova conversa sem alterar a criação; a engrenagem fica na barra', async () => {
    await act(async () => root.render(React.createElement(Index)));
    expect(container.querySelector('[aria-label="more"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="settings"]')).not.toBeNull();
    expect(menu.last!.actions.map((a) => a.id)).toEqual(['costs', 'reviews', 'servers', 'night', 'row-layout', 'tours']);
    const pick = (event: string) => act(async () => menu.last!.onPressAction({ nativeEvent: { event } }));
    await pick('costs');
    expect(calls.push).toHaveBeenLastCalledWith('/costs');
    expect(mode()).toBe('sessions');
    await act(async () => click('open-text'));
    await pick('costs');
    expect(calls.push).toHaveBeenLastCalledWith('/costs');
    expect(mode()).toBe('newConversation');
    await pick('reviews');
    expect(calls.push).toHaveBeenLastCalledWith('/reviews');
    await pick('night');
    expect(calls.push).toHaveBeenLastCalledWith('/night');
    await pick('row-layout');
    expect(calls.push).toHaveBeenLastCalledWith('/row-layout');
    await pick('tours');
    expect(calls.push).toHaveBeenLastCalledWith('/tours');
  });

  it('retorno explícito do chat abre criação na mesma inicial só ao ganhar foco e consome compose', async () => {
    calls.focused = false;
    calls.params = { compose: '1' };
    await act(async () => root.render(React.createElement(Index)));
    expect(mode()).toBe('sessions');
    const form = container.querySelector('[data-mode]');
    calls.focused = true;
    await act(async () => root.render(React.createElement(Index)));
    expect(mode()).toBe('newConversation');
    expect(container.querySelector('[data-mode]')).toBe(form);
    expect(form!.getAttribute('data-focus')).toBe('1');
    expect(calls.setParams).toHaveBeenCalledExactlyOnceWith({ compose: undefined });
    expect(calls.push).not.toHaveBeenCalled();
    await act(async () => click('Sessões'));
    calls.focused = false;
    await act(async () => root.render(React.createElement(Index)));
    calls.focused = true;
    await act(async () => root.render(React.createElement(Index)));
    expect(mode()).toBe('sessions');
    expect(calls.setParams).toHaveBeenCalledTimes(1);
  });

  it('abre em sessões com contador vivo e mantém a criação montada ao abrir e voltar', async () => {
    await act(async () => root.render(React.createElement(Index)));
    expect(mode()).toBe('sessions');
    expect(container.querySelector('[data-list="home"]')).not.toBeNull();
    expect(container.querySelector('[data-icon="PanelLeft"]')).not.toBeNull();
    expect(container.textContent).toContain('Sessões2');
    const form = container.querySelector('[data-mode]');
    await act(async () => click('Sessões'));
    expect(calls.openDrawer).toHaveBeenCalledTimes(1);
    await act(async () => click('open-text'));
    expect(mode()).toBe('newConversation');
    expect(container.querySelector('[data-mode]')).toBe(form);
    expect(container.querySelector('[data-icon="ChevronLeft"]')).not.toBeNull();
    expect(container.querySelector('[data-mode]')!.getAttribute('data-focus')).toBe('1');
    await act(async () => click('Sessões'));
    expect(mode()).toBe('sessions');
    expect(calls.dismiss).toHaveBeenCalled();
  });

  it('sair da lista para outra tela fecha o teclado', async () => {
    await act(async () => root.render(React.createElement(Index)));
    expect(calls.dismiss).not.toHaveBeenCalled();
    await act(async () => click('leave-list'));
    expect(calls.dismiss).toHaveBeenCalledTimes(1);
    expect(calls.closeDrawer).toHaveBeenCalledTimes(1);
  });

  it('preferência Nova conversa e botão voltar Android respeitam foco da rota', async () => {
    useAparencia.setState({ homeScreen: 'newConversation' });
    await act(async () => root.render(React.createElement(Index)));
    expect(mode()).toBe('newConversation');
    expect(container.querySelector('[data-mode]')!.getAttribute('data-focus')).toBe('1');
    await act(async () => { expect(calls.back?.()).toBe(true); });
    expect(mode()).toBe('sessions');
    expect(calls.back?.()).toBe(false);
    calls.focused = false;
    await act(async () => root.render(React.createElement(Index)));
    expect(calls.back).toBeNull();
  });

  it('microfone não pede foco; gesto só começa para baixo', async () => {
    await act(async () => root.render(React.createElement(Index)));
    await act(async () => click('open-text'));
    expect(mode()).toBe('newConversation');
    expect(calls.pan?.onMoveShouldSetPanResponder(null, { dx: 30, dy: 15 })).toBe(false);
    expect(calls.pan?.onMoveShouldSetPanResponder(null, { dx: 1, dy: 50 })).toBe(true);
    await act(async () => calls.pan?.onPanResponderRelease(null, { dy: 60 }));
    expect(mode()).toBe('sessions');
    await act(async () => click('open-mic'));
    expect(mode()).toBe('newConversation');
    expect(container.querySelector('[data-mode]')!.getAttribute('data-focus')).toBe('1');
  });

  describe('na demonstração', () => {
    beforeEach(() => useServers.setState({ servers: [{ ...machine, baseUrl: DEMO_BASE_URL }] }));

    it.each(['open-text', 'open-mic'])('%s abre Instalar e a inicial fica na lista', async (door) => {
      await act(async () => root.render(React.createElement(Index)));
      await act(async () => click(door));
      expect(calls.push).toHaveBeenCalledExactlyOnceWith('/install');
      expect(mode()).toBe('sessions');
    });

    it('fica na lista mesmo com "Nova conversa" escolhida como tela inicial', async () => {
      useAparencia.setState({ homeScreen: 'newConversation' });
      await act(async () => root.render(React.createElement(Index)));
      expect(mode()).toBe('sessions');
      expect(calls.push).not.toHaveBeenCalled();
    });

    it('nova conversa pedida pela conversa também abre Instalar, uma vez', async () => {
      calls.params = { compose: '1' };
      await act(async () => root.render(React.createElement(Index)));
      await act(async () => root.render(React.createElement(Index)));
      expect(calls.push).toHaveBeenCalledExactlyOnceWith('/install');
      expect(calls.setParams).toHaveBeenCalledExactlyOnceWith({ compose: undefined });
    });

    it('no tablet o centro mostra como instalar, e a lista fica na barra', async () => {
      calls.tablet = true;
      await act(async () => root.render(React.createElement(Index)));
      expect(mode()).toBe('sessions');
      expect(container.querySelector('[data-install-steps]')).not.toBeNull();
      expect(container.querySelector('[data-list]')).toBeNull();
    });
  });
});
