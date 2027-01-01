// @vitest-environment happy-dom
import { act, createElement, Fragment, useEffect, useImperativeHandle, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { create } from 'zustand';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { ChatState } from '../stores/chat';
import type { ChatBodyProps } from './ChatBody';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({
  size: { width: 390, height: 844, scale: 1, fontScale: 1 },
  os: 'android',
  dockLayout: undefined as undefined | ((e: { nativeEvent: { layout: { width: number; height: number } } }) => void),
  keyboardVisible: false,
  keyboardListeners: new Set<() => void>(),
  retain: vi.fn(), release: vi.fn(), reopenAsk: vi.fn(), selectOption: vi.fn(), bodyMounts: 0,
  session: { serverId: 'srv', name: 'chat', provider: 'claude', tracked: true, state: 'idle', rename_suggestion: null as string | null, subagents_running: 0 },
  server: { id: 'srv', label: 'local' } as { id: string; label: string; baseUrl?: string },
  subagents: [] as unknown[],
  activity: { agents: [] },
  router: { push: vi.fn(), replace: vi.fn(), dismissTo: vi.fn(), canGoBack: () => false, back: vi.fn() },
  navigation: { getState: () => ({ routes: [{ key: 'home' }, { key: 'chat' }] }), addListener: () => () => {} },
}));

vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(), useWindowDimensions: () => h.size,
  Platform: { get OS() { return h.os; }, select: (options: Record<string, unknown>) => options[h.os] ?? options.default },
  Pressable: ({ children, onPress, accessibilityLabel, accessibilityState }: { children?: ReactNode; onPress?: () => void; accessibilityLabel?: string; accessibilityState?: { expanded?: boolean } }) =>
    createElement('button', { onClick: onPress, 'aria-label': accessibilityLabel, 'aria-expanded': accessibilityState?.expanded }, children),
}));
vi.mock('expo-router', () => ({
  useRouter: () => h.router, useIsFocused: () => true,
  useLocalSearchParams: () => ({ server: 'srv', name: 'chat' }),
  useGlobalSearchParams: () => ({ server: 'srv', name: 'chat' }),
  usePathname: () => '/s/srv/chat', useSegments: () => ['s', '[server]', '[name]'],
  DarkTheme: { dark: true, colors: { background: 'rgb(1, 1, 1)', card: 'rgb(1, 1, 1)' } },
  DefaultTheme: { dark: false, colors: { background: 'rgb(242, 242, 242)', card: 'rgb(255, 255, 255)' } },
  ThemeProvider: ({ children }: { children: ReactNode }) => children,
  Stack: Object.assign(() => createElement(ChatScreen), { Screen: () => null }),
  useNavigation: () => h.navigation, useRoute: () => ({ key: 'chat' }),
  useFocusEffect: (effect: () => void | (() => void)) => useEffect(effect, [effect]),
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(), fetchSessionsForServer: async () => [h.session],
  getSubagents: async () => h.subagents,
  selectOptionForServer: h.selectOption,
}));
vi.mock('../stores/chat', () => {
  const use = create<Partial<ChatState>>(() => ({
    events: [], eventsRevision: 0, opening: [], pending: [], loading: false, error: '',
    stateEvent: { session: 'chat', state: 'idle' }, askOpen: false,
  }));
  const chat = { use, retain: h.retain, release: h.release, reopenAsk: h.reopenAsk };
  return { chatStore: () => chat, setChatsForeground: () => {}, syncChatTranscripts: () => {} };
});
vi.mock('../stores/servers', () => {
  const state = { ready: true, servers: [h.server], ensureActive: () => true, ensureOwnActive: () => {},
    load: async () => {}, limparAviso: () => {}, aviso: null };
  return { useServers: Object.assign((select: (s: typeof state) => unknown) => select(state), { getState: () => state }) };
});
vi.mock('../stores/sessions', () => {
  const state = { rows: [h.session], retain: () => () => {}, setForeground: () => {} };
  return { setMachineDiscovery: () => {}, useSessions: Object.assign((select: (s: typeof state) => unknown) => select(state), { getState: () => state, subscribe: () => () => {} }) };
});
vi.mock('../stores/newConversation', () => ({
  useNewConversation: (select: (s: unknown) => unknown) => select({ attempts: {}, busy: {}, issues: {} }),
  readFirstInput: () => null, confirmFirstInput: () => {},
}));
vi.mock('../features/voice/liveVoiceStore', () => ({ useLiveVoice: { getState: () => ({ registerChat: () => () => {} }) } }));
vi.mock('../features/activity/useActivity', () => ({ useActivity: () => h.activity }));
vi.mock('@react-native-menu/menu', () => ({ MenuView: ({ children }: { children: ReactNode }) => children }));
vi.mock('expo-blur', () => ({ BlurTargetView: ({ children, ref }: { children: ReactNode; ref: React.Ref<HTMLDivElement> }) =>
  createElement('div', { ref }, children) }));
vi.mock('../ui/Background', () => ({ Background: () => createElement('div', { 'data-wallpaper': true }) }));
vi.mock('react-native-url-polyfill/auto', () => ({}));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, set: () => {}, remove: () => {} }) }));
// A folha de novidades carrega animações que abrem folhas: a true-sheet de verdade não roda no Node.
vi.mock('@lodev09/react-native-true-sheet', () => ({ TrueSheet: () => null }));
vi.mock('../features/updates/pending', () => ({ dropLegacyPendingNews: () => {}, loadArrivedNews: async () => false, whatsNewHref: () => '' }));
vi.mock('../theme/unistyles', () => ({}));
vi.mock('../theme/aplicarMaterial', () => ({ aplicarMaterial: () => {} }));
vi.mock('../net/configureCore', () => ({ configureCore: () => {} }));
vi.mock('../features/machines/importMachines', () => ({ discoverSavedMachines: () => {} }));
vi.mock('./useQueueDelivery', () => ({ setQueueDeliveryForeground: () => {} }));
vi.mock('../net/fatalErrors', () => ({ setFatalErrorRoute: () => {}, takeFatalErrorNotice: () => false, onFatalErrorStored: () => () => {} }));
vi.mock('../features/push/expoPush', () => ({ installNotificationHandler: () => {}, pushRegistrationKey: () => '',
  registerExpoPush: async () => {}, retryExpoPushIfDenied: async () => {}, useNotificationNavigation: () => {} }));
vi.mock('../features/tour/TourHost', () => ({ TourHost: () => null }));
vi.mock('../features/aiConsent/AiConsentSheet', () => ({ AiConsentHost: () => null }));
vi.mock('../features/voice/LiveVoiceRoot', () => ({ LiveVoiceRoot: () => null }));
vi.mock('../ui/Toast', () => ({ Toaster: () => null, toast: { aviso: vi.fn(), erro: vi.fn() } }));
vi.mock('../stores/aparencia', () => {
  const state = { idioma: 'pt' };
  return { aplicarTemaSalvo: () => {}, setTabletTextScale: () => {},
    useAparencia: Object.assign((select: (s: typeof state) => unknown) => select(state), { getState: () => state }) };
});
vi.mock('react-native-gesture-handler', () => ({
  GestureDetector: ({ children }: { children: ReactNode }) => children,
  GestureHandlerRootView: ({ children }: { children: ReactNode }) => children,
  Pressable: ({ children, onPress, accessibilityLabel }: { children: ReactNode; onPress?: () => void; accessibilityLabel?: string }) =>
    createElement('button', { onClick: onPress, 'aria-label': accessibilityLabel }, children),
  Gesture: {
    Pan: () => {
      const pan = { enabled: () => pan, runOnJS: () => pan, hitSlop: () => pan, activeOffsetX: () => pan, failOffsetY: () => pan, onEnd: () => pan };
      return pan;
    },
  },
}));
vi.mock('react-native-gesture-handler/ReanimatedDrawerLayout', () => ({
  DrawerType: { FRONT: 0 }, DrawerKeyboardDismissMode: { ON_DRAG: 0 }, DrawerLockMode: { UNLOCKED: 0, LOCKED_CLOSED: 1 },
  default: ({ ref, children, edgeWidth, renderNavigationView }: {
    ref: React.Ref<unknown>; children: (progress: { value: number }) => ReactNode;
    edgeWidth: number; renderNavigationView: (progress: { value: number }) => ReactNode;
  }) => {
    useImperativeHandle(ref, () => ({ closeDrawer: () => {}, openDrawer: () => {} }));
    const navigation = renderNavigationView({ value: 0 });
    return createElement('div', { 'data-drawer-enabled': String(edgeWidth > 0), 'data-drawer-navigation': String(navigation !== null) },
      navigation, children({ value: 0 }));
  },
}));
vi.mock('../features/sessions/DrawerMenu', () => ({ DrawerMenu: () => null }));
vi.mock('../ui/Glass', () => ({ Glass: ({ children }: { children: ReactNode }) => children }));
vi.mock('../features/tablet/SessionsBar', () => ({ SessionsBar: () => createElement('nav', { 'data-tablet-bar': true }) }));
vi.mock('../features/tablet/ContextPanel', () => ({ ContextPanel: () => createElement('aside', null, 'session-context') }));
vi.mock('../features/visual/store', () => ({ useVisual: () => ({ listing: null, error: null, loading: false }) }));
vi.mock('../ui/HangarMark', () => ({ HangarMark: () => null }));
vi.mock('../stores/tabletPrefs', () => {
  const useTabletPrefs = create(() => ({ placement: 'bottom', panelOpen: true,
    togglePanel: () => useTabletPrefs.setState(s => ({ panelOpen: !s.panelOpen })),
  }));
  return { useTabletPrefs };
});
vi.mock('../features/sessions/ServerSheet', () => ({ ServerSheet: () => null }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => children,
  useKeyboardState: (select: (s: { isVisible: boolean }) => boolean) =>
    useSyncExternalStore((listener) => {
      h.keyboardListeners.add(listener);
      return () => h.keyboardListeners.delete(listener);
    }, () => select({ isVisible: h.keyboardVisible })),
  KeyboardProvider: ({ children }: { children: ReactNode }) => children }));
vi.mock('../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../ui/EdgeButton', () => ({ EdgeButton: ({ children, onPress, accessibilityLabel }: { children: ReactNode; onPress: () => void; accessibilityLabel: string }) =>
  createElement('button', { onClick: onPress, 'aria-label': accessibilityLabel }, children) }));
vi.mock('../ui/WorkingMark', async () => ({ WorkingMarkPaused: (await import('react')).createContext(false), WorkingMark: () => null }));
vi.mock('../features/sessions/SessionAvatar', () => ({ SessionAvatar: () => null }));
vi.mock('../features/voice/LiveVoiceChatButton', () => ({ LiveVoiceChatButton: () => null }));
vi.mock('./BubbleActions', () => ({ pararTts: () => {} }));
vi.mock('./LoopChip', () => ({ LoopChip: () => null }));
vi.mock('./MessageList', () => ({ MessageList: ({ maxReading, floating, optionsSlot }: { maxReading?: number; floating?: ReactNode; optionsSlot?: ReactNode }) =>
  createElement('section', { 'data-max-reading': maxReading }, floating, optionsSlot) }));
vi.mock('./ComposerField', () => ({
  ComposerDock: ({ notices, children, onLayout }: { notices?: ReactNode; children: ReactNode; onLayout?: typeof h.dockLayout }) => {
    h.dockLayout = onLayout;
    return createElement(Fragment, null, notices, children);
  },
  ComposerViewport: ({ above, children }: { above?: ReactNode; children: ReactNode }) => createElement(Fragment, null, above, children),
}));
vi.mock('./Composer', () => ({ Composer: function DraftField({ roomy }: { roomy?: boolean }) {
  const [text, setText] = useState('');
  return createElement('textarea', { 'data-roomy': String(roomy), value: text, onInput: (e: React.FormEvent<HTMLTextAreaElement>) => setText(e.currentTarget.value) });
} }));
vi.mock('./ComposerStatusLine', () => ({ ComposerStatusLine: () => null }));
vi.mock('./OrqFooter', () => ({ OrqFooter: () => null }));
vi.mock('./TuiPill', () => ({ TuiPill: () => null }));
vi.mock('./RecarregarPill', () => ({ RecarregarPill: () => null }));
vi.mock('./MoreSheet', () => ({ MoreSheet: () => null }));
vi.mock('./DescriptionSheet', () => ({ DescriptionSheet: () => null }));
vi.mock('./PluginUi', () => ({ PluginUi: () => null }));
vi.mock('../stores/mods', () => ({ useMods: (select: (s: { visible: boolean }) => unknown) => select({ visible: false }) }));
vi.mock('../features/vault/VaultRequests', () => ({ SessionVaultRequests: () => null, VaultRequestSheet: () => null }));
vi.mock('../features/integrations/IntegrationRequests', () => ({ SessionIntegrationRequests: () => null, IntegrationRequestSheet: () => null }));
vi.mock('../features/whatsapp/OutboxRequests', () => ({ SessionOutboxRequests: () => null, OutboxRequestSheet: () => null }));
vi.mock('../features/pair/PairAccess', () => ({
  PairAccessChips: () => null, PairAccessRequestBanner: () => null, PairAccessNotices: () => null,
  PairGuestCard: ({ fallback }: { fallback: unknown }) => fallback,
}));
vi.mock('./AssistantBubble', () => ({ mkMarkdownStyle: () => ({}) }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: () => null }));
vi.mock('./SessionPickerSheet', () => ({ SessionPickerSheet: () => null }));
vi.mock('./PlanActions', () => ({ PlanActions: () => null }));
vi.mock('./ChatBody', async (original) => {
  const { ChatBody } = await original<typeof import('./ChatBody')>();
  return { ChatBody: function ObservedBody(props: ChatBodyProps) {
    const instance = useRef<number | null>(null);
    if (instance.current === null) instance.current = ++h.bodyMounts;
    return createElement('div', { 'data-body-instance': instance.current }, createElement(ChatBody, props));
  } };
});

import ChatScreen from '../../app/s/[server]/[name]/index';
import { ChatBody } from './ChatBody';
import { chatStore } from '../stores/chat';
import { DEMO_BASE_URL } from '../net/demo';
import { _resetAskDraftsForTests, saveAskDraft } from '../features/ask/askDraft';
import * as m from '@hangar/core/src/paraglide/messages';
import { useTabletPrefs } from '../stores/tabletPrefs';
import { useOpenSubagents } from '../stores/openSubagents';
import Layout from '../../app/_layout';

let root: Root;
let host: HTMLDivElement;
beforeEach(() => {
  vi.clearAllMocks();
  h.size = { width: 390, height: 844, scale: 1, fontScale: 1 };
  h.os = 'android';
  h.keyboardVisible = false;
  h.session.rename_suggestion = null;
  h.bodyMounts = 0;
  h.dockLayout = undefined;
  useTabletPrefs.setState({ panelOpen: true });
  host = document.createElement('div');
  root = createRoot(host);
});
afterEach(() => act(() => root.unmount()));

it.each([['android', false], ['ios', true]])('%s: a sugestão de nome com o teclado aberto fica à mostra = %s, e volta quando ele fecha', async (os, shownWhileTyping) => {
  h.os = os;
  h.session.rename_suggestion = 'novo-nome';
  const props: ChatBodyProps = { serverId: 'srv', name: 'chat', onBack: vi.fn(), deepStack: false };
  const title = () => host.querySelector(`[aria-label="${m.rename_suggest_title({ name: 'novo-nome' })}"]`);
  const render = () => act(async () => root.render(createElement(ChatBody, props)));
  await render();
  expect(title()).not.toBeNull();

  act(() => {
    h.keyboardVisible = true;
    for (const listener of h.keyboardListeners) listener();
  });
  expect(title() !== null).toBe(shownWhileTyping);

  act(() => {
    h.keyboardVisible = false;
    for (const listener of h.keyboardListeners) listener();
  });
  expect(title()).not.toBeNull();
});

it.each(['android', 'ios'])('%s: girar e estreitar a janela conserva o ChatBody, o rascunho e a conexão', async os => {
  h.os = os;
  await act(async () => root.render(createElement(Layout)));
  expect(host.querySelector('[data-body-instance]')).not.toBeNull();
  const instance = host.querySelector('[data-body-instance]')!.getAttribute('data-body-instance');
  const field = host.querySelector('textarea')!;
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(field, 'rascunho ao girar');
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(field.value).toBe('rascunho ao girar');
  for (const size of [{ width: 1180, height: 820 }, { width: 507, height: 820 }, { width: 820, height: 1180 }]) {
    h.size = { ...h.size, ...size };
    await act(async () => root.render(createElement(Layout)));
    const tablet = size.width === 1180;
    expect(host.querySelector('[data-tablet-bar]') !== null).toBe(tablet);
    expect(host.querySelectorAll('[data-tablet-bar]')).toHaveLength(tablet ? 1 : 0);
    expect(host.querySelector('[data-drawer-enabled]')!.getAttribute('data-drawer-enabled')).toBe(String(!tablet));
    expect(host.querySelector('[data-drawer-navigation]')!.getAttribute('data-drawer-navigation')).toBe(String(!tablet));
    expect(host.querySelector('[data-body-instance]')!.getAttribute('data-body-instance')).toBe(instance);
    expect(host.querySelector('textarea')).toBe(field);
    expect(host.querySelector('textarea')!.value).toBe('rascunho ao girar');
    expect(h.retain).toHaveBeenCalledTimes(1);
    expect(h.release).not.toHaveBeenCalled();
    expect(h.bodyMounts).toBe(1);
    expect(host.querySelectorAll('[data-wallpaper]')).toHaveLength(1);
  }
});

it('o campo usa a largura da conversa no tablet e preserva a edição quando o painel muda', async () => {
  h.size = { ...h.size, width: 900, height: 650 };
  await act(async () => root.render(createElement(ChatBody, {
    serverId: 'srv', name: 'chat', onBack: vi.fn(), deepStack: true, header: 'tablet',
  })));
  const field = host.querySelector('textarea')!;
  for (const [width, roomy] of [[620, true], [318, false], [360, true]] as const) {
    act(() => h.dockLayout!({ nativeEvent: { layout: { width, height: 120 } } }));
    expect(host.querySelector('textarea')).toBe(field);
    expect(field.dataset.roomy).toBe(String(roomy));
  }
});

it('cabeçalho de tablet troca a navegação pelo painel sem remontar o campo', async () => {
  const onTogglePanel = vi.fn();
  const onOpenMore = vi.fn();
  const props: ChatBodyProps = { serverId: 'srv', name: 'chat', onBack: vi.fn(), deepStack: true, onTogglePanel, onOpenMore };
  await act(async () => root.render(createElement(ChatBody, props)));
  const field = host.querySelector('textarea');
  expect(host.querySelector(`[aria-label="${m.chat_voltar_sessoes()}"]`)).not.toBeNull();
  expect(host.querySelector(`[aria-label="${m.ctx_painel_titulo()}"]`)).toBeNull();
  await act(async () => root.render(createElement(ChatBody, { ...props, header: 'tablet' })));
  const panel = host.querySelector<HTMLButtonElement>(`[aria-label="${m.ctx_painel_titulo()}"]`);
  expect(panel).not.toBeNull();
  expect(host.querySelector(`[aria-label="${m.chat_voltar_sessoes()}"]`)).toBeNull();
  expect(host.querySelector(`[aria-label="${m.chat_ir_inicio()}"]`)).toBeNull();
  act(() => panel!.click());
  act(() => host.querySelector<HTMLButtonElement>(`[aria-label="${m.navbar_mais_acoes()}"]`)!.click());
  expect(onTogglePanel).toHaveBeenCalledTimes(1);
  expect(onOpenMore).toHaveBeenCalledTimes(1);
  expect(host.querySelector('textarea')).toBe(field);
  expect(h.retain).toHaveBeenCalledTimes(1);
});

it('a rota transmite painel aberto e limita a leitura só ao fechar o painel no tablet', async () => {
  h.size = { ...h.size, width: 1180, height: 820 };
  await act(async () => root.render(createElement(Layout)));
  const panel = () => host.querySelector(`[aria-label="${m.ctx_painel_titulo()}"]`);
  expect(panel()?.getAttribute('aria-expanded')).toBe('true');
  expect(host.querySelector('section')?.getAttribute('data-max-reading')).toBeNull();
  act(() => (panel() as HTMLButtonElement).click());
  expect(panel()?.getAttribute('aria-expanded')).toBe('false');
  expect(host.querySelector('aside')).toBeNull();
  expect(host.querySelector('section')?.getAttribute('data-max-reading')).toBe('760');
  h.size = { ...h.size, width: 390, height: 844 };
  await act(async () => root.render(createElement(Layout)));
  expect(host.querySelector('section')?.getAttribute('data-max-reading')).toBeNull();
});

// A pergunta assíncrona do Codex espera com o turno rodando: o estado sem espera não a tira.
it.each([['antigravity', true], ['codex', false]])('%s: pergunta pendente com a folha fechada vira uma pílula sobre a conversa, que a reabre; estado sem espera a tira = %s', async (provider, idleHides) => {
  const chat = chatStore('srv', 'chat');
  const payload = { provider, interaction_id: 'p1',
    questions: [{ id: 'q1', header: '', question: 'Cor?', multiSelect: false, options: [{ label: 'Azul', description: '' }] },
      { id: 'q2', header: '', question: 'Fruta?', multiSelect: false, options: [{ label: 'Uva', description: '' }] }] };
  const props: ChatBodyProps = { serverId: 'srv', name: 'chat', onBack: vi.fn(), deepStack: false };
  const pill = () => host.querySelector<HTMLButtonElement>(`[aria-label="${m.ask_pilula_reabrir()}"]`);
  try {
    const waiting = { session: 'chat', state: 'awaiting_input' } as never;
    act(() => chat.use.setState({ askPayload: payload as never, askOpen: true, stateEvent: waiting }));
    await act(async () => root.render(createElement(ChatBody, props)));
    expect(pill()).toBeNull();
    saveAskDraft('srv/chat', payload as never, { step: 1, picks: [{ kind: 'option', indices: [0] }, { kind: 'option', indices: [] }] });
    act(() => chat.use.setState({ askOpen: false }));
    expect(pill()).not.toBeNull();
    expect(pill()!.closest('section')).not.toBeNull();
    expect(pill()!.textContent).toContain('2/2');
    expect(host.textContent).not.toContain(m.ask_perguntas());
    act(() => pill()!.click());
    expect(h.reopenAsk).toHaveBeenCalledTimes(1);
    // Respondida noutro aparelho com este fora do ar: o estado da reconexão já não espera nada.
    act(() => chat.use.setState({ stateEvent: { session: 'chat', state: 'idle' } as never }));
    expect(pill() === null).toBe(idleHides);
    act(() => chat.use.setState({ stateEvent: waiting }));
    expect(pill()).not.toBeNull();
    act(() => chat.use.setState({ askPayload: null }));
    expect(pill()).toBeNull();
  } finally {
    act(() => chat.use.setState({ askPayload: null, askOpen: false, stateEvent: { session: 'chat', state: 'idle' } as never }));
    _resetAskDraftsForTests();
  }
});

// Outra identidade no estado: a pergunta guardada ficou para trás (respondida noutro aparelho) e o pedido é outro.
it.each([['codex', 'p2', true, true], ['antigravity', 'p2', false, true], ['antigravity', null, true, true], ['antigravity', 'outro', true, false]])(
  '%s, estado com identidade %s: botões de opção à vista = %s, pílula = %s', async (provider, stateId, shown, pillShown) => {
  const chat = chatStore('srv', 'chat');
  const payload = { provider, interaction_id: 'p2',
    questions: [{ id: 'q1', header: '', question: 'Cor?', multiSelect: false, options: [{ label: 'Azul', description: '' }] }] };
  const props: ChatBodyProps = { serverId: 'srv', name: 'chat', onBack: vi.fn(), deepStack: false };
  try {
    act(() => chat.use.setState({ askPayload: payload as never, askOpen: false,
      stateEvent: { session: 'chat', state: 'awaiting_input', question: 'Rodar `ls`?', options: ['Permitir', 'Negar'], interaction_id: stateId } as never }));
    await act(async () => root.render(createElement(ChatBody, props)));
    expect(host.querySelector(`[aria-label="${m.ask_pilula_reabrir()}"]`) !== null).toBe(pillShown);
    expect([...host.querySelectorAll('button')].some(b => b.textContent?.includes('Permitir'))).toBe(shown);
  } finally {
    act(() => chat.use.setState({ askPayload: null, askOpen: false, stateEvent: { session: 'chat', state: 'idle' } as never }));
  }
});

it('o cartão da demonstração fecha a conversa, some com a pergunta aberta e não existe fora dela', async () => {
  const chat = chatStore('srv', 'chat');
  const props: ChatBodyProps = { serverId: 'srv', name: 'chat', onBack: vi.fn(), deepStack: false };
  const state = (event: object) => act(() => chat.use.setState({ stateEvent: { session: 'chat', ...event } as never }));
  try {
    await act(async () => root.render(createElement(ChatBody, props)));
    expect(host.textContent).not.toContain(m.demo_done_title());

    h.server.baseUrl = DEMO_BASE_URL;
    await act(async () => root.render(createElement(ChatBody, { ...props, onBack: vi.fn() })));
    expect(host.textContent).toContain(m.demo_done_title());
    state({ state: 'working' });
    expect(host.textContent).toContain(m.demo_example_title());
    state({ state: 'awaiting_input', question: 'Posso rodar os testes?', options: ['Permitir', 'Negar'], interaction_id: 'x' });
    expect(host.textContent).not.toContain(m.demo_done_title());
    expect(host.textContent).not.toContain(m.demo_example_title());
  } finally {
    delete h.server.baseUrl;
    state({ state: 'idle' });
  }
});

it('a recusa do plano fica no cartão e não passa ao próximo pedido', async () => {
  const chat = chatStore('srv', 'chat');
  const waiting = {
    session: 'chat', state: 'awaiting_input' as const, headless: true, question: 'plan',
    options: ['Aprovar plano', 'Continuar planejando', 'Tell Claude what to change'],
    claude_plan_pending: { plan: '# Plano', tool_use_id: 'same', path: null },
  };
  try {
    act(() => chat.use.setState({ stateEvent: { ...waiting, interaction_id: 'a' } }));
    await act(async () => root.render(createElement(ChatBody, { serverId: 'srv', name: 'chat', onBack: vi.fn(), deepStack: false })));
    h.selectOption.mockRejectedValueOnce(new Error('409: pedido-recusado'));
    const keep = host.querySelector<HTMLButtonElement>(`[aria-label="${m.native_plan_review_keep()}"]`)!;
    await act(async () => keep.click());
    expect(host.querySelector('[role="alert"]')?.textContent).toBe('pedido-recusado');
    act(() => chat.use.setState({ stateEvent: { ...waiting, interaction_id: 'b' } }));
    expect(host.textContent).not.toContain('pedido-recusado');
  } finally {
    act(() => chat.use.setState({ stateEvent: { session: 'chat', state: 'idle' } }));
  }
});

it('o subagente à parte que para de escrever sai da conta quando a gaveta o daria por silencioso', async () => {
  vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
  const at = new Date().toISOString();
  h.session.subagents_running = 1;
  h.subagents = [{ agentId: 'a1', agentType: null, prompt: null, startedAt: at, updatedAt: at, mtime: Date.parse(at) / 1000,
    toolCalls: 0, tools: [], recent: [], lastText: '' }];
  const count = () => useOpenSubagents.getState().byKey['srv::chat']?.at(-1)?.open.count;
  try {
    await act(async () => root.render(createElement(ChatBody, { serverId: 'srv', name: 'chat', onBack: vi.fn(), deepStack: false })));
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    expect(count()).toBe(1);
    // Mesma leitura do disco a cada 5 s: só o relógio vira o subagente.
    await act(async () => { await vi.advanceTimersByTimeAsync(10 * 60_000 + 20_000); });
    expect(count()).toBe(0);
  } finally {
    h.session.subagents_running = 0;
    h.subagents = [];
    vi.useRealTimers();
  }
});
