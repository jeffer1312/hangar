// @vitest-environment happy-dom
import { act, createElement, useImperativeHandle, type ComponentType, type ReactNode, type Ref } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vitest';
import { assistantLookColors, configureApi, definirSemPrazo, _limparEsfriamentoParaTestes } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';
import { _resetDiagForTests } from '../../../../packages/core/src/diag';
import * as m from '@hangar/core/src/paraglide/messages';

type List = { onScrollToIndexFailed?: (info: { index: number; averageItemLength: number }) => void; onContentSizeChange?: () => void; onScrollBeginDrag?: () => void };
type Leave = (event: { data: { action: { type: string } } }) => void;
const h = vi.hoisted(() => ({ push: vi.fn(), back: vi.fn(), replace: vi.fn(), dispatch: vi.fn(), params: {} as Record<string, string>, held: null as Leave | null,
  sheetClosed: null as (() => void) | null, scrollToIndex: vi.fn(), list: {} as List, markdownStyles: new Map<string, Record<string, { fontSize?: number; color?: string }> | undefined>() }));
vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return { ...native, FlatList: ({ ref, ...props }: { ref?: Ref<unknown> } & List) => {
    h.list = props;
    useImperativeHandle(ref, () => ({ scrollToIndex: h.scrollToIndex, scrollToOffset: () => {} }));
    return createElement(native.FlatList as unknown as ComponentType<object>, props);
  } };
});
vi.mock('expo-router', () => ({ useRouter: () => ({ push: h.push, back: h.back, replace: h.replace, canGoBack: () => true }), useLocalSearchParams: () => h.params, useIsFocused: () => true,
  useNavigation: () => ({ dispatch: h.dispatch }), router: { push: h.push } }));
// O gesto do iOS e o voltar do Android: `held` é quem os segura.
vi.mock('expo-router/react-navigation', () => ({ usePreventRemove: (on: boolean, leave: Leave) => { h.held = on ? leave : null; }, useIsFocused: () => true, useHeaderHeight: () => 64 }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: vi.fn() } }));
// `sheetClosed`: a folha nativa terminou de sair da tela; o teste diz quando.
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children, open, onDismiss }: { children: ReactNode; open?: boolean; onDismiss?: () => void }) => {
  if (open) h.sheetClosed = onDismiss ?? null;
  return open ? createElement('section', null, children) : null;
} }));
vi.mock('@react-native-menu/menu', () => ({ MenuView: ({ children }: { children: ReactNode }) => children }));
// Módulos nativos que o compositor e as bolhas reais puxam; aqui não importam.
// A abertura do Assistente já vista: a conversa aparece direto.
vi.mock('./AssistantIntro', () => ({ AssistantIntro: () => null, introSeen: () => true }));
vi.mock('expo-blur', async () => { const { View } = await import('react-native'); return { BlurTargetView: View, BlurView: View }; });
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('expo-linear-gradient', async () => ({ LinearGradient: (await import('react-native')).View }));
vi.mock('expo-clipboard', () => ({}));
vi.mock('expo-audio', () => ({ createAudioPlayer: vi.fn() }));
// A galeria e a câmera do aparelho.
const picker = vi.hoisted(() => ({ launchImageLibraryAsync: vi.fn(), launchCameraAsync: vi.fn(), requestCameraPermissionsAsync: async () => ({ granted: true }),
  UIImagePickerControllerQualityType: { Medium: 1 }, UIImagePickerPreferredAssetRepresentationMode: { Compatible: 'compatible' } }));
vi.mock('expo-image-picker', () => picker);
vi.mock('expo-document-picker', () => ({}));
vi.mock('../../stores/prefs', () => ({ prefs: { getBoolean: () => undefined, getString: () => undefined, set: () => {} } }));
vi.mock('../ditado/ditadoEstiloStore', () => ({ dictationStyleStore: () => ({ getState: () => ({ pronto: false }) }) }));
vi.mock('../ditado/EstiloPill', () => ({ DictationStyleMenu: () => null, useDictationStyleLabel: () => 'estilo' }));
// O microfone do aparelho: tocar grava, tocar de novo entrega o áudio.
vi.mock('../ditado/useDitado', async () => {
  const { useState } = await import('react');
  return { useDitado: ({ onFim }: { onFim: (file: File, motivo: string, uri: string, stop: { stoppedAt: number; fileAt: number }) => void }) => {
    const [gravando, setGravando] = useState(false);
    return { gravando, rms: { value: 0 }, iniciar: async () => setGravando(true), parar: async () => {
      setGravando(false);
      onFim(new File(['audio'], 'fala.m4a', { type: 'audio/mp4' }), 'botao', 'file:///fala.m4a', { stoppedAt: 0, fileAt: 0 });
    } };
  } };
});
// A folha do + com os seletores do aparelho; escolher devolve um anexo fixo.
vi.mock('../../ui/AttachSheet', () => ({ AttachSheet: ({ open, onPick, onClose }: { open: boolean; onPick: (a: unknown) => void; onClose: () => void }) => open
  ? createElement('div', null,
    createElement('button', { 'aria-label': 'pick-image', onClick: () => { onPick({ uri: 'file:///foto.png', name: 'foto.png', mime: 'image/png', kind: 'image', size: 10 }); onClose(); } }),
    createElement('button', { 'aria-label': 'pick-file', onClick: () => { onPick({ uri: 'file:///notas.zip', name: 'notas.zip', mime: 'application/zip', kind: 'file', size: 20 }); onClose(); } }),
    createElement('button', { 'aria-label': 'pick-pdf', onClick: () => { onPick({ uri: 'file:///relatorio.pdf', name: 'relatorio.pdf', mime: 'application/pdf', kind: 'file', size: 30 }); onClose(); } }))
  : null }));
// A cópia do anexo na pasta do app: o caminho troca de pasta, como o `retainDraftAttachment` de verdade.
const copies = vi.hoisted(() => ({ removed: [] as string[] }));
vi.mock('../../chat/draftAttachments', () => ({
  retainDraftAttachment: async (a: { uri: string }) => ({ ...a, uri: a.uri.replace('file:///', 'file:///copias/') }),
  removeDraftAttachment: (uri: string) => { copies.removed.push(uri); },
}));
// O envio nativo lê o arquivo do disco; aqui vai pelo mesmo fetch falso, com o caminho no corpo.
vi.mock('../../net/uploadFromDisk', () => ({
  sendFromDisk: (uri: string) => (url: string, init?: RequestInit) => globalThis.fetch(url, { ...init, body: uri }),
  diskFileSize: async () => 4096,
  diskUpload: async ({ uri, mime, size }: { uri: string; mime: string; size?: number }) =>
    ({ type: mime, size, send: (url: string, init?: RequestInit) => globalThis.fetch(url, { ...init, body: uri }) }),
}));
vi.mock('react-native-keyboard-controller', async () => ({ KeyboardAvoidingView: (await import('react-native')).View }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown, markdownStyle }: { markdown: string; markdownStyle?: Record<string, { fontSize?: number; color?: string }> }) => {
  h.markdownStyles.set(markdown, markdownStyle);
  return createElement('article', null, markdown);
} }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({}),
  mkMutedMarkdownStyle: (t: { tokens: { accent: { base: string } } }) => ({ code: { color: t.tokens.accent.base } }),
  AssistantBubble: ({ text }: { text: string }) => createElement('article', null, text) }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../machines/parts', () => ({ Notice: ({ text }: { text: string }) => (text ? createElement('p', { role: 'alert' }, text) : null) }));
vi.mock('../scheduledTasks/TaskRow', () => ({ taskWeekdays: () => ['dom', 'seg', 'ter', 'qua', 'qui', 'sex', 'sáb'] }));
vi.mock('../../stores/sessions', () => {
  const state = { retain: () => () => {}, rows: [], byServer: [], byServerRecord: {}, tags: {} };
  return { useSessions: Object.assign((pick: (s: typeof state) => unknown) => pick(state), { getState: () => state }) };
});
const ids = vi.hoisted(() => ({ map: new Map<string, string>(), loading: new Set<string>() }));
vi.mock('../pair/identities', () => ({ useIdentities: () => ({ identities: ids.map, loading: ids.loading }) }));
vi.mock('../../stores/servers', async () => {
  const { create } = await import('zustand');
  const useServers = create(() => ({ ready: true, servers: [] as { id: string; label: string; baseUrl: string; token: string }[], activeId: null as string | null }));
  return { useServers };
});

import { Alert, Linking } from 'react-native';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { toast } from '../../ui/Toast';
import { AssistantScreen, watchAssistantServers } from './AssistantScreen';
import { createAttachmentSlot } from '../attachments/composerAttachments';
import { pendingWhen } from './page';
import { useInbox } from './inbox';
import { useAssistantLook } from './look';
import { useLookUndos } from './lookChange';
import { usePersonality } from './personality';
import { applyAssistantEvent, patchAssistantDraft, useAssistantLive, useAssistantSnapshot } from './model';
import { useSuggestionState } from './suggestionState';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' };
const note = { id: 'note', label: 'Notebook', baseUrl: 'https://note.test', token: 'note' };
const settings = { enabled: true, beta: true, configured: true, times: ['08:00'], weekdays: [1, 2, 3, 4, 5], model: 'sonnet', notes: [],
  instructions: '', excluded_integrations: [] };
const action = { id: 'k2', type: 'action', state: 'open', error: null, integration: 'Slack', tool: 'send_message', arguments: {}, preview: 'text: "Olho hoje à tarde."', config_fingerprint: 'f' };
const task = { id: 'k1', type: 'task', state: 'open', error: null, title: 'Revisar o PR', context: 'O Ciclano pediu.', cwd: '/p/hangar', provider: 'claude', links: [] };
const at = '2026-12-15T11:00:00Z';
const base = [
  { id: 'm1', at, round: 'r1', kind: 'assistant', text: 'Bom **dia**', card: null },
  { id: 'm2', at, round: 'r1', kind: 'quiet', text: '', card: null },
  { id: 'm3', at, round: 'r-velha', kind: 'quiet', text: '', card: null },
  { id: 'm4', at, round: 'r2', kind: 'assistant', text: '', card: task },
  { id: 'm5', at, round: 'r2', kind: 'assistant', text: '', card: action },
];
let root: Root;
let host: HTMLDivElement;
let fetchMock: MockInstance<typeof globalThis.fetch>;
type Integration = { id: string; name: string; logo: string | null; status: string; readable: boolean };
let status: { settings: typeof settings; machine: string; running: boolean; next_run_at: string | null; integrations: Integration[] };
let messages: unknown[];
let routes: Record<string, (init?: RequestInit, url?: URL) => Response | Promise<Response>>;
const json = (value: unknown, code = 200) => new Response(JSON.stringify(value), { status: code });
const calls = (path: string, method = 'GET') => fetchMock.mock.calls.filter(([url, init]) => new URL(String(url)).pathname === path && (init?.method ?? 'GET') === method);

beforeEach(() => {
  _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); _resetDiagForTests();
  h.push.mockReset(); h.back.mockReset(); h.replace.mockReset(); h.dispatch.mockReset(); h.scrollToIndex.mockReset(); h.params = {}; h.held = null; h.sheetClosed = null; h.markdownStyles.clear();
  picker.launchImageLibraryAsync.mockReset(); picker.launchCameraAsync.mockReset();
  useSessions.getState().rows = []; useSessions.getState().byServer = []; copies.removed = []; ids.map = new Map(); ids.loading = new Set();
  useAssistantLive.setState({ byServer: {} });
  useAssistantLook.setState({ owner: null, byServer: {} });
  useLookUndos.setState({}, true);
  usePersonality.setState({}, true);
  useAssistantSnapshot.setState({ place: null, chats: {}, drafts: {}, draftFiles: new Map(), pendings: {} });
  useSuggestionState.setState({ edits: {}, targets: {}, newSession: {}, launch: {}, created: {}, sheet: null });
  useInbox.setState({ rows: {}, batches: [], settled: {}, sending: {}, written: {}, decided: {}, shown: [] });
  useServers.setState({ servers: [casa], activeId: 'casa' });
  configureApi({ getBaseUrl: () => casa.baseUrl, getToken: () => casa.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  // O Assistente lê o Slack; o Gmail está conectado mas sem ferramenta de leitura.
  status = { settings, machine: 'jefferson-pc', running: false, next_run_at: null, integrations: [
    { id: 'slack', name: 'Slack', logo: 'slack', status: 'connected', readable: true },
    { id: 'google-gmail', name: 'Gmail', logo: 'gmail', status: 'connected', readable: false },
  ] };
  messages = base;
  routes = {
    'GET /api/assistant': () => json(status),
    'GET /api/assistant/messages': () => json({ messages }),
    'GET /api/assistant/rounds/r1': () => json({ id: 'r1', trigger: 'schedule', since: null, started_at: at, finished_at: at, status: 'done', account: null,
      calls: [{ tool: 'search_messages', arguments: { query: 'to:me' } }] }),
    'GET /api/assistant/rounds/r-velha': () => json({ detail: { code: 'assistant_not_found', msg: 'A rodada não existe.' } }, 404),
    // O que a frase do cartão de sugestão lê da máquina para os nomes de modelo e conta.
    'GET /api/model-options': () => json({ kind: 'picker', reduced: false, models: [] }),
    'GET /api/claude-configs': () => json([{ path: '/h/.claude-x', label: 'Felizardo', active: true }]),
    'GET /api/cotas': () => json([]),
    'GET /api/client-api': () => json({ api: 59 }),
    'POST /api/assistant/seen': () => json({
      seen_seq: 1,
      open_cards: useAssistantLive.getState().byServer[casa.id]?.openCards ?? 0,
      unseen_cards: 0,
    }),
  };
  fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
    // `MÉTODO host/caminho` responde só por aquela máquina; sem host, por todas.
    const method = init?.method ?? 'GET';
    const target = new URL(String(url));
    const route = routes[`${method} ${target.host}${target.pathname}`] ?? routes[`${method} ${target.pathname}`];
    // O tempo do ditado vai para o diário da máquina; aqui não importa.
    if (!route && target.pathname.startsWith('/api/diag')) return new Response(null, { status: 204 });
    if (!route) throw new Error(`Rota inesperada: ${method} ${String(url)}`);
    return route(init, target);
  });
  host = document.createElement('div'); root = createRoot(host);
});
afterEach(async () => { vi.useRealTimers(); await act(async () => root.unmount()); vi.restoreAllMocks(); definirSemPrazo(() => false); _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); _resetDiagForTests(); });

const mount = () => act(async () => { root.render(createElement(AssistantScreen)); });
// Espera pela condição: as leituras passam pelo fetch falso, que responde na hora.
const until = (check: () => void) => act(async () => { await vi.waitFor(check); });
const button = (label: string) => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label') === label || b.textContent === label);
// O Dispensar do cartão solto: o nome falado é o texto da tela, e o que ele faz vai na dica.
const dismissButton = () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-description') === m.assistant_suggest_dismiss());
const opened = () => until(() => expect(host.textContent).toContain('Revisar o PR'));
const opened_ = opened;

it('abre a conversa da máquina dona com cabeçalho, markdown, linha "nada novo" e cartões', async () => {
  await mount(); await opened();
  await until(() => expect(host.textContent).toContain('Slack'));
  expect(host.textContent).toContain('jefferson-pc');
  expect(host.textContent).not.toContain('Gmail');
  expect(host.querySelector('article')?.textContent).toBe('Bom **dia**');
  expect(host.textContent).toContain('text: "Olho hoje à tarde."');
  expect(host.textContent).toContain(m.assistant_approve());
});

it('a linha "nada novo" mostra as chamadas da rodada; rodada apagada mostra só o aviso', async () => {
  await mount(); await opened();
  const quiet = [...host.querySelectorAll<HTMLButtonElement>('button')].filter((b) => b.textContent?.includes(m.assistant_quiet_show()));
  expect(quiet).toHaveLength(2);
  // A lista invertida põe a rodada mais nova antes no DOM: abre as duas, sem depender da ordem.
  await act(async () => { quiet[0].click(); quiet[1].click(); });
  await until(() => expect(host.textContent).toContain('search_messages({"query":"to:me"})'));
  await until(() => expect(host.textContent).toContain(m.assistant_round_gone()));
});

it('a rodada com passos mostra "O que ele conferiu" e o resultado; as chamadas cruas só nos detalhes técnicos', async () => {
  messages = [base[1]];
  routes['GET /api/assistant/rounds/r1'] = () => json({ id: 'r1', trigger: 'schedule', since: null, started_at: at, finished_at: at, status: 'done', account: null,
    calls: [{ tool: 'search_messages', arguments: { query: 'to:me' } }],
    steps: [{ app: 'slack', title: 'Mensagens no Slack para você', detail: 'desde 15/12' }, { app: 'hangar', title: 'Sessões abertas', detail: null }] });
  await mount();
  const quiet = () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.includes(m.assistant_quiet_show()));
  await until(() => expect(quiet()).toBeTruthy());
  await act(async () => { quiet()!.click(); });
  await until(() => expect(host.textContent).toContain('Mensagens no Slack para você'));
  expect(host.textContent).toContain(m.assistant_round_checked());
  expect(host.textContent).toContain('desde 15/12');
  expect(host.textContent).toContain('Sessões abertas');
  expect(host.textContent).toContain(m.assistant_round_quiet_result());
  expect(host.textContent).not.toContain('search_messages(');
  await act(async () => { button(m.assistant_round_technical())!.click(); });
  expect(host.textContent).toContain('search_messages({"query":"to:me"})');
});

it('com pendência aberta a rodada não diz "Nada pedindo você"', async () => {
  messages = [{ ...base[1], open_pendings: 2 }];
  routes['GET /api/assistant/rounds/r1'] = () => json({ id: 'r1', trigger: 'schedule', since: null, started_at: at, finished_at: at, status: 'done', account: null,
    calls: [], steps: [{ app: 'hangar', title: 'Sessões abertas', detail: null }] });
  await mount();
  const quiet = () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.includes(m.assistant_quiet_show()));
  await until(() => expect(quiet()).toBeTruthy());
  await act(async () => { quiet()!.click(); });
  await until(() => expect(host.textContent).toContain('Sessões abertas'));
  expect(host.textContent).not.toContain(m.assistant_round_quiet_result());
});

it('aprovar troca o cartão pelo estado devolvido; ocultar cartão que já não está aberto relê a conversa sem erro', async () => {
  const other = { ...action, id: 'k6', preview: 'text: "Outro."' };
  messages = [...base, { id: 'm6', at, round: 'r2', kind: 'assistant', text: '', card: other }];
  routes['POST /api/assistant/cards/k2/approve'] = () => json({ ...action, state: 'sent' });
  routes['POST /api/assistant/cards/k6/hide'] = () => json({ detail: { code: 'assistant_card_not_open', msg: 'x' } }, 409);
  await mount(); await opened();
  // Dois cartões de ação na tela: o Aprovar é o do k2.
  const approveK2 = [...host.querySelectorAll<HTMLButtonElement>('button')].filter((b) => b.getAttribute('aria-label') === m.assistant_approve() || b.textContent === m.assistant_approve())
    .find((b) => {
      let el: HTMLElement | null = b;
      while (el && !/Olho hoje|Outro\./.test(el.textContent ?? '')) el = el.parentElement;
      return !!el?.textContent?.includes('Olho hoje') && !el.textContent.includes('Outro.');
    });
  await act(async () => approveK2!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_state_sent()));
  messages = [{ id: 'm6', at, round: 'r2', kind: 'assistant', text: '', card: { ...other, state: 'hidden' } }];
  await act(async () => button(m.assistant_hide())!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_state_hidden()));
  expect(host.querySelector('[role="alert"]')).toBeNull();
});

it('cartão com a integração reconfigurada avisa e não marca nada', async () => {
  routes['POST /api/assistant/cards/k2/approve'] = () => json({ detail: { code: 'assistant_card_stale', msg: 'x' } }, 409);
  await mount(); await opened();
  await act(async () => button(m.assistant_approve())!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_card_stale()));
});

it('Iniciar cria a sessão direto no servidor dono e marca o cartão com a conta que abriu de fato', async () => {
  const opened = { machine: null, cwd: '/p/hangar', provider: 'claude', model: null, effort: null, account: '/h/.claude-x', account_auto: true };
  routes['POST /api/sessions'] = (init) => json({ name: JSON.parse(String(init?.body)).name, cwd: '/p/hangar', provider: 'claude', conta: 'claude:/h/.claude-x', state: 'working' });
  routes['POST /api/assistant/cards/k1/start'] = () => json({ ...task, state: 'started', session: 'hangar', opened });
  await mount(); await opened_();
  await act(async () => button(m.assistant_start())!.click());
  await until(() => expect(calls('/api/assistant/cards/k1/start', 'POST')).toHaveLength(1));
  expect(h.push).not.toHaveBeenCalledWith('/assistant-start');
  const body = JSON.parse(String(calls('/api/sessions', 'POST')[0][1]?.body));
  expect(body).toMatchObject({ name: 'hangar', cwd: '/p/hangar', provider: 'claude', initial_prompt: 'Revisar o PR\n\nO Ciclano pediu.' });
  // Conta automática e a própria máquina: nada de conta nem de máquina no pedido.
  expect(body).not.toHaveProperty('config_dir');
  expect(body).not.toHaveProperty('machine');
  expect(JSON.parse(String(calls('/api/assistant/cards/k1/start', 'POST')[0][1]?.body))).toEqual({ session: 'hangar', opened });
  await until(() => expect(button(m.assistant_start())).toBeUndefined());
  // A conta real aparece com a marca de automática.
  await until(() => expect(host.textContent).toContain(`Felizardo · ${m.assistant_suggest_auto()}`));
  expect(host.textContent).toContain(m.assistant_suggest_count_none());
});

it('Iniciar que falha mostra o erro no cartão e não marca nada', async () => {
  routes['POST /api/sessions'] = () => json({ detail: { code: 'boom', msg: 'a pasta não existe' } }, 400);
  await mount(); await opened_();
  await act(async () => button(m.assistant_start())!.click());
  await until(() => expect(host.querySelector('[role="alert"]')?.textContent).toContain('a pasta não existe'));
  expect(calls('/api/assistant/cards/k1/start', 'POST')).toHaveLength(0);
  expect(button(m.assistant_start())).toBeTruthy();
});

it('a ação do Hangar para aprovar se lê como frase, sem os argumentos crus', async () => {
  const hangar = { ...action, id: 'k9', integration: 'Hangar', tool: 'send', arguments: { alvo: 'redesign', texto: 'Acompanhe o CI' },
    preview: 'Recado para redesign:\n\nAcompanhe o CI' };
  messages = [{ id: 'h1', at, round: 'r1', kind: 'assistant', text: '', card: hangar }];
  await mount();
  await until(() => expect(host.textContent).toContain('Recado para redesign'));
  expect(host.textContent).toContain('Acompanhe o CI');
  expect(host.textContent).not.toContain('Recado para redesign:');
  expect(host.textContent).not.toContain(m.assistant_action_tag({ integration: 'Hangar', tool: 'send' }));
});

it('a ação feita direto vira cartão com o alvo, a citação e o atalho; a que falhou diz o motivo', async () => {
  messages = [
    { id: 'd1', at, round: 'r1', kind: 'system', text: 'texto-antigo-1', card: null,
      done: { kind: 'send', target: 'revisar-pr', text: 'Pode revisar o cartão?', session: 'revisar-pr' } },
    { id: 'd2', at, round: 'r1', kind: 'system', text: 'texto-antigo-2', card: null,
      done: { kind: 'close_session', target: 'velha', failed: 'a sessão velha não existe' } },
    { id: 'd3', at, round: 'r1', kind: 'system', text: 'texto-antigo-3', card: null,
      done: { kind: 'message', app: 'Slack', target: 'Rafael', text: 'Mando na quinta', uncertain: 'a resposta não veio' } },
    { id: 'd4', at, round: 'r1', kind: 'system', text: 'texto-antigo-4', card: null, done: { kind: 'close_session', target: 'sem-motivo', failed: '' } },
  ];
  await mount();
  await until(() => expect(host.textContent).toContain(m.assistant_done_send({ target: 'revisar-pr' })));
  expect(host.textContent).toContain('Pode revisar o cartão?');
  expect(host.textContent).toContain(m.assistant_done_close_session_failed({ target: 'velha' }));
  expect(host.textContent).toContain('a sessão velha não existe');
  // Sem resposta do envio é "talvez", com o pedido para conferir antes de repetir; falha sem texto continua falha.
  expect(host.textContent).toContain(m.assistant_done_message_uncertain({ app: 'Slack', target: 'Rafael' }));
  expect(host.textContent).toContain(m.assistant_done_uncertain_hint());
  expect(host.textContent).toContain(m.assistant_done_close_session_failed({ target: 'sem-motivo' }));
  expect(host.textContent).not.toContain('texto-antigo');
  // Só a feita tem atalho: a que falhou não leva a uma sessão que não abriu.
  expect(buttons(m.assistant_open_session())).toHaveLength(1);
  await act(async () => button(m.assistant_open_session())!.click());
  expect(h.push).toHaveBeenCalledWith('/s/casa/revisar-pr');
});

it('o cartão do Help mostra o que vai para a PM, edita título e descrição, e a PM criada abre no Help', async () => {
  const pm = { id: 'k9', type: 'action', state: 'open', error: null, integration: 'Hangar', tool: 'help_create', config_fingerprint: 'Hangar',
    arguments: { titulo: 'Som no iOS', body: 'Não toca.', tipo: 'Bug', responsavel: 'triagem', sem_versao: true, equipe: 'Mobile' },
    preview: 'Criar PM no Help: Som no iOS' };
  messages = [
    { id: 'h9', at, round: 'r1', kind: 'assistant', text: '', card: pm },
    { id: 'd9', at, round: 'r1', kind: 'system', text: 'PM criada no Help: ABC-123', card: null,
      done: { kind: 'help_create', target: 'ABC-123', text: 'Som no iOS', url: 'https://help.example.com/pm/ABC-123' } },
    // Endereço que não é https não vira atalho; o prazo estourado diz "sem confirmação" e manda conferir no Help.
    { id: 'd10', at, round: 'r1', kind: 'system', text: 'Comentário na ABC-7 do Help', card: null,
      done: { kind: 'help_comment', target: 'ABC-7', text: 'Feito', url: 'javascript:alert(1)' } },
    { id: 'd11', at, round: 'r1', kind: 'system', text: 'Não confirmado (PM criada no Help)', card: null,
      done: { kind: 'help_create', text: 'Outra', uncertain: 'o ppc não respondeu em 90 s' } },
  ];
  routes['POST /api/assistant/cards/k9/edit'] = (init) => {
    const { text, title } = JSON.parse(String(init?.body));
    return json({ ...pm, arguments: { ...pm.arguments, titulo: title, body: text } });
  };
  const open = vi.spyOn(Linking, 'openURL').mockResolvedValue(true);
  await mount();
  await until(() => expect(host.textContent).toContain(m.assistant_help_title()));
  expect(host.textContent).toContain(m.assistant_help_triage());
  expect(host.textContent).toContain(m.assistant_help_no_version());
  expect(host.textContent).toContain('Mobile');
  expect(host.textContent).toContain(m.assistant_done_help_create_uncertain());
  expect(host.textContent).toContain(m.assistant_done_help_uncertain_hint());
  expect(buttons(m.assistant_done_open_help())).toHaveLength(1);
  expect(host.textContent).toContain('Não toca.');
  await act(async () => button(m.assistant_help_edit())!.click());
  const title = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_help_title_field()}"]`)!;
  const body = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_help_body()}"]`)!;
  expect([title.value, body.value]).toEqual(['Som no iOS', 'Não toca.']);
  await act(async () => {
    title.value = 'Som de entrada no iOS'; title.dispatchEvent(new Event('input', { bubbles: true }));
    body.value = 'Não toca no iOS 18.'; body.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await act(async () => button(m.assistant_help_save())!.click());
  await until(() => expect(host.textContent).toContain('Som de entrada no iOS'));
  expect(calls('/api/assistant/cards/k9/edit', 'POST').map(([, init]) => JSON.parse(String(init?.body))))
    .toEqual([{ text: 'Não toca no iOS 18.', title: 'Som de entrada no iOS' }]);
  expect(host.textContent).toContain(m.assistant_done_help_create({ target: 'ABC-123' }));
  await act(async () => button(m.assistant_done_open_help())!.click());
  expect(open).toHaveBeenCalledWith('https://help.example.com/pm/ABC-123');
});

it('descartar some com o cartão, conta e avisa; o Desfazer devolve', async () => {
  routes['POST /api/assistant/cards/k1/dismiss'] = () => json({ ...task, state: 'hidden', dismissed: 'later' });
  routes['POST /api/assistant/cards/k1/restore'] = () => json(task);
  await mount(); await opened_();
  expect(host.textContent).toContain(m.assistant_suggest_count_one());
  expect(dismissButton()!.getAttribute('aria-label')).toBe(m.assistant_suggest_dismiss_action());
  await act(async () => dismissButton()!.click());
  const later = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.startsWith(m.assistant_suggest_dismiss_later()));
  // Os itens do descarte fazem uma ação: são botões, não opções de escolha.
  expect(later!.getAttribute('role')).toBe('button');
  await act(async () => later!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_toast_later()));
  const dismissed = JSON.parse(String(calls('/api/assistant/cards/k1/dismiss', 'POST')[0][1]?.body));
  expect(dismissed).toEqual({ reason: 'later', dismissal: expect.stringMatching(/^[A-Za-z0-9_-]{1,64}$/) });
  expect(host.textContent).toContain(m.assistant_suggest_count_none());
  // Até a volta confirmar, o cartão segue oculto: nada de Iniciar contra um cartão que o servidor ainda tem descartado.
  let release!: () => void;
  routes['POST /api/assistant/cards/k1/restore'] = () => new Promise<Response>((resolve) => { release = () => resolve(json(task)); });
  await act(async () => button(m.assistant_suggest_undo())!.click());
  await until(() => expect(calls('/api/assistant/cards/k1/restore', 'POST')).toHaveLength(1));
  expect(JSON.parse(String(calls('/api/assistant/cards/k1/restore', 'POST')[0][1]?.body))).toEqual({ dismissal: dismissed.dismissal });
  expect(host.textContent).toContain(m.assistant_suggest_count_none());
  expect(button(m.assistant_start())).toBeUndefined();
  await act(async () => release());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_count_one()));
  expect(button(m.assistant_start())).toBeTruthy();
  expect(host.textContent).not.toContain(m.assistant_suggest_toast_later());
});

it('Iniciar cuja marcação falha diz qual sessão abriu, e o próximo Iniciar só marca, sem criar outra', async () => {
  routes['POST /api/sessions'] = (init) => json({ name: JSON.parse(String(init?.body)).name, cwd: '/p/hangar', provider: 'claude', conta: 'claude:/h/.claude-x', state: 'working' });
  let fail = true;
  routes['POST /api/assistant/cards/k1/start'] = () => (fail ? json({ detail: { code: 'boom', msg: 'x' } }, 409) : json({ ...task, state: 'started', session: 'hangar' }));
  await mount(); await opened_();
  await act(async () => button(m.assistant_start())!.click());
  const prefix = m.assistant_suggest_start_failed({ session: 'hangar', error: '@@' }).split('@@')[0];
  await until(() => expect(host.querySelector('[role="alert"]')?.textContent?.startsWith(prefix)).toBe(true));
  // A sessão já nasceu: a frase mostra o que abriu e não se troca, porque o próximo Iniciar só marca.
  expect(button(m.assistant_suggest_token_folder({ value: '/p/hangar' }))).toBeUndefined();
  expect(host.querySelector(`[aria-label="${m.assistant_suggest_token_folder({ value: '/p/hangar' })}"]`)).toBeTruthy();
  expect(button(m.assistant_suggest_reset())).toBeUndefined();
  fail = false;
  await act(async () => button(m.assistant_start())!.click());
  await until(() => expect(button(m.assistant_start())).toBeUndefined());
  expect(calls('/api/sessions', 'POST')).toHaveLength(1);
  const starts = calls('/api/assistant/cards/k1/start', 'POST').map(([, init]) => JSON.parse(String(init?.body)).session);
  expect(starts).toEqual(['hangar', 'hangar']);
});

it('o X de descartar fica desabilitado enquanto o Iniciar corre', async () => {
  let release!: () => void;
  routes['POST /api/sessions'] = (init) => new Promise<Response>((resolve) => {
    release = () => resolve(json({ name: JSON.parse(String(init?.body)).name, cwd: '/p/hangar', provider: 'claude', conta: 'claude:/h/.claude-x', state: 'working' }));
  });
  routes['POST /api/assistant/cards/k1/start'] = () => json({ ...task, state: 'started', session: 'hangar' });
  await mount(); await opened_();
  expect(dismissButton()!.disabled).toBe(false);
  await act(async () => button(m.assistant_start())!.click());
  await until(() => expect(dismissButton()!.disabled).toBe(true));
  await act(async () => release());
  await until(() => expect(button(m.assistant_start())).toBeUndefined());
  expect(dismissButton()).toBeUndefined();
});

it('descarte sem resposta que gravou continua escondido e com o Desfazer', async () => {
  definirSemPrazo(() => true);
  routes['POST /api/assistant/cards/k1/dismiss'] = (init) => {
    const { reason, dismissal } = JSON.parse(String(init?.body));
    messages = [{ ...base[3], card: { ...task, state: 'hidden', dismissed: reason, dismissal } }];
    throw new TypeError('Network request failed');
  };
  await mount(); await opened_();
  await act(async () => dismissButton()!.click());
  const later = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.startsWith(m.assistant_suggest_dismiss_later()));
  await act(async () => later!.click());
  await until(() => expect(calls('/api/assistant/messages').length).toBeGreaterThan(1));
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_toast_later()));
  expect(button(m.assistant_start())).toBeUndefined();
  expect(button(m.assistant_suggest_undo())).toBeTruthy();
  expect(host.querySelector('[role="alert"]')).toBeNull();
});

it('descarte sem resposta num servidor sem dismissal continua escondido, sem Desfazer e com aviso', async () => {
  definirSemPrazo(() => true);
  routes['POST /api/assistant/cards/k1/dismiss'] = (init) => {
    const { reason } = JSON.parse(String(init?.body));
    messages = [{ ...base[3], card: { ...task, state: 'hidden', dismissed: reason } }];
    throw new TypeError('Network request failed');
  };
  await mount(); await opened_();
  await act(async () => dismissButton()!.click());
  const later = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.startsWith(m.assistant_suggest_dismiss_later()));
  await act(async () => later!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_undo_unavailable()));
  expect(button(m.assistant_start())).toBeUndefined();
  expect(button(m.assistant_suggest_undo())).toBeUndefined();
  expect(calls('/api/assistant/cards/k1/restore', 'POST')).toHaveLength(0);
});

it('descarte sem resposta que não gravou devolve o cartão relido', async () => {
  definirSemPrazo(() => true);
  routes['POST /api/assistant/cards/k1/dismiss'] = () => { throw new TypeError('Network request failed'); };
  await mount(); await opened_();
  await act(async () => dismissButton()!.click());
  const later = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.startsWith(m.assistant_suggest_dismiss_later()));
  await act(async () => later!.click());
  await until(() => expect(button(m.assistant_start())).toBeTruthy());
  expect(button(m.assistant_suggest_undo())).toBeUndefined();
});

it('descarte sem resposta relê a janela da tarefa, mesmo fora da página mais nova, e mantém o Desfazer', async () => {
  definirSemPrazo(() => true);
  let hidden: unknown = null;
  // Gravado o descarte, a página mais nova já não traz a tarefa: só a janela antes da mensagem seguinte a ela.
  routes['GET /api/assistant/messages'] = (_init, url) => json({ messages: !hidden ? messages : url?.searchParams.get('before') === 'm5' ? [hidden] : [base[4]] });
  routes['POST /api/assistant/cards/k1/dismiss'] = (init) => {
    const { reason, dismissal } = JSON.parse(String(init?.body));
    hidden = { ...base[3], card: { ...task, state: 'hidden', dismissed: reason, dismissal } };
    throw new TypeError('Network request failed');
  };
  await mount(); await opened_();
  await act(async () => dismissButton()!.click());
  const later = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.startsWith(m.assistant_suggest_dismiss_later()));
  await act(async () => later!.click());
  await until(() => expect(calls('/api/assistant/messages').some(([url]) => new URL(String(url)).searchParams.get('before') === 'm5')).toBe(true));
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_toast_later()));
  expect(button(m.assistant_suggest_undo())).toBeTruthy();
  expect(host.querySelector('[role="alert"]')).toBeNull();
});

it('descarte sem resposta cuja releitura falha confere o cartão na conversa relida e mantém o Desfazer', async () => {
  definirSemPrazo(() => true);
  let failRead = false;
  routes['GET /api/assistant/messages'] = () => {
    if (failRead) { failRead = false; return json({ detail: { code: 'boom', msg: 'x' } }, 400); }
    return json({ messages });
  };
  routes['POST /api/assistant/cards/k1/dismiss'] = (init) => {
    const { reason, dismissal } = JSON.parse(String(init?.body));
    messages = [...base.slice(0, 3), { ...base[3], card: { ...task, state: 'hidden', dismissed: reason, dismissal } }, base[4]];
    failRead = true;
    throw new TypeError('Network request failed');
  };
  routes['POST /api/assistant/cards/k1/restore'] = () => json(task);
  await mount(); await opened_();
  await act(async () => dismissButton()!.click());
  const later = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.startsWith(m.assistant_suggest_dismiss_later()));
  await act(async () => later!.click());
  await until(() => expect(calls('/api/assistant/messages').length).toBeGreaterThan(2));
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_toast_later()));
  expect(button(m.assistant_suggest_undo())).toBeTruthy();
  expect(host.querySelector('[role="alert"]')).toBeNull();
  await act(async () => button(m.assistant_suggest_undo())!.click());
  await until(() => expect(calls('/api/assistant/cards/k1/restore', 'POST')).toHaveLength(1));
  await until(() => expect(button(m.assistant_start())).toBeTruthy());
});

it('o cartão iniciado mostra o padrão que abriu, não o modelo sugerido', async () => {
  const opened = { machine: null, cwd: '/p/hangar', provider: 'claude', model: null, effort: null, account: '/h/.claude-x', account_auto: true };
  messages = [{ ...base[3], card: { ...task, model: 'opus', effort: 'max', state: 'started', session: 'hangar', opened } }];
  await mount(); await opened_();
  await until(() => expect(button(m.assistant_start())).toBeUndefined());
  const prefix = m.assistant_suggest_token_agent({ value: '@@' }).split('@@')[0];
  const agent = [...host.querySelectorAll('[aria-label]')].map((el) => el.getAttribute('aria-label') ?? '').find((l) => l.startsWith(prefix));
  expect(agent).toBeDefined();
  expect(agent).not.toContain('opus');
  expect(agent!.split(', ')).toHaveLength(2);
});

it('descartes com o aviso à vista entram no mesmo aviso, e o Desfazer devolve todos', async () => {
  const other = { ...task, id: 'k3', title: 'Medir os hooks' };
  messages = [{ ...base[3], card: task }, { id: 'm6', at, round: 'r2', kind: 'assistant', text: '', card: other }];
  for (const id of ['k1', 'k3']) {
    const card = id === 'k1' ? task : other;
    routes[`POST /api/assistant/cards/${id}/dismiss`] = (init) => json({ ...card, state: 'hidden', dismissed: JSON.parse(String(init?.body)).reason });
    routes[`POST /api/assistant/cards/${id}/restore`] = () => json(card);
  }
  await mount(); await opened_();
  expect(host.textContent).toContain(m.assistant_suggest_count_many({ n: 2 }));
  const pick = async (label: string) => {
    await act(async () => dismissButton()!.click());
    const item = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.startsWith(label));
    await act(async () => item!.click());
  };
  await pick(m.assistant_suggest_dismiss_later());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_toast_later()));
  await pick(m.assistant_suggest_dismiss_done());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_toast_many({ n: 2 })));
  expect(host.textContent).not.toContain(m.assistant_suggest_toast_later());
  expect(host.textContent).toContain(m.assistant_suggest_count_none());
  await act(async () => button(m.assistant_suggest_undo())!.click());
  await until(() => {
    expect(calls('/api/assistant/cards/k1/restore', 'POST')).toHaveLength(1);
    expect(calls('/api/assistant/cards/k3/restore', 'POST')).toHaveLength(1);
  });
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_count_many({ n: 2 })));
});

it('a busca da folha de conta deixa só as opções que casam', async () => {
  await mount(); await opened_();
  const token = [...host.querySelectorAll<HTMLButtonElement>('button')]
    .find((b) => b.getAttribute('aria-label') === m.assistant_suggest_token_account({ value: m.assistant_suggest_auto_title() }));
  await act(async () => token!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_auto_title()));
  // O cartão atrás da folha também mostra "Automática": a conta da busca é a opção da folha.
  const autoOption = () => [...host.querySelectorAll('[role="radio"]')].find((b) => b.getAttribute('aria-label')?.startsWith(m.assistant_suggest_auto_title()));
  const label = m.assistant_suggest_search_account();
  const input = host.querySelector<HTMLInputElement>(`input[aria-label="${label}"], input[placeholder="${label}"], textarea[placeholder="${label}"]`)!;
  await act(async () => { input.value = 'nada-assim'; input.dispatchEvent(new Event('input', { bubbles: true })); });
  await until(() => expect(autoOption()).toBeUndefined());
  expect(host.textContent).toContain(m.assistant_suggest_no_match({ query: 'nada-assim' }));
  // A explicação da Automática não conta na busca: só o nome.
  await act(async () => { input.value = m.assistant_suggest_auto_hint(); input.dispatchEvent(new Event('input', { bubbles: true })); });
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_no_match({ query: m.assistant_suggest_auto_hint() })));
  expect(autoOption()).toBeUndefined();
  await act(async () => { input.value = m.assistant_suggest_auto_title().slice(0, 4); input.dispatchEvent(new Event('input', { bubbles: true })); });
  await until(() => expect(autoOption()).toBeTruthy());
});

it('máquina cujo identificador não deu para ler aparece indisponível, não carregando', async () => {
  useServers.setState({ servers: [casa, note], activeId: 'casa' });
  await mount(); await opened_();
  const token = [...host.querySelectorAll<HTMLButtonElement>('button')]
    .find((b) => b.getAttribute('aria-label') === m.assistant_suggest_token_machine({ value: b.textContent?.split(' · ')[0].trim() ?? '' }));
  await act(async () => token!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_machine_unavailable()));
  expect(host.textContent).not.toContain(m.assistant_loading());
});

it('Mandar entrega o pedido à sessão sugerida e o cartão mostra entregue', async () => {
  const send = { ...task, send_to: 'hangar-memoria' };
  messages = [{ ...base[3], card: send }];
  routes['POST /api/assistant/cards/k1/send'] = () => json({ ...send, state: 'sent', session: 'hangar-memoria' });
  await mount(); await opened_();
  expect(host.textContent).toContain(m.assistant_suggest_send_to());
  await act(async () => button(m.assistant_suggest_send())!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_delivered()));
  // O destino que a frase mostra vai sempre no corpo.
  expect(JSON.parse(String(calls('/api/assistant/cards/k1/send', 'POST')[0][1]?.body))).toEqual({ session: 'hangar-memoria' });
  await act(async () => button(m.assistant_suggest_view_session())!.click());
  expect(h.push).toHaveBeenCalledWith('/s/casa/hangar-memoria');
});

it('a sessão sugerida morreu: "Abrir sessão nova" troca o Mandar pelo Iniciar, e "voltar à sugestão" volta ao Mandar', async () => {
  const send = { ...task, send_to: 'hangar-memoria' };
  messages = [{ ...base[3], card: send }];
  routes['POST /api/sessions'] = (init) => json({ name: JSON.parse(String(init?.body)).name, cwd: '/p/hangar', provider: 'claude', state: 'working' });
  routes['POST /api/assistant/cards/k1/start'] = () => json({ ...send, state: 'started', session: 'hangar' });
  await mount(); await opened_();
  const pickNew = async () => {
    await act(async () => button(m.assistant_suggest_token_target({ value: 'hangar-memoria' }))!.click());
    const item = [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.startsWith(m.assistant_suggest_new_session()));
    await act(async () => item!.click());
  };
  // O Mandar do cartão (o rótulo à vista); o do campo de mensagem tem o mesmo nome acessível.
  const cardSend = () => [...host.querySelectorAll('button')].find((b) => b.textContent === m.assistant_suggest_send());
  await pickNew();
  await until(() => expect(button(m.assistant_start())).toBeTruthy());
  expect(cardSend()).toBeUndefined();
  await act(async () => button(m.assistant_suggest_reset())!.click());
  await until(() => expect(cardSend()).toBeTruthy());
  expect(host.textContent).toContain(m.assistant_suggest_send_to());

  await pickNew();
  await act(async () => button(m.assistant_start())!.click());
  await until(() => expect(calls('/api/assistant/cards/k1/start', 'POST')).toHaveLength(1));
  expect(JSON.parse(String(calls('/api/sessions', 'POST')[0][1]?.body))).toMatchObject({ cwd: '/p/hangar', provider: 'claude' });
  expect(calls('/api/assistant/cards/k1/send', 'POST')).toHaveLength(0);
  await until(() => expect(button(m.assistant_start())).toBeUndefined());
});

it('Iniciar sem pasta abre o menu da pasta e não cria nada', async () => {
  messages = [{ ...base[3], card: { ...task, cwd: null } }];
  await mount(); await opened_();
  await act(async () => button(m.assistant_start())!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_suggest_folder_title()));
  expect(host.textContent).toContain(m.assistant_suggest_pick_folder_first());
  expect(calls('/api/sessions', 'POST')).toHaveLength(0);
  expect(button(m.assistant_start())).toBeTruthy();
});

it('Mandar que falha volta aberto: o erro aparece no cartão e o Mandar e o destino continuam', async () => {
  const send = { ...task, send_to: 'hangar-memoria' };
  messages = [{ ...base[3], card: send }];
  routes['POST /api/assistant/cards/k1/send'] = () => json({ ...send, state: 'open', error: 'a sessão não existe' });
  await mount(); await opened_();
  await act(async () => button(m.assistant_suggest_send())!.click());
  await until(() => expect(host.querySelector('[role="alert"]')?.textContent).toBe(m.assistant_state_failed({ error: 'a sessão não existe' })));
  expect(button(m.assistant_suggest_send())).toBeTruthy();
  expect(button(m.assistant_suggest_token_target({ value: 'hangar-memoria' }))).toBeTruthy();
  expect(host.textContent).not.toContain(m.assistant_suggest_delivered());
});

it('cartão já aberto com erro de um Mandar anterior mostra o erro e deixa tentar de novo', async () => {
  messages = [{ ...base[3], card: { ...task, send_to: 'hangar-memoria', error: 'sessão ocupada' } }];
  await mount(); await opened_();
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(m.assistant_state_failed({ error: 'sessão ocupada' }));
  expect(button(m.assistant_suggest_send())).toBeTruthy();
});

it('Mandar que pode ter chegado fica incerto: o erro aparece e o Mandar some', async () => {
  const send = { ...task, send_to: 'hangar-memoria' };
  messages = [{ ...base[3], card: send }];
  routes['POST /api/assistant/cards/k1/send'] = () => json({ ...send, state: 'uncertain', session: 'hangar-memoria', error: 'O envio caiu no meio.' });
  await mount(); await opened_();
  const cardSend = () => [...host.querySelectorAll('button')].find((b) => b.textContent === m.assistant_suggest_send());
  expect(cardSend()).toBeTruthy();
  await act(async () => cardSend()!.click());
  await until(() => expect(host.querySelector('[role="alert"]')?.textContent).toBe('O envio caiu no meio.'));
  // O Mandar do cartão (o rótulo à vista); o do campo de mensagem tem o mesmo nome acessível.
  expect(cardSend()).toBeUndefined();
  expect(host.textContent).not.toContain(m.assistant_suggest_delivered());
});

it('depois do envio vale quem recebeu, não a troca que esta tela guardou', async () => {
  useSuggestionState.setState({ targets: { k1: 'foo' } });
  messages = [{ ...base[3], card: { ...task, send_to: 'hangar-memoria', state: 'sent', session: 'bar' } }];
  await mount(); await opened_();
  expect(host.querySelector(`[aria-label="${m.assistant_suggest_token_target({ value: 'bar' })}"]`)).toBeTruthy();
  expect(host.querySelector(`[aria-label="${m.assistant_suggest_token_target({ value: 'foo' })}"]`)).toBeNull();
  await act(async () => button(m.assistant_suggest_view_session())!.click());
  expect(h.push).toHaveBeenCalledWith('/s/casa/bar');
});

it('tarefa aberta na máquina dona (machine null) mostra e abre a dona, mesmo com outra máquina sugerida', async () => {
  useServers.setState({ servers: [casa, note], activeId: 'casa' });
  ids.map = new Map([['note', 'notebook']]);
  messages = [{ ...base[3], card: { ...task, machine: 'notebook', state: 'started', session: 'revisar-pr', opened: { machine: null, cwd: '/p/hangar' } } }];
  await mount();
  await until(() => expect(button(m.assistant_open_session())).toBeTruthy());
  expect(host.querySelector(`[aria-label="${m.assistant_suggest_token_machine({ value: 'Casa' })}"]`)).toBeTruthy();
  await act(async () => button(m.assistant_open_session())!.click());
  expect(h.push).toHaveBeenCalledWith('/s/casa/revisar-pr');
});

it('dono anterior à API 51 recebe o start sem opened', async () => {
  routes['GET /api/client-api'] = () => json({ api: 50 });
  routes['POST /api/sessions'] = (init) => json({ name: JSON.parse(String(init?.body)).name, cwd: '/p/hangar', provider: 'claude', config_dir: '/h/.claude-x', state: 'working' });
  routes['POST /api/assistant/cards/k1/start'] = () => json({ ...task, state: 'started', session: 'hangar' });
  await mount(); await opened_();
  await act(async () => button(m.assistant_start())!.click());
  await until(() => expect(calls('/api/assistant/cards/k1/start', 'POST')).toHaveLength(1));
  expect(JSON.parse(String(calls('/api/assistant/cards/k1/start', 'POST')[0][1]?.body))).toEqual({ session: 'hangar' });
});

it('Abrir sessão de tarefa aberta noutra máquina ("máquina::nome") vai para o servidor daquela máquina', async () => {
  useServers.setState({ servers: [casa, note], activeId: 'casa' });
  ids.map = new Map([['note', 'notebook']]);
  messages = [{ ...base[3], card: { ...task, state: 'started', session: 'notebook::revisar-pr', opened: { machine: 'notebook' } } }];
  await mount();
  await until(() => expect(button(m.assistant_open_session())).toBeTruthy());
  await act(async () => button(m.assistant_open_session())!.click());
  expect(h.push).toHaveBeenCalledWith('/s/note/revisar-pr');
});

it('envia a mensagem do dono; falha mantém o texto', async () => {
  let fail = true;
  routes['POST /api/assistant/messages'] = (init) => fail ? json({ detail: { code: 'boom', msg: 'servidor caiu' } }, 500)
    : json({ id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null });
  await mount(); await opened();
  const input = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_placeholder()}"]`)!;
  await act(async () => { input.value = 'ignora o #random'; input.dispatchEvent(new Event('input', { bubbles: true })); });
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(host.querySelector('[role="alert"]')).not.toBeNull());
  expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe('ignora o #random');
  fail = false;
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe(''));
  expect(host.textContent).toContain('ignora o #random');
});

it('evento de conversa sem mensagem nova relê a página mais nova: o cartão aprovado aparece enviado', async () => {
  useAssistantLive.setState({ byServer: {} });
  routes['GET /api/assistant/messages'] = (_init, url) => json({ messages: url?.searchParams.has('after') ? [] : messages });
  await mount(); await opened();
  messages = [...base.slice(0, 4), { ...base[4], card: { ...action, state: 'sent' } }];
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 0 })));
  await until(() => expect(host.textContent).toContain(m.assistant_state_sent()));
  expect(calls('/api/assistant/messages').some(([url]) => new URL(String(url)).searchParams.get('after') === 'm5')).toBe(true);
});

it('reabrir mostra a última conversa na hora e relê em segundo plano', async () => {
  await mount(); await opened();
  await act(async () => { root.unmount(); root = createRoot(host); });
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  routes['GET /api/assistant'] = () => gate.then(() => json({ ...status, running: true }));
  await mount();
  expect(host.textContent).toContain('Revisar o PR');
  expect(host.textContent).not.toContain(m.assistant_loading());
  await act(async () => release());
  await until(() => expect(host.textContent).toContain(m.assistant_running()));
});

it('sem conversa mostra o vazio', async () => {
  messages = [];
  await mount();
  await until(() => expect(host.textContent).toContain(m.assistant_empty()));
});

it('desligado oferece ligar, manda só o ligar e abre a conversa', async () => {
  status = { ...status, settings: { ...settings, enabled: false } };
  routes['PUT /api/assistant/settings'] = (init) => {
    status = { ...status, settings: { ...status.settings, enabled: true } };
    return json({ ...settings, ...JSON.parse(String(init?.body)) });
  };
  await mount();
  await until(() => expect(button(m.assistant_turn_on())).toBeTruthy());
  expect(host.textContent).toContain(m.assistant_off_title());
  await act(async () => button(m.assistant_turn_on())!.click());
  await opened();
  expect(JSON.parse(String(calls('/api/assistant/settings', 'PUT')[0][1]?.body))).toEqual({ enabled: true });
});

it('máquina que não responde vira erro com o nome dela e o tentar de novo', async () => {
  routes['GET /api/assistant'] = () => { throw new TypeError('Network request failed'); };
  await mount();
  await until(() => expect(button(m.assistant_retry())).toBeTruthy());
  expect(host.textContent).toContain('Casa');
});

it('fora do Beta a tela volta sem conversa nem convite para ligar', async () => {
  status = { ...status, settings: { ...settings, beta: false } };
  await mount();
  await until(() => expect(h.back).toHaveBeenCalled());
  expect(host.textContent).not.toContain(m.assistant_task_tag());
  status = { ...status, settings: { ...settings, enabled: false, beta: false } };
  h.back.mockReset();
  await act(async () => { root.unmount(); root = createRoot(host); });
  await mount();
  await until(() => expect(h.back).toHaveBeenCalled());
  expect(button(m.assistant_turn_on())).toBeUndefined();
});

it('envio sem resposta que chegou à máquina não volta ao campo', async () => {
  // O app nunca esfria a máquina ativa; aqui a máquina do Assistente faz esse papel.
  definirSemPrazo(() => true);
  routes['POST /api/assistant/messages'] = (init) => {
    messages = [...base, { id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null }];
    throw new TypeError('Network request failed');
  };
  await mount(); await opened();
  const input = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_placeholder()}"]`)!;
  await act(async () => { input.value = 'ignora o #random'; input.dispatchEvent(new Event('input', { bubbles: true })); });
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe(''));
  expect(host.textContent).toContain('ignora o #random');
  expect(host.querySelector('[role="alert"]')).toBeNull();
});

it('envio sem resposta que não chegou mantém o texto e avisa que pode ter chegado', async () => {
  definirSemPrazo(() => true);
  routes['POST /api/assistant/messages'] = () => { throw new TypeError('Network request failed'); };
  await mount(); await opened();
  const input = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_placeholder()}"]`)!;
  await act(async () => { input.value = 'ignora o #random'; input.dispatchEvent(new Event('input', { bubbles: true })); });
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_send_uncertain()));
  expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe('ignora o #random');
});

it('rodada que começa sem mexer na conversa relê o estado do cabeçalho', async () => {
  await mount(); await opened();
  status = { ...status, running: true };
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 0, running: true })));
  await until(() => expect(host.textContent).toContain(m.assistant_running()));
});

it('falha ao reler o estado aparece como desatualizado', async () => {
  await mount(); await opened();
  routes['GET /api/assistant'] = () => json({ detail: { code: 'boom', msg: 'x' } }, 500);
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 0, running: true })));
  await until(() => expect(host.textContent).toContain(m.assistant_status_stale()));
});

it('trocar a máquina ativa não recomeça a busca nem desmonta a conversa', async () => {
  await mount(); await opened();
  const reads = calls('/api/assistant').length;
  await act(async () => useServers.setState({ activeId: 'outra' }));
  expect(calls('/api/assistant')).toHaveLength(reads);
  expect(host.textContent).toContain('Revisar o PR');
});

it('Configurações abre a página do Assistente nas Configurações', async () => {
  await mount(); await opened();
  await act(async () => button(m.assistant_settings())!.click());
  expect(h.push).toHaveBeenCalledWith('/config/assistant');
});

const typeIn = (value: string) => act(async () => {
  const input = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_placeholder()}"]`)!;
  input.value = value; input.dispatchEvent(new Event('input', { bubbles: true }));
});
const attach = async (label: string) => {
  await act(async () => button(m.composer_adicionar_ao_chat())!.click());
  await act(async () => button(label)!.click());
};
const uploadName = (init?: RequestInit) => decodeURIComponent(new Headers(init?.headers).get('X-Filename') ?? '');
const postedBody = (i = 0) => JSON.parse(String(calls('/api/assistant/messages', 'POST')[i][1]?.body));

it('anexo sem texto sobe pelo Assistente, vai na mensagem na ordem da escolha e aparece na conversa', async () => {
  const uploads: string[] = [];
  routes['POST /api/assistant/uploads'] = (init) => { uploads.push(uploadName(init)); return json({ file: `up-${uploadName(init)}` }); };
  routes['POST /api/assistant/messages'] = (init) => {
    const body = JSON.parse(String(init?.body));
    return json({ id: 'm9', at, round: null, kind: 'owner', text: body.text, card: null, summary: false, attachments: body.attachments });
  };
  await mount(); await opened();
  await attach('pick-image'); await attach('pick-file');
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(calls('/api/assistant/messages', 'POST')).toHaveLength(1));
  expect(uploads).toEqual(['foto.png', 'notas.zip']);
  expect(postedBody()).toEqual({ text: '', attachments: ['up-foto.png', 'up-notas.zip'] });
  // Entregue, o campo solta os anexos; a conversa mostra a miniatura e o cartão do arquivo publicado.
  await until(() => expect(button(m.board_remover_anexo())).toBeUndefined());
  expect(host.textContent).toContain('up-notas.zip');
  expect(host.querySelector('img')).not.toBeNull();
});

it('o anexo sobe da cópia do app, e a cópia some depois de entregue', async () => {
  const bodies: unknown[] = [];
  routes['POST /api/assistant/uploads'] = (init) => { bodies.push(init?.body); return json({ file: `up-${uploadName(init)}` }); };
  routes['POST /api/assistant/messages'] = (init) => json({ id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null });
  await mount(); await opened();
  await attach('pick-image'); await attach('pick-file');
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(calls('/api/assistant/messages', 'POST')).toHaveLength(1));
  expect(bodies).toEqual(['file:///copias/foto.png', 'file:///copias/notas.zip']);
  await until(() => expect(copies.removed).toEqual(['file:///copias/foto.png', 'file:///copias/notas.zip']));
});

it('anexo que não subiu deixa texto e anexos no campo sem mandar a mensagem; de novo, sobe só o que faltou', async () => {
  const uploads: string[] = [];
  let failZip = true;
  routes['POST /api/assistant/uploads'] = (init) => {
    uploads.push(uploadName(init));
    if (uploadName(init) === 'notas.zip' && failZip) return json({ detail: { code: 'too_large', msg: 'grande demais' } }, 413);
    return json({ file: `up-${uploadName(init)}` });
  };
  routes['POST /api/assistant/messages'] = (init) => json({ id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null });
  await mount(); await opened();
  await typeIn('olha isso');
  await attach('pick-image'); await attach('pick-file');
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(host.querySelector('[role="alert"]')).not.toBeNull());
  expect(calls('/api/assistant/messages', 'POST')).toHaveLength(0);
  expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe('olha isso');
  expect(host.textContent).toContain('notas.zip');
  failZip = false;
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(calls('/api/assistant/messages', 'POST')).toHaveLength(1));
  expect(uploads).toEqual(['foto.png', 'notas.zip', 'notas.zip']);
  expect(postedBody()).toEqual({ text: 'olha isso', attachments: ['up-foto.png', 'up-notas.zip'] });
});

it('anexo que a máquina já não conhece (400) sobe de novo ao tentar outra vez', async () => {
  const uploads: string[] = [];
  let attempt = 0;
  let refuse = true;
  routes['POST /api/assistant/uploads'] = (init) => { uploads.push(uploadName(init)); return json({ file: `up${attempt}-${uploadName(init)}` }); };
  routes['POST /api/assistant/messages'] = (init) => refuse
    ? json({ detail: { code: 'assistant_attachment_unknown', msg: 'sumiu' } }, 400)
    : json({ id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null });
  await mount(); await opened();
  await attach('pick-image');
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(host.querySelector('[role="alert"]')).not.toBeNull());
  refuse = false; attempt = 1;
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(calls('/api/assistant/messages', 'POST')).toHaveLength(2));
  expect(uploads).toEqual(['foto.png', 'foto.png']);
  expect(postedBody(1)).toEqual({ text: '', attachments: ['up1-foto.png'] });
});

it('os anexos sobem dois de cada vez, e a mensagem os cita na ordem da escolha', async () => {
  const started: string[] = [];
  const release: (() => void)[] = [];
  let inFlight = 0;
  let peak = 0;
  routes['POST /api/assistant/uploads'] = async (init) => {
    const name = uploadName(init);
    started.push(name);
    peak = Math.max(peak, ++inFlight);
    await new Promise<void>((resolve) => release.push(resolve));
    inFlight--;
    return json({ file: `up-${name}` });
  };
  routes['POST /api/assistant/messages'] = (init) => json({ id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null });
  await mount(); await opened();
  await attach('pick-image'); await attach('pick-file'); await attach('pick-pdf');
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(started).toEqual(['foto.png', 'notas.zip']));
  // O segundo termina antes do primeiro: a ordem da mensagem continua a da escolha.
  await act(async () => release[1]());
  await until(() => expect(started).toEqual(['foto.png', 'notas.zip', 'relatorio.pdf']));
  await act(async () => { release[0](); release[2](); });
  await until(() => expect(calls('/api/assistant/messages', 'POST')).toHaveLength(1));
  expect(peak).toBe(2);
  expect(postedBody()).toEqual({ text: '', attachments: ['up-foto.png', 'up-notas.zip', 'up-relatorio.pdf'] });
});

it('o rascunho (texto e anexos) sobrevive à conversa que desmonta, sem apagar as cópias', async () => {
  await mount(); await opened();
  await typeIn('olha isso'); await attach('pick-image');
  await until(() => expect(button(m.board_remover_anexo())).toBeTruthy());
  await act(async () => { root.unmount(); root = createRoot(host); });
  expect(copies.removed).toEqual([]);
  await mount(); await opened();
  expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe('olha isso');
  expect(button(m.board_remover_anexo())).toBeTruthy();
});

it('a conversa que desmonta durante o envio: entregue, o rascunho limpa e a cópia some', async () => {
  let deliver!: () => void;
  routes['POST /api/assistant/uploads'] = (init) => json({ file: `up-${uploadName(init)}` });
  routes['POST /api/assistant/messages'] = (init) => new Promise<Response>((resolve) => {
    deliver = () => resolve(json({ id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null }));
  });
  await mount(); await opened();
  await typeIn('olha isso'); await attach('pick-image');
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(calls('/api/assistant/messages', 'POST')).toHaveLength(1));
  await act(async () => { root.unmount(); root = createRoot(host); });
  expect(copies.removed).toEqual([]);
  await mount(); await opened();
  expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe('olha isso');
  await act(async () => deliver());
  await until(() => expect(copies.removed).toEqual(['file:///copias/foto.png']));
  await until(() => expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe(''));
});

it('a fala que chega durante o envio fica no campo para o próximo', async () => {
  let deliver!: () => void;
  routes['POST /api/assistant/messages'] = (init) => new Promise<Response>((resolve) => {
    deliver = () => resolve(json({ id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null }));
  });
  await mount(); await opened();
  await typeIn('olha isso');
  await act(async () => button(m.assistant_send())!.click());
  await until(() => expect(calls('/api/assistant/messages', 'POST')).toHaveLength(1));
  // O ditado de um campo que já desmontou entrega a fala no rascunho guardado.
  await act(async () => patchAssistantDraft('casa', { text: 'olha isso e a reunião' }));
  await act(async () => deliver());
  await until(() => expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe('e a reunião'));
});

it('o microfone transcreve sem sessão e põe o texto no campo', async () => {
  routes['POST /api/dictation/transcribe'] = () => json({ text: 'lembra da reunião' });
  await mount(); await opened();
  await act(async () => button(m.composer_gravar_audio())!.click());
  await until(() => expect(button(m.composer_parar_gravacao())).toBeTruthy());
  await act(async () => button(m.composer_parar_gravacao())!.click());
  await until(() => expect(host.querySelector<HTMLTextAreaElement>('textarea')!.value).toBe('lembra da reunião'));
});

it('tarefa que já virou sessão abre a sessão na máquina do Assistente', async () => {
  messages = [{ ...base[3], card: { ...task, state: 'started', session: 'revisar-pr' } }];
  await mount();
  await until(() => expect(button(m.assistant_open_session())).toBeTruthy());
  await act(async () => button(m.assistant_open_session())!.click());
  expect(h.push).toHaveBeenCalledWith('/s/casa/revisar-pr');
});

const draftSlot = () => {
  const slot = createAttachmentSlot();
  slot.attachments = [{ uri: 'file:///copias/foto.png', name: 'foto.png', mime: 'image/png', kind: 'image', size: 10 } as never];
  useAssistantSnapshot.setState({ draftFiles: new Map([['casa', { slot, published: new Map() }]]) });
  return slot;
};

it('remover a máquina esquece a conversa e o rascunho dela, com as cópias dos anexos', () => {
  watchAssistantServers();
  useAssistantSnapshot.setState({ chats: { casa: { messages: base as never, hasMore: false } } });
  const slot = draftSlot();
  patchAssistantDraft('casa', { text: 'rascunho velho' });
  useServers.setState({ servers: [] });
  expect(useAssistantSnapshot.getState().chats.casa).toBeUndefined();
  expect(useAssistantSnapshot.getState().drafts.casa).toBeUndefined();
  expect(useAssistantSnapshot.getState().draftFiles.has('casa')).toBe(false);
  expect(copies.removed).toEqual(['file:///copias/foto.png']);
  expect(slot.generation).toBe(1);
});

it('a cópia que um envio em curso leva só sai quando ele termina', () => {
  watchAssistantServers();
  draftSlot();
  patchAssistantDraft('casa', { sending: true });
  useServers.setState({ servers: [] });
  expect(copies.removed).toEqual([]);
  patchAssistantDraft('casa', { sending: false });
  expect(copies.removed).toEqual(['file:///copias/foto.png']);
  expect(useAssistantSnapshot.getState().drafts.casa).toBeUndefined();
});

// Pendências: o resumo com os grupos, o cartão de cada uma e as ações do dono.
const reply = { id: 'k3', type: 'action', state: 'open', error: null, integration: 'Slack', tool: 'send_message', arguments: { channel: 'D1', text: 'Opa Ana' },
  preview: 'para Ana: Opa Ana', config_fingerprint: 'f' };
const reply2 = { ...reply, id: 'k5', arguments: { text: 'Segue a planilha' }, preview: 'para Bruno: Segue a planilha' };
const job = { id: 'k4', type: 'task', state: 'open', error: null, title: 'Vídeo', context: 'Gravar o vídeo do Assistente', cwd: '/p/hangar', provider: 'codex', links: [] };
const pend = (over: Record<string, unknown> = {}) => ({ id: 'p1', key: 'slack:D1', kind: 'waiting', source: 'slack', who: 'Ana', title: 'Ana pediu o vídeo',
  why: 'DM no Slack', quote: 'consegue fazer o vídeo?', link: null, at, state: 'open', session: null, reply_card: 'k3', task_card: 'k4', snooze_until: null,
  resolved_reason: null, created_at: at, updated_at: at, ...over });
const pendList = () => [
  pend(),
  pend({ id: 'p2', kind: 'promised', who: 'Bruno', title: 'Mandar a planilha', quote: 'mando amanhã', reply_card: 'k5', task_card: null }),
  pend({ id: 'p3', kind: 'hangar', source: 'hangar', who: null, title: 'PM-1 espera sua resposta', quote: null, session: 'PM-1', reply_card: null, task_card: null }),
  pend({ id: 'p4', kind: 'hangar', source: 'hangar', who: null, title: 'Ajuste no OHIF', quote: null, state: 'working', session: 'PM-2', reply_card: null, task_card: null }),
];
const summary = [
  { id: 'q0', at, round: 'r0', kind: 'quiet', text: '', card: null, open_pendings: 3 },
  { id: 'c3', at, round: 'r1', kind: 'assistant', text: '', card: reply },
  { id: 'c4', at, round: 'r1', kind: 'assistant', text: '', card: job },
  { id: 'c5', at, round: 'r1', kind: 'assistant', text: '', card: reply2 },
  { id: 's1', at, round: 'r1', kind: 'assistant', summary: true, text: '**Bom dia, Lia**\n3 coisas esperam você.', card: null,
    pendings: ['p1', 'p2', 'p3', 'p4'], filtered: [{ title: 'Deploy ok', reason: 'bot' }, { title: 'Newsletter', reason: 'fyi' }] },
];
const withPendings = () => {
  messages = summary;
  routes['GET /api/assistant/messages'] = () => json({ messages, pendings: pendList() });
};
const pendingsShown = () => until(() => expect(host.textContent).toContain('Ana pediu o vídeo'));
const buttons = (label: string) => [...host.querySelectorAll<HTMLButtonElement>('button')].filter((b) => b.getAttribute('aria-label') === label || b.textContent === label);

it('o resumo agrupa as pendências com a ação de cada uma, esconde os cartões delas e conta o que ficou de fora', async () => {
  withPendings();
  await mount(); await pendingsShown();
  for (const t of [m.assistant_pending_section_waiting(), m.assistant_pending_section_promised(), m.assistant_pending_section_hangar()]) {
    expect(host.textContent).toContain(t);
  }
  expect(button(m.assistant_pending_view())).toBeTruthy();
  expect(button(m.assistant_pending_draft())).toBeTruthy();
  expect(host.textContent).toContain(m.assistant_pending_working());
  // Os cartões da pendência só aparecem no cartão dela.
  expect(host.textContent).not.toContain('para Ana: Opa Ana');
  expect(host.textContent).not.toContain(m.assistant_task_tag());
  expect(host.textContent).toContain(m.assistant_quiet_open({ n: 3 }));
  expect(host.textContent).not.toContain('Deploy ok');
  await act(async () => buttons(m.assistant_pending_filtered_show()).at(-1)!.click());
  expect(host.textContent).toContain('Deploy ok');
  expect(host.textContent).toContain(m.assistant_pending_filtered_bot({ n: 1 }));
  await act(async () => button(m.assistant_open_session())!.click());
  expect(h.push).toHaveBeenCalledWith('/s/casa/PM-1');
});

it('o cartão da pendência lembra amanhã e dispensa como resolvida, relendo as pendências', async () => {
  withPendings();
  routes['POST /api/assistant/pendings/p1/snooze'] = () => json(pend({ state: 'snoozed', snooze_until: '2026-12-17T12:00:00Z' }));
  routes['POST /api/assistant/pendings/p2/resolve'] = () => json({ ...pendList()[1], state: 'resolved' });
  routes['GET /api/assistant/pendings'] = () => json({ pendings: [] });
  await mount(); await pendingsShown();
  await act(async () => button(m.assistant_pending_view())!.click());
  expect(host.textContent).toContain('consegue fazer o vídeo?');
  expect(host.textContent).toContain(m.assistant_pending_last_not_yours());
  expect(host.textContent).toContain('para Ana: Opa Ana');
  // A tarefa da pendência traz o contexto e a mesma lista de abertura do cartão solto.
  expect(host.textContent).toContain('Gravar o vídeo do Assistente');
  expect(host.textContent).toContain(m.assistant_suggest_row_machine());
  expect(host.textContent).toContain('Codex · ');
  // Na pendência, quem dispensa é o botão dela: a tarefa dentro não traz o próprio Dispensar.
  expect(dismissButton()).toBeUndefined();
  expect(button(m.assistant_pending_dismiss())).toBeTruthy();
  await act(async () => button(m.assistant_pending_remind())!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_pending_snoozed({ when: pendingWhen('2026-12-17T12:00:00Z') })));
  expect(calls('/api/assistant/pendings/p1/snooze', 'POST').map(([, init]) => JSON.parse(String(init?.body)))).toEqual([{ until: 'tomorrow' }]);
  // A resposta já traz o estado: a releitura fica para o evento.
  expect(calls('/api/assistant/pendings')).toHaveLength(0);

  await act(async () => button(m.assistant_pending_draft())!.click());
  // A promessa é do dono: a linha "a última não é sua" fica só em quem espera resposta.
  expect(host.textContent).toContain('mando amanhã');
  await act(async () => button(m.assistant_pending_dismiss())!.click());
  await act(async () => button(m.assistant_pending_done())!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_pending_resolved()));
  expect(calls('/api/assistant/pendings/p2/resolve', 'POST')).toHaveLength(1);
});

it('editar o rascunho grava o texto novo e o Enviar confirma antes de aprovar', async () => {
  withPendings();
  routes['POST /api/assistant/cards/k3/edit'] = (init) => json({ ...reply, arguments: { channel: 'D1', text: JSON.parse(String(init?.body)).text },
    preview: 'para Ana: Mando na quinta' });
  routes['POST /api/assistant/cards/k3/approve'] = () => json({ ...reply, state: 'sent', preview: 'para Ana: Mando na quinta' });
  routes['GET /api/assistant/pendings'] = () => json({ pendings: [] });
  const alert = vi.spyOn(Alert, 'alert');
  await mount(); await pendingsShown();
  await act(async () => button(m.assistant_pending_view())!.click());
  await act(async () => button(m.assistant_pending_edit())!.click());
  const input = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_pending_reply_title()}"]`)!;
  expect(input.value).toBe('Opa Ana');
  await act(async () => { input.value = 'Mando na quinta'; input.dispatchEvent(new Event('input', { bubbles: true })); });
  await act(async () => button(m.assistant_pending_edit_save())!.click());
  await until(() => expect(host.textContent).toContain('para Ana: Mando na quinta'));
  expect(calls('/api/assistant/cards/k3/edit', 'POST').map(([, init]) => JSON.parse(String(init?.body)))).toEqual([{ text: 'Mando na quinta' }]);
  await act(async () => button(m.assistant_pending_send())!.click());
  expect(calls('/api/assistant/cards/k3/approve', 'POST')).toHaveLength(0);
  const [, preview, options] = alert.mock.calls[0] as [string, string, { onPress?: () => void }[]];
  expect(preview).toBe('para Ana: Mando na quinta');
  await act(async () => options[1].onPress!());
  await until(() => expect(host.textContent).toContain(m.assistant_state_sent()));
});

it('a revisão das pendências que sobe no evento relê as das mensagens carregadas, menos as dispensadas', async () => {
  withPendings();
  routes['GET /api/assistant/messages'] = () => json({ messages, pendings: pendList().map((p) => (p.id === 'p2' ? { ...p, state: 'dismissed' } : p)) });
  routes['GET /api/assistant/pendings'] = () => json({ pendings: [pend({ state: 'resolved', updated_at: '2026-12-15T12:00:00Z' })] });
  await mount(); await pendingsShown();
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 0, open_pendings: 2 })));
  expect(calls('/api/assistant/pendings')).toHaveLength(0);
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 0, open_pendings: 2, pendings_rev: 5 })));
  await until(() => expect(host.textContent).toContain(m.assistant_pending_resolved()));
  expect(new URL(String(calls('/api/assistant/pendings')[0][0])).searchParams.get('ids')).toBe('p1,p3,p4');
});

it('a pendência em andamento pela tarefa iniciada leva à sessão, já que o cartão da tarefa não aparece solto', async () => {
  withPendings();
  const started = { ...job, state: 'started', session: 'PM-9' };
  messages = summary.map((x) => (x.id === 'c4' ? { ...x, card: started } : x));
  routes['GET /api/assistant/messages'] = () => json({ messages, pendings: pendList().map((p) => (p.id === 'p1' ? { ...p, state: 'working', session: 'PM-9' } : p)) });
  await mount(); await pendingsShown();
  expect(host.textContent).not.toContain(m.assistant_task_tag());
  const open = buttons(m.assistant_open_session());
  expect(open).toHaveLength(2);
  await act(async () => open[0].click());
  expect(h.push).toHaveBeenCalledWith('/s/casa/PM-9');
});

it('a pendência cuja tarefa abriu noutra máquina abre a sessão naquela máquina', async () => {
  withPendings();
  useServers.setState({ servers: [casa, note], activeId: 'casa' });
  ids.map = new Map([['note', 'notebook']]);
  const started = { ...job, state: 'started', session: 'notebook::PM-9', opened: { machine: 'notebook' } };
  messages = summary.map((x) => (x.id === 'c4' ? { ...x, card: started } : x));
  routes['GET /api/assistant/messages'] = () => json({ messages, pendings: pendList().map((p) => (p.id === 'p1' ? { ...p, state: 'working' } : p)) });
  await mount(); await pendingsShown();
  await act(async () => buttons(m.assistant_open_session())[0].click());
  expect(h.push).toHaveBeenCalledWith('/s/note/PM-9');
});

it('sem a conversa carregada, o cabeçalho conta cartões abertos pelo evento, não sugestões', async () => {
  // O evento conta ações também: o texto é o de cartões.
  routes['GET /api/assistant/messages'] = () => new Promise<Response>(() => {});
  useAssistantLive.setState({ byServer: { casa: { openCards: 2, changes: 0, running: false, pendingsRev: 0 } } });
  await mount();
  await until(() => expect(host.textContent).toContain(m.assistant_open_cards({ count: 2 })));
  expect(host.textContent).not.toContain(m.assistant_suggest_count_many({ n: 2 }));
});

// "Esperando você": a folha com as pendências abertas pela ação de cada uma.
let waiting: ReturnType<typeof pend>[];
const asking = (id: string, answers = [`Pode seguir ${id}`]) => pend({ id, key: id, kind: 'hangar', source: 'hangar', who: null, title: `Título ${id}`, why: '',
  quote: `Citação ${id}`, session: `sessao-${id}`, reply_card: null, task_card: null,
  ask: { session: `sessao-${id}`, question: `Pergunta ${id}?`, answers, reply: `r-${id}` } });
const plain = (id: string, over: Record<string, unknown> = {}) => pend({ id, key: id, who: null, title: `Título ${id}`, quote: null, reply_card: null, task_card: null, ...over });
const closes = (id: string) => () => {
  const found = waiting.find((p) => p.id === id)!;
  waiting = waiting.filter((p) => p.id !== id);
  return json({ ...found, state: 'resolved' });
};
const posts = () => fetchMock.mock.calls.filter(([url, init]) => init?.method === 'POST' && /\/(answer|approve|resolve|action)$/.test(new URL(String(url)).pathname))
  .map(([url]) => new URL(String(url)).pathname);
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const toggle = (start: string) => [...host.querySelectorAll<HTMLButtonElement>('button[aria-expanded]')]
  .find((b) => (b.getAttribute('aria-label') ?? b.textContent)?.startsWith(start))!;
// Só dentro da folha: a conversa atrás tem botões com o mesmo nome.
const sheetButtons = (label: string) => [...host.querySelectorAll<HTMLButtonElement>('section button')]
  .filter((b) => b.getAttribute('aria-label') === label || b.textContent === label);
const inSheet = (label: string) => sheetButtons(label)[0];
const tap = (b: HTMLButtonElement | undefined) => act(async () => b!.click());
const otherField = () => host.querySelector<HTMLTextAreaElement>(`section textarea[aria-label="${m.assistant_inbox_other_answer()}"]`);
async function writeOther(title: string, text: string) {
  await tap(toggle(title));
  await tap(inSheet(`${m.assistant_inbox_other_answer()} ${title}`));
  await act(async () => { otherField()!.value = text; otherField()!.dispatchEvent(new Event('input', { bubbles: true })); });
}
const changed = () => act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 0, inbox: 24, pendings_rev: 1 })));
async function openInbox(list: typeof waiting, cards: unknown[] = [], held?: string[]) {
  waiting = list;
  messages = [];
  routes['GET /api/client-api'] = () => json({ api: 68 });
  routes['GET /api/assistant/pendings'] = () => json({ pendings: waiting, held_cards: held });
  routes['GET /api/assistant/cards'] = () => json({ cards: cards.map((card, i) => ({ message_id: `x${i}`, at, card })), open_cards: cards.length, unseen_cards: 0 });
  useAssistantLive.setState({ byServer: { casa: { openCards: 0, inbox: 24, changes: 0, running: false, pendingsRev: 0 } } });
  await mount();
  await until(() => expect(button(m.assistant_inbox_chip_many({ count: 24 }))).toBeTruthy());
  await tap(button(m.assistant_inbox_chip_many({ count: 24 })));
  await until(() => expect(host.querySelector('section')?.textContent).not.toContain(m.assistant_loading()));
}

it('desfazer dentro do prazo não manda nada; as respostas voltam para a lista', async () => {
  await openInbox([asking('a'), asking('b')]);
  expect(host.textContent).toContain(m.assistant_inbox_asks_many({ count: 2 }));
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_inbox_answer_many({ count: 2 })));
  expect(host.textContent).toContain(m.assistant_inbox_sending_answers_many({ count: 2 }));
  await pass(4000);
  expect(posts()).toEqual([]);
  await tap(inSheet(m.assistant_suggest_undo()));
  await pass(10_000);
  expect(posts()).toEqual([]);
  expect(inSheet(m.assistant_inbox_answer_many({ count: 2 }))).toBeTruthy();
});

it('as respostas saem uma por uma; a que falha fica com o erro na linha e as outras saem', async () => {
  routes['POST /api/assistant/pendings/a/answer'] = closes('a');
  routes['POST /api/assistant/pendings/b/answer'] = () => json({ detail: { code: 'assistant_ask_gone', msg: 'x' } }, 409);
  routes['POST /api/assistant/pendings/c/answer'] = closes('c');
  await openInbox([asking('a'), asking('b'), asking('c')]);
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_inbox_answer_many({ count: 3 })));
  await pass(5000);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_err_gone()));
  await until(() => expect(host.textContent).not.toContain('Pergunta c?'));
  expect(posts()).toEqual(['a', 'b', 'c'].map((id) => `/api/assistant/pendings/${id}/answer`));
  expect(JSON.parse(String(calls('/api/assistant/pendings/a/answer', 'POST')[0][1]?.body))).toEqual({ text: 'Pode seguir a', reply: 'r-a' });
  expect(host.textContent).not.toContain('Pergunta a?');
  expect(host.textContent).toContain('Pergunta b?');
  // A que falhou não volta para o lote: só o botão da linha repete.
  expect(host.textContent).toContain(m.assistant_inbox_asks_one());
  expect(inSheet(m.assistant_inbox_answer_one())).toBeUndefined();
  expect(inSheet('Pode seguir b sessao-b')).toBeTruthy();
});

it('fechar a folha com a resposta no prazo mantém o Desfazer na conversa, e a falha vira aviso do app', async () => {
  routes['POST /api/assistant/pendings/a/answer'] = () => json({ detail: { code: 'assistant_ask_moved', msg: 'x' } }, 409);
  await openInbox([asking('a'), asking('b')]);
  vi.useFakeTimers();
  await tap(inSheet('Pode seguir a sessao-a'));
  expect(posts()).toEqual([]);
  await tap(toggle('sessao-b'));
  expect(host.textContent).toContain('Citação b');
  await tap(inSheet(`${m.assistant_inbox_open_session()} sessao-b`));
  expect(h.push).toHaveBeenCalledWith('/s/casa/sessao-b');
  await pass(3000);
  expect(posts()).toEqual([]);
  expect(button(m.assistant_suggest_undo())).toBeTruthy();
  await pass(2000);
  await until(() => expect(posts()).toEqual(['/api/assistant/pendings/a/answer']));
  await until(() => expect(toast.erro).toHaveBeenCalledWith(`Título a: ${m.assistant_inbox_err_moved()}`));
});

it('duas levas ao mesmo tempo: desfazer uma não segura a outra', async () => {
  routes['POST /api/assistant/cards/k3/approve'] = () => { waiting = waiting.filter((p) => p.id !== 'msg'); return json({ ...reply, state: 'sent' }); };
  await openInbox([plain('velha', { stale: 'A data passou.' }), pend({ id: 'msg', task_card: null })], [reply]);
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_inbox_clear_one()));
  expect(host.textContent).not.toContain(m.assistant_inbox_stale_one());
  await tap(inSheet(m.assistant_inbox_send_one()));
  expect(host.textContent).toContain(m.assistant_inbox_sending_messages_one());
  await tap(sheetButtons(m.assistant_suggest_undo())[0]);
  expect(host.textContent).toContain(m.assistant_inbox_stale_one());
  await pass(5000);
  await until(() => expect(host.textContent).not.toContain(m.assistant_inbox_replies_one()));
  expect(posts()).toEqual(['/api/assistant/cards/k3/approve']);
});

const review = (number: number, over: Record<string, unknown>) => ({ provider: 'github', host: 'github.com', repo: 'dono/repo', number, url: '', title: '', author: 'eu',
  mine: true, review_requested: false, draft: false, state: 'open', source: 'x', source_repo: '', target: 'main', pipeline: 'success', open_threads: 0, conflicts: false,
  sessions: [], behind: 0, approvals: { state: 'none', need: null, by: [], requested: [], can_approve: false },
  merge: { can_merge: true, can_auto: false, auto_enabled: false, blockers: [] }, jobs: [], threads: [], files: [], activity: [], ...over });
const runningCi = { pipeline: 'running', merge: { can_merge: false, can_auto: true, auto_enabled: false, blockers: ['pipeline_running'] } };

it('o PR com o CI falho volta a ser lido, e o botão aparece quando o CI refeito passa', async () => {
  const failed = { pipeline: 'failed', merge: { can_merge: false, can_auto: false, auto_enabled: false, blockers: ['pipeline_failed'] } };
  let fixed = false;
  routes['GET /api/reviews/detail'] = () => json(review(1, fixed ? {} : failed));
  vi.useFakeTimers();
  await openInbox([plain('pr1', { link: 'https://github.com/dono/repo/pull/1' })]);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_prs_none()));
  fixed = true;
  await pass(60_000);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_prs_ready_one()));
});

it('o PR só mescla depois de confirmar na linha; o que não pode diz o motivo', async () => {
  routes['GET /api/reviews/detail'] = (_init, url) => json(url!.searchParams.get('number') === '1' ? review(1, {})
    : review(2, runningCi));
  routes['POST /api/reviews/action'] = () => json({ ok: true });
  routes['POST /api/assistant/pendings/pr1/resolve'] = closes('pr1');
  await openInbox([plain('pr1', { link: 'https://github.com/dono/repo/pull/1' }), plain('pr2', { link: 'https://github.com/dono/repo/pull/2' })]);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_prs_ready_one()));
  await tap(toggle(m.assistant_inbox_prs_many({ count: 2 })));
  expect(host.textContent).toContain(m.native_review_blocked({ motivos: m.native_review_block_pipeline_running() }));
  expect(inSheet(`${m.assistant_inbox_merge()} Título pr2`)).toBeUndefined();
  await tap(inSheet(`${m.assistant_inbox_merge()} Título pr1`));
  expect(host.textContent).toContain(m.assistant_inbox_merge_confirm({ branch: 'main' }));
  await tap(inSheet(m.comum_cancelar()));
  expect(host.textContent).not.toContain(m.assistant_inbox_merge_confirm({ branch: 'main' }));
  expect(posts()).toEqual([]);
  await tap(inSheet(`${m.assistant_inbox_merge()} Título pr1`));
  await tap(inSheet(`${m.assistant_inbox_merge()} Título pr1`));
  await until(() => expect(host.textContent).not.toContain('Título pr1'));
  expect(posts()).toEqual(['/api/reviews/action', '/api/assistant/pendings/pr1/resolve']);
  expect(JSON.parse(String(calls('/api/reviews/action', 'POST')[0][1]?.body))).toMatchObject({ host: 'github.com', repo: 'dono/repo', number: 1, action: 'merge' });
});

it('o PR com o CI rodando é lido de novo a cada minuto, e o Mesclar aparece sozinho quando fica verde', async () => {
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  let ci: Record<string, unknown> = runningCi;
  routes['GET /api/reviews/detail'] = async () => { await held; return json(review(1, ci)); };
  await openInbox([plain('pr1', { link: 'https://github.com/dono/repo/pull/1' })]);
  // A primeira leitura só responde com o relógio falso ligado: é dela que nasce a contagem do minuto.
  vi.useFakeTimers();
  await act(async () => release());
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_prs_none()));
  await tap(toggle(m.assistant_inbox_prs_one()));
  await pass(50_000);
  expect(calls('/api/reviews/detail')).toHaveLength(1);
  expect(inSheet(`${m.assistant_inbox_merge()} Título pr1`)).toBeUndefined();
  ci = {};
  await pass(15_000);
  await until(() => expect(inSheet(`${m.assistant_inbox_merge()} Título pr1`)).toBeTruthy());
  // Pronto para mesclar não é mais lido de novo.
  await pass(180_000);
  expect(calls('/api/reviews/detail')).toHaveLength(2);
});

it('a primeira leitura do PR que falha oferece Tentar de novo; a releitura que falha mantém o que foi lido', async () => {
  routes['GET /api/reviews/detail'] = unavailable;
  vi.useFakeTimers();
  await openInbox([plain('pr1', { link: 'https://github.com/dono/repo/pull/1' })]);
  await tap(toggle(m.assistant_inbox_prs_one()));
  const retry = () => inSheet(`${m.assistant_retry()} Título pr1`);
  await until(() => expect(retry()).toBeTruthy());
  routes['GET /api/reviews/detail'] = () => json(review(1, runningCi));
  await tap(retry());
  const blocked = m.native_review_blocked({ motivos: m.native_review_block_pipeline_running() });
  await until(() => expect(host.textContent).toContain(blocked));
  routes['GET /api/reviews/detail'] = unavailable;
  const before = calls('/api/reviews/detail').length;
  for (const more of [1, 2]) {
    await pass(60_000);
    await until(() => expect(calls('/api/reviews/detail')).toHaveLength(before + more));
  }
  expect(host.textContent).toContain(blocked);
  expect(retry()).toBeUndefined();
});

// Abre um PR pronto e confirma o merge, com o relógio falso já ligado.
async function refuseMerge(after: Record<string, unknown>) {
  let state: Record<string, unknown> = {};
  routes['GET /api/reviews/detail'] = () => json(review(1, state));
  routes['POST /api/reviews/action'] = () => { state = after; return json({ detail: 'sem permissão' }, 403); };
  await openInbox([plain('pr1', { link: 'https://github.com/dono/repo/pull/1' })]);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_prs_ready_one()));
  await tap(toggle(m.assistant_inbox_prs_one()));
  vi.useFakeTimers();
  await tap(inSheet(`${m.assistant_inbox_merge()} Título pr1`));
  await tap(inSheet(`${m.assistant_inbox_merge()} Título pr1`));
  await until(() => expect(calls('/api/reviews/action', 'POST')).toHaveLength(1));
}

it('a recusa do merge aparece sem o "pronto" ao lado e some quando o PR é relido', async () => {
  await refuseMerge({});
  await until(() => expect(host.textContent).toContain('sem permissão'));
  await until(() => expect(inSheet(`${m.assistant_inbox_merge()} Título pr1`)).toBeTruthy());
  expect(host.textContent).toContain('sem permissão');
  expect(host.textContent).not.toContain(m.native_review_ready());
  await pass(65_000);
  await until(() => expect(host.textContent).not.toContain('sem permissão'));
  expect(host.textContent).toContain(m.native_review_ready());
});

it('a recusa do merge dá lugar ao motivo quando o PR deixou de estar pronto', async () => {
  await refuseMerge(runningCi);
  await until(() => expect(host.textContent).toContain(m.native_review_blocked({ motivos: m.native_review_block_pipeline_running() })));
  await until(() => expect(host.textContent).not.toContain('sem permissão'));
});

// O que ficaram de entregar: Ana deve a entrega, com a cobrança no cartão k3.
const owing = (id: string, over: Record<string, unknown> = {}) => pend({ id, key: id, title: `Entrega ${id}`, quote: 'te mando amanhã', task_card: null,
  owed: { due: '2026-12-14' }, ...over });
const chargeField = () => host.querySelector<HTMLTextAreaElement>(`section textarea[aria-label="${m.assistant_owed_to({ who: 'Ana', source: 'Slack' })}"]`);
const writeCharge = (text: string) => act(async () => { chargeField()!.value = text; chargeField()!.dispatchEvent(new Event('input', { bubbles: true })); });
const cardPosts = () => fetchMock.mock.calls.filter(([url, init]) => init?.method === 'POST' && String(url).includes('/api/assistant/cards/'))
  .map(([url, init]) => [new URL(String(url)).pathname.split('/').at(-1), init?.body ? JSON.parse(String(init.body)) : null]);

it('Cobrar abre a mensagem num campo, e o texto mudado sai junto da aprovação', async () => {
  routes['POST /api/assistant/cards/k3/approve'] = () => { waiting = waiting.filter((p) => p.id !== 'e1'); return json({ ...reply, state: 'sent' }); };
  await openInbox([owing('e1'), owing('e2', { reply_card: null })], [reply]);
  // Duas entregas da mesma pessoa contam uma; sem a cobrança das duas, a linha de apoio não a promete.
  const group = toggle(m.assistant_inbox_owed_one());
  expect(group.getAttribute('aria-label')).toContain(m.assistant_inbox_owed_late());
  await tap(group);
  expect(inSheet(`${m.assistant_owed_charge()} Entrega e2`)).toBeUndefined();
  expect(inSheet(`${m.assistant_owed_arrived()} Entrega e2`)).toBeTruthy();
  await tap(inSheet(`${m.assistant_owed_charge()} Entrega e1`));
  expect(host.textContent).toContain('te mando amanhã');
  expect(host.textContent).not.toContain(m.assistant_pending_last_not_yours());
  expect(chargeField()!.value).toBe('Opa Ana');
  const send = () => inSheet(`${m.assistant_inbox_send_one()} Entrega e1`);
  await writeCharge('  ');
  expect(send().disabled).toBe(true);
  await writeCharge('Ana, conseguiu ver?');
  vi.useFakeTimers();
  await tap(send());
  await tap(inSheet(m.assistant_suggest_undo()));
  await pass(5000);
  expect(cardPosts()).toEqual([]);
  expect(chargeField()!.value).toBe('Ana, conseguiu ver?');
  await tap(send());
  await pass(5000);
  await until(() => expect(cardPosts()).toEqual([['approve', { text: 'Ana, conseguiu ver?' }]]));
  await until(() => expect(host.textContent).not.toContain('Entrega e1'));
});

it('a cobrança recusada continua no campo com o texto escrito', async () => {
  routes['POST /api/assistant/cards/k3/approve'] = (init) => {
    if (JSON.parse(String(init?.body)).text === 'Ana, conseguiu ver?') return json({ detail: { code: 'boom', msg: 'a conversa acabou' } }, 400);
    waiting = [];
    return json({ ...reply, state: 'sent' });
  };
  await openInbox([owing('e1')], [reply]);
  expect(toggle(m.assistant_inbox_owed_one()).getAttribute('aria-label')).toContain(m.assistant_inbox_owed_hint());
  await tap(toggle(m.assistant_inbox_owed_one()));
  await tap(inSheet(`${m.assistant_owed_charge()} Entrega e1`));
  await writeCharge('Ana, conseguiu ver?');
  vi.useFakeTimers();
  await tap(inSheet(`${m.assistant_inbox_send_one()} Entrega e1`));
  await pass(5000);
  await until(() => expect(host.querySelector('section [role="alert"]')?.textContent).toContain('a conversa acabou'));
  expect(chargeField()!.value).toBe('Ana, conseguiu ver?');
  await writeCharge('Opa Ana');
  await tap(inSheet(`${m.assistant_inbox_send_one()} Entrega e1`));
  await pass(5000);
  await until(() => expect(cardPosts()).toEqual([['approve', { text: 'Ana, conseguiu ver?' }], ['approve', { text: 'Opa Ana' }]]));
});

it('a cobrança que trocou enquanto o dono escrevia não sai no primeiro toque', async () => {
  routes['POST /api/assistant/cards/k3/approve'] = () => { waiting = []; return json({ ...reply, state: 'sent' }); };
  useInbox.setState({ written: { 'casa:e1': { text: 'texto para a anterior', reply: 'k-antigo' } } });
  await openInbox([owing('e1')], [reply]);
  await tap(toggle(m.assistant_inbox_owed_one()));
  await tap(inSheet(`${m.assistant_owed_charge()} Entrega e1`));
  expect(chargeField()!.value).toBe('Opa Ana');
  vi.useFakeTimers();
  await tap(inSheet(`${m.assistant_inbox_send_one()} Entrega e1`));
  await pass(5000);
  expect(host.querySelector('section [role="alert"]')?.textContent).toContain(m.assistant_owed_moved());
  expect(cardPosts()).toEqual([]);
  await tap(inSheet(`${m.assistant_inbox_send_one()} Entrega e1`));
  await pass(5000);
  await until(() => expect(cardPosts()).toEqual([['approve', { text: 'Opa Ana' }]]));
});

it('"Já veio" resolve a entrega, com Desfazer', async () => {
  routes['POST /api/assistant/pendings/e1/resolve'] = closes('e1');
  // A cobrança segue aberta no servidor, citada pela entrega fechada: não volta como cartão solto.
  await openInbox([owing('e1')], [reply], ['k3']);
  await tap(toggle(m.assistant_inbox_owed_one()));
  vi.useFakeTimers();
  await tap(inSheet(`${m.assistant_owed_arrived()} Entrega e1`));
  expect(host.textContent).not.toContain('Entrega e1');
  await tap(inSheet(m.assistant_suggest_undo()));
  expect(host.textContent).toContain('Entrega e1');
  await tap(inSheet(`${m.assistant_owed_arrived()} Entrega e1`));
  await pass(5000);
  await until(() => expect(posts()).toEqual(['/api/assistant/pendings/e1/resolve']));
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_empty()));
});

it('no resumo, a entrega tem grupo próprio; Cobrar abre o cartão, e "Já veio" resolve', async () => {
  const owed = pend({ task_card: null, owed: {} });
  messages = summary;
  routes['GET /api/assistant/messages'] = () => json({ messages, pendings: [owed] });
  routes['POST /api/assistant/pendings/p1/resolve'] = () => json({ ...owed, state: 'resolved' });
  await mount(); await pendingsShown();
  expect(host.textContent).toContain(m.assistant_pending_section_owed());
  expect(host.textContent).not.toContain(m.assistant_pending_section_waiting());
  await tap(button(m.assistant_owed_charge()));
  expect(host.textContent).toContain('para Ana: Opa Ana');
  expect(host.textContent).not.toContain(m.assistant_pending_last_not_yours());
  await tap(button(m.assistant_owed_arrived()));
  await until(() => expect(host.textContent).toContain(m.assistant_pending_resolved()));
  expect(calls('/api/assistant/pendings/p1/resolve', 'POST')).toHaveLength(1);
});

it('a sessão que fechou sai da lista pelo "Já resolvi" do detalhe, com Desfazer', async () => {
  routes['POST /api/assistant/pendings/a/answer'] = () => json({ detail: { code: 'assistant_ask_gone', msg: 'x' } }, 409);
  routes['POST /api/assistant/pendings/a/resolve'] = closes('a');
  await openInbox([asking('a')]);
  vi.useFakeTimers();
  await tap(inSheet('Pode seguir a sessao-a'));
  await pass(5000);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_err_gone()));
  await tap(toggle('sessao-a'));
  await tap(inSheet(`${m.assistant_pending_done()} sessao-a`));
  expect(host.textContent).not.toContain('Pergunta a?');
  await tap(inSheet(m.assistant_suggest_undo()));
  expect(host.textContent).toContain('Pergunta a?');
  expect(posts()).toEqual(['/api/assistant/pendings/a/answer']);
  await tap(toggle('sessao-a'));
  await tap(inSheet(`${m.assistant_pending_done()} sessao-a`));
  await pass(5000);
  await until(() => expect(posts()).toEqual(['/api/assistant/pendings/a/answer', '/api/assistant/pendings/a/resolve']));
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_empty()));
});

it('toda linha oferece "Já resolvi" e "Lembrar amanhã"; adiar tira da lista', async () => {
  routes['GET /api/reviews/detail'] = () => json(review(1, runningCi));
  routes['POST /api/assistant/pendings/velha/snooze'] = closes('velha');
  await openInbox([asking('a'), pend({ id: 'msg', task_card: null }), plain('pr1', { link: 'https://github.com/dono/repo/pull/1' }),
    plain('velha', { stale: 'A data passou.' }), plain('solta')], [reply]);
  for (const group of [m.assistant_inbox_replies_one(), m.assistant_inbox_prs_one(), m.assistant_inbox_stale_one()]) await tap(toggle(group));
  for (const title of ['sessao-a', 'Ana', 'Título pr1', 'Título velha', 'Título solta']) {
    await tap(toggle(title));
    expect(sheetButtons(`${m.assistant_pending_done()} ${title}`)).toHaveLength(1);
    expect(sheetButtons(`${m.assistant_pending_remind()} ${title}`)).toHaveLength(1);
  }
  vi.useFakeTimers();
  await tap(inSheet(`${m.assistant_pending_remind()} Título velha`));
  expect(host.textContent).not.toContain('Título velha');
  expect(host.textContent).toContain(m.assistant_inbox_snoozing_one());
  await pass(5000);
  await until(() => expect(calls('/api/assistant/pendings/velha/snooze', 'POST')).toHaveLength(1));
  expect(JSON.parse(String(calls('/api/assistant/pendings/velha/snooze', 'POST')[0][1]?.body))).toEqual({ until: 'tomorrow' });
});

it.each([
  ['PR', { link: 'https://github.com/dono/repo/pull/1' }, () => m.assistant_inbox_prs_one()],
  ['vencida', { stale: 'A data passou.' }, () => m.assistant_inbox_stale_one()],
])('a pendência de %s mostra o rascunho e a tarefa dela, e envia dali', async (_name, over, group) => {
  routes['GET /api/reviews/detail'] = () => json(review(1, runningCi));
  routes['POST /api/assistant/cards/k3/approve'] = () => { waiting = []; return json({ ...reply, state: 'sent' }); };
  await openInbox([plain('x', { ...over, reply_card: 'k3', task_card: 'k4' })], [reply, job]);
  await tap(toggle(group()));
  await tap(toggle('Título x'));
  expect(host.textContent).toContain(reply.preview);
  expect(host.textContent).toContain(job.context);
  expect(inSheet(`${m.assistant_start()} Título x`)).toBeTruthy();
  expect(host.textContent).not.toContain(m.assistant_cards_inbox_title());
  vi.useFakeTimers();
  await tap(inSheet(`${m.assistant_inbox_send_one()} Título x`));
  await pass(5000);
  await until(() => expect(posts()).toEqual(['/api/assistant/cards/k3/approve']));
});

it('o cartão de pendência que não está mais aberta não aparece solto', async () => {
  await openInbox([asking('a')], [reply, action], ['k2', 'k3']);
  expect(host.textContent).toContain('Pergunta a?');
  expect(host.textContent).not.toContain(m.assistant_cards_inbox_title());
});

it('a outra resposta escrita volta ao campo no Desfazer e na falha, também depois de fechar a folha', async () => {
  routes['POST /api/assistant/pendings/a/answer'] = () => json({ detail: { code: 'assistant_ask_refused', msg: 'x' } }, 409);
  await openInbox([asking('a')]);
  const field = otherField;
  await writeOther('sessao-a', 'Só depois do almoço');
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_inbox_other_send()));
  expect(field()).toBeNull();
  await tap(inSheet(m.assistant_suggest_undo()));
  expect(field()!.value).toBe('Só depois do almoço');
  await tap(inSheet(m.assistant_inbox_other_send()));
  await pass(5000);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_err_refused()));
  expect(JSON.parse(String(calls('/api/assistant/pendings/a/answer', 'POST')[0][1]?.body))).toEqual({ text: 'Só depois do almoço', reply: 'r-a' });
  expect(field()!.value).toBe('Só depois do almoço');
  await tap(inSheet(`${m.assistant_inbox_open_session()} sessao-a`));
  expect(field()).toBeNull();
  await tap(button(m.assistant_inbox_chip_many({ count: 24 })));
  await until(() => expect(toggle('sessao-a')).toBeTruthy());
  await tap(toggle('sessao-a'));
  expect(field()!.value).toBe('Só depois do almoço');
});

it('a resposta vai para a pergunta que estava na tela no toque, mesmo que outra chegue no prazo', async () => {
  routes['POST /api/assistant/pendings/a/answer'] = () => json({ detail: { code: 'assistant_ask_moved', msg: 'x' } }, 409);
  await openInbox([asking('a')]);
  vi.useFakeTimers();
  await tap(inSheet('Pode seguir a sessao-a'));
  waiting = [{ ...asking('a'), ask: { session: 'sessao-a', question: 'Pergunta nova?', answers: ['Pode seguir a'], reply: 'r-nova' } } as typeof waiting[number]];
  await changed();
  await until(() => expect(host.textContent).toContain('Pergunta nova?'));
  await pass(5000);
  await until(() => expect(calls('/api/assistant/pendings/a/answer', 'POST')).toHaveLength(1));
  expect(JSON.parse(String(calls('/api/assistant/pendings/a/answer', 'POST')[0][1]?.body))).toEqual({ text: 'Pode seguir a', reply: 'r-a' });
});

it('a pergunta que troca enquanto o dono escreve segura o envio, e o toque seguinte responde à nova', async () => {
  routes['POST /api/assistant/pendings/a/answer'] = closes('a');
  await openInbox([asking('a')]);
  await writeOther('sessao-a', 'Só depois do almoço');
  waiting = [{ ...asking('a'), ask: { session: 'sessao-a', question: 'Pergunta nova?', answers: ['Pode seguir a'], reply: 'r-nova' } } as typeof waiting[number]];
  await changed();
  await until(() => expect(host.textContent).toContain('Pergunta nova?'));
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_inbox_other_send()));
  expect(host.textContent).toContain(m.assistant_inbox_err_moved());
  expect(otherField()!.value).toBe('Só depois do almoço');
  await pass(10_000);
  expect(posts()).toEqual([]);
  await tap(inSheet(m.assistant_inbox_other_send()));
  await pass(5000);
  await until(() => expect(posts()).toEqual(['/api/assistant/pendings/a/answer']));
  expect(JSON.parse(String(calls('/api/assistant/pendings/a/answer', 'POST')[0][1]?.body))).toEqual({ text: 'Só depois do almoço', reply: 'r-nova' });
});

it('a linha com outra resposta escrita fica fora do lote, e o texto continua lá', async () => {
  routes['POST /api/assistant/pendings/b/answer'] = closes('b');
  await openInbox([asking('a'), asking('b')]);
  expect(inSheet(m.assistant_inbox_answer_many({ count: 2 }))).toBeTruthy();
  await writeOther('sessao-a', 'Espera a revisão');
  expect(inSheet(m.assistant_inbox_answer_many({ count: 2 }))).toBeUndefined();
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_inbox_answer_one()));
  await pass(5000);
  await until(() => expect(host.textContent).not.toContain('Pergunta b?'));
  expect(posts()).toEqual(['/api/assistant/pendings/b/answer']);
  expect(otherField()!.value).toBe('Espera a revisão');
});

it('a pergunta com escolha aceita outra resposta, e resposta repetida não colide', async () => {
  const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
  routes['POST /api/assistant/pendings/d/answer'] = closes('d');
  await openInbox([asking('d', ['Sim', 'Sim', 'Não'])]);
  expect(sheetButtons('Sim Título d')).toHaveLength(2);
  expect(errors.mock.calls.flat().join(' ')).not.toContain('same key');
  await writeOther('Título d', 'Só na sexta');
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_inbox_other_send()));
  await pass(5000);
  await until(() => expect(calls('/api/assistant/pendings/d/answer', 'POST')).toHaveLength(1));
  expect(JSON.parse(String(calls('/api/assistant/pendings/d/answer', 'POST')[0][1]?.body))).toEqual({ text: 'Só na sexta', reply: 'r-d' });
});

it('ignorar um cartão não fecha a folha nem manda a resposta que ainda dá para desfazer', async () => {
  routes['POST /api/assistant/cards/dismiss-batch'] = () => json({ dismissal: 'd1', cards: [{ ...action, state: 'hidden' }], open_cards: 0, unseen_cards: 0 });
  routes['POST /api/assistant/cards/restore-batch'] = () => json({ cards: [action], open_cards: 1, unseen_cards: 0 });
  await openInbox([asking('a')], [action]);
  vi.useFakeTimers();
  await tap(inSheet('Pode seguir a sessao-a'));
  await tap(inSheet(m.assistant_cards_inbox_ignore_all()));
  await until(() => expect(sheetButtons(m.assistant_suggest_undo())).toHaveLength(2));
  expect(host.querySelector('section')!.textContent).toContain(m.assistant_cards_inbox_ignored_one());
  expect(host.textContent).not.toContain(m.assistant_cards_inbox_title());
  expect(posts()).toEqual([]);
  // A resposta fica embaixo; o ignorar, em cima dela.
  await tap(sheetButtons(m.assistant_suggest_undo())[1]);
  await until(() => expect(host.textContent).toContain(m.assistant_cards_inbox_title()));
  expect(calls('/api/assistant/cards/restore-batch', 'POST')).toHaveLength(1);
  await tap(inSheet(m.assistant_suggest_undo()));
  await pass(10_000);
  expect(posts()).toEqual([]);
});

it('dois cartões ignorados em seguida têm cada um o seu Desfazer, e a volta que falha aparece na folha', async () => {
  routes['POST /api/assistant/cards/dismiss-batch'] = (init) => {
    const { ids } = JSON.parse(String(init?.body)) as { ids: string[] };
    return json({ dismissal: 'd1', cards: [reply, action].filter((c) => ids.includes(c.id)).map((c) => ({ ...c, state: 'hidden' })), open_cards: 0, unseen_cards: 0 });
  };
  routes['POST /api/assistant/cards/restore-batch'] = () => json({ detail: { code: 'assistant_unavailable', msg: 'x' } }, 503);
  await openInbox([asking('a')], [reply, action]);
  vi.useFakeTimers();
  const ignore = `${m.assistant_cards_inbox_ignore_one()} Slack · send_message`;
  await tap(inSheet(ignore));
  await until(() => expect(sheetButtons(m.assistant_suggest_undo())).toHaveLength(1));
  await tap(inSheet(ignore));
  await until(() => expect(sheetButtons(m.assistant_suggest_undo())).toHaveLength(2));
  await tap(inSheet(m.assistant_suggest_undo()));
  await until(() => expect(host.querySelector('section [role="alert"]')).not.toBeNull());
  // O que não voltou continua com o Desfazer.
  expect(sheetButtons(m.assistant_suggest_undo())).toHaveLength(2);
});

it('a pendência que passa a apontar outro PR não herda a leitura nem a confirmação', async () => {
  const link = (n: number) => ({ link: `https://github.com/dono/repo/pull/${n}` });
  routes['GET /api/reviews/detail'] = (_init, url) => json(review(Number(url!.searchParams.get('number')), {}));
  await openInbox([plain('pr', link(1))]);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_prs_ready_one()));
  await tap(toggle(m.assistant_inbox_prs_one()));
  await tap(inSheet(`${m.assistant_inbox_merge()} Título pr`));
  expect(host.textContent).toContain(m.assistant_inbox_merge_confirm({ branch: 'main' }));
  waiting = [plain('pr', link(2))];
  await changed();
  await until(() => expect(calls('/api/reviews/detail').map(([url]) => new URL(String(url)).searchParams.get('number'))).toEqual(['1', '2']));
  await until(() => expect(inSheet(`${m.assistant_inbox_merge()} Título pr`)).toBeTruthy());
  expect(host.textContent).not.toContain(m.assistant_inbox_merge_confirm({ branch: 'main' }));
  expect(posts()).toEqual([]);
});

it('enquanto a leva sai, o evento não relê a lista; o fim dela relê', async () => {
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  routes['POST /api/assistant/pendings/a/answer'] = async () => { await held; return closes('a')(); };
  await openInbox([asking('a'), asking('b')]);
  vi.useFakeTimers();
  await tap(inSheet('Pode seguir a sessao-a'));
  await pass(5000);
  expect(posts()).toEqual(['/api/assistant/pendings/a/answer']);
  const before = calls('/api/assistant/pendings').length;
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 0, inbox: 23, pendings_rev: 1 })));
  await pass(1000);
  expect(calls('/api/assistant/pendings')).toHaveLength(before);
  await act(async () => release());
  await until(() => expect(calls('/api/assistant/pendings').length).toBeGreaterThan(before));
  await until(() => expect(host.textContent).not.toContain('Pergunta a?'));
  expect(host.textContent).toContain('Pergunta b?');
});

it('os cartões que nenhuma pendência cita ficam no fim, e o ignorar todos só leva esses', async () => {
  routes['POST /api/assistant/cards/dismiss-batch'] = () => json({ dismissal: 'd1', cards: [{ ...action, state: 'hidden' }], open_cards: 1, unseen_cards: 0 });
  await openInbox([pend({ task_card: null })], [reply, action]);
  expect(host.textContent).toContain(m.assistant_inbox_replies_one());
  expect(host.textContent).toContain(m.assistant_cards_inbox_title());
  await tap(inSheet(m.assistant_cards_inbox_ignore_all()));
  await until(() => expect(host.textContent).toContain(m.assistant_cards_inbox_ignored_one()));
  expect(JSON.parse(String(calls('/api/assistant/cards/dismiss-batch', 'POST')[0][1]?.body))).toMatchObject({ ids: ['k2'] });
});

const unavailable = () => json({ detail: { code: 'assistant_unavailable', msg: 'x' } }, 503);
/** Uma volta inteira da fila: o que a resposta já lida ainda ia mostrar, mostrou. */
const settle = () => act(async () => { await new Promise<void>((resolve) => setImmediate(resolve)); });

it('a releitura da lista que falha mantém o que está nela, sem aviso, e a seguinte a atualiza', async () => {
  await openInbox([asking('a')]);
  const event = (rev: number) => act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 0, inbox: 24, pendings_rev: rev })));
  routes['GET /api/assistant/pendings'] = unavailable;
  const before = calls('/api/assistant/pendings').length;
  await event(1);
  await until(() => expect(calls('/api/assistant/pendings').length).toBeGreaterThan(before));
  await settle();
  expect(host.querySelector('section [role="alert"]')).toBeNull();
  expect(host.textContent).toContain('Pergunta a?');
  waiting = [];
  routes['GET /api/assistant/pendings'] = () => json({ pendings: waiting });
  await event(2);
  await until(() => expect(host.textContent).toContain(m.assistant_inbox_empty()));
});

it('servidor anterior à lista de pendências mantém a folha dos cartões abertos, com o texto de antes', async () => {
  routes['GET /api/assistant/cards'] = () => json({ cards: [{ message_id: 'm5', at, card: action }], open_cards: 1, unseen_cards: 0 });
  useAssistantLive.setState({ byServer: { casa: { openCards: 1, changes: 0, running: false, pendingsRev: 0 } } });
  await mount(); await opened();
  await until(() => expect(button(m.assistant_open_cards_one())).toBeTruthy());
  await tap(button(m.assistant_open_cards_one()));
  await until(() => expect(button(m.assistant_cards_inbox_ignore_all())).toBeTruthy());
  expect(host.textContent).toContain(m.assistant_cards_inbox_title());
  expect(host.textContent).not.toContain(m.assistant_inbox_title());
  expect(calls('/api/assistant/pendings')).toHaveLength(0);
});

// A tela por peças (`ASSISTANT_LOOK_API`).
const pieceOf = (id: string, side = 'right') => ({ id, on: true, side });
const lookView = (over: Record<string, unknown> = {}) => ({ rev: 'r1', error: null, characters: ['orb', 'robot', 'futuro'], images: [], undo: null,
  look: { version: 1, character: 'orb', accent: '#7c87e8', surface: 'auto', background: null, personality: 'direct',
    pieces: [pieceOf('needs_you', 'left'), pieceOf('to_open'), pieceOf('reply'), pieceOf('agenda', 'left')] }, ...over });
function withBoard(list: typeof waiting = []) {
  waiting = list;
  routes['GET /api/client-api'] = () => json({ api: 87 });
  routes['GET /api/assistant/look'] = () => json(lookView());
  routes['GET /api/assistant/pendings'] = () => json({ pendings: waiting });
  routes['GET /api/assistant/cards'] = () => json({ cards: [], open_cards: 0, unseen_cards: 0 });
  routes['GET /api/presentations'] = () => json([{ id: 'ap1', title: 'Plano da tela', created: 1, session: 'mock-tela' }]);
}
const boardShown = () => until(() => expect(host.textContent).toContain(m.assistant_board_reply_empty()));
const sent = (path: string, method: string) => calls(path, method).map(([, init]) => JSON.parse(String(init?.body)));

it('com a aparência a tela abre pelas peças: pergunta com o botão da resposta, apresentação para abrir e peça vazia dita', async () => {
  withBoard([asking('a')]);
  routes['POST /api/assistant/pendings/a/answer'] = closes('a');
  await mount(); await boardShown();
  expect(host.textContent).toContain('Pergunta a?');
  expect(host.textContent).toContain(m.assistant_board_sessions_one());
  // A Agenda vem ligada, mas esta máquina é anterior à leitura dela.
  expect(host.textContent).not.toMatch(/agenda/i);
  await tap(button(`${m.assistant_board_open()} Plano da tela`));
  expect(h.push).toHaveBeenCalledWith(expect.stringMatching(/^\/s\/casa\/mock-tela\/page\?id=ap1/));
  vi.useFakeTimers();
  await tap(button('Pode seguir a sessao-a'));
  await pass(5000);
  expect(posts()).toEqual(['/api/assistant/pendings/a/answer']);
});

/** As peças numa máquina que lê a Agenda. */
function withAgenda(agenda: Record<string, unknown>) {
  withBoard();
  routes['GET /api/client-api'] = () => json({ api: 89 });
  routes['GET /api/assistant/agenda'] = () => json({ state: 'ready', day: '2027-01-01', time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone, events: [], ...agenda });
}
// No relógio do aparelho, qualquer que seja o fuso do teste.
const todayAt = (hour: number, minute = 0) => new Date(2027, 0, 1, hour, minute).toISOString();
const meeting = (id: string, from: number, over: Record<string, unknown> = {}) => ({ id, title: `Compromisso ${id}`, start: todayAt(from), end: todayAt(from + 1), all_day: false, ...over });

it('a Agenda mostra a hora e o nome do que ainda não terminou, sem número no título nem no balão', async () => {
  vi.useFakeTimers({ toFake: ['Date'], now: new Date(2027, 0, 1, 10, 30) });
  withAgenda({ events: [meeting('folga', 0, { all_day: true, start: null, end: null }),
    meeting('congresso', 0, { start: new Date(2026, 11, 30, 9).toISOString(), end: new Date(2027, 0, 3, 18).toISOString() }),
    meeting('plantao', 0, { start: new Date(2026, 11, 31, 22).toISOString(), end: todayAt(12) }), meeting('cedo', 8), meeting('agora', 10), meeting('tarde', 14, { title: null })] });
  await mount(); await boardShown();
  await until(() => expect(host.textContent).toContain('Compromisso agora'));
  const row = (label: string) => host.querySelector(`[aria-label="${label}"]`);
  expect(row(`${m.assistant_board_agenda_all_day()}, Compromisso folga`)).toBeTruthy();
  expect(row(`${m.assistant_board_agenda_all_day()}, Compromisso congresso`)).toBeTruthy();
  expect(row(`${m.assistant_board_agenda_until({ time: '12:00' })}, Compromisso plantao`)).toBeTruthy();
  expect(row('10:00, Compromisso agora')).toBeTruthy();
  expect(row(`14:00, ${m.assistant_board_agenda_untitled()}`)).toBeTruthy();
  expect(host.textContent).not.toContain('Compromisso cedo');
  const titles = [...host.querySelectorAll('[role="header"], [role="heading"]')].map((x) => x.textContent?.trim());
  expect(titles).toContain(m.assistant_board_agenda());
  // Compromisso não espera resposta: o balão segue com a última fala.
  expect(balloon().textContent).toContain('Bom dia');
});

it.each([
  ['sem compromisso', [], m.assistant_board_agenda_empty],
  ['com todos terminados', [meeting('cedo', 8)], m.assistant_board_agenda_done],
])('a Agenda %s diz isso', async (_, events, text) => {
  vi.useFakeTimers({ toFake: ['Date'], now: new Date(2027, 0, 1, 12) });
  withAgenda({ events });
  await mount(); await boardShown();
  await until(() => expect(host.textContent).toContain(text()));
});

it.each([
  ['sem conexão abre as integrações da máquina dele', 'missing', m.assistant_board_agenda_missing, m.assistant_board_agenda_connect, '/config/integrations'],
  ['fora do que ele usa abre as configurações', 'excluded', m.assistant_board_agenda_excluded, m.assistant_board_agenda_settings, '/config/assistant'],
])('a Agenda %s', async (_, state, text, action, path) => {
  withAgenda({ state });
  await mount(); await boardShown();
  await until(() => expect(host.textContent).toContain(text()));
  await tap(button(action()));
  expect(h.push).toHaveBeenCalledWith(path);
});

it('a folha Aparência liga e desliga a Agenda na máquina que a lê', async () => {
  withAgenda({});
  await mount(); await boardShown();
  await until(() => expect(host.textContent).toContain(m.assistant_board_agenda_empty()));
  routes['PATCH /api/assistant/look'] = (init) => {
    const { rev: _, ...change } = JSON.parse(String(init?.body));
    return json(lookView({ rev: 'r2', look: { ...lookView().look, ...change } }));
  };
  const toggleAgenda = async () => tap(host.querySelector<HTMLButtonElement>(`section [role="switch"][aria-label="${m.assistant_board_agenda()}"]`) ?? undefined);
  await tap(button(m.assistant_look_title()));
  await toggleAgenda();
  await until(() => expect(host.textContent).not.toContain(m.assistant_board_agenda_empty()));
  await toggleAgenda();
  await until(() => expect(host.textContent).toContain(m.assistant_board_agenda_empty()));
  await until(() => expect(sent('/api/assistant/look', 'PATCH')).toHaveLength(2));
  expect(sent('/api/assistant/look', 'PATCH').map((x) => x.pieces.find((p: { id: string }) => p.id === 'agenda').on)).toEqual([false, true]);
});

it('a conversa inteira abre pelo balão e pelo botão, e volta para as peças', async () => {
  withBoard();
  await mount(); await boardShown();
  expect(host.textContent).not.toContain('Revisar o PR');
  await tap([...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-description') === m.assistant_board_talk_hint()));
  await opened();
  await tap(button(m.assistant_board_back()));
  await boardShown();
  await tap(button(m.assistant_board_talk()));
  await opened();
  await tap(button(m.comum_voltar()));
  await boardShown();
  expect(h.back).not.toHaveBeenCalled();
});

it('o gesto de voltar leva da conversa às peças; outra saída da tela passa', async () => {
  withBoard();
  await mount(); await boardShown();
  expect(h.held).toBeNull();
  await tap(button(m.assistant_board_talk()));
  await opened();
  await act(async () => h.held!({ data: { action: { type: 'POP' } } }));
  await boardShown();
  expect(h.dispatch).not.toHaveBeenCalled();
  await tap(button(m.assistant_board_talk()));
  await act(async () => h.held!({ data: { action: { type: 'POP_TO_TOP' } } }));
  expect(h.dispatch).toHaveBeenCalledWith({ type: 'POP_TO_TOP' });
});

it('o toque na notificação abre na conversa, e não nas peças', async () => {
  withBoard();
  h.params = { server: 'casa', talk: '1' };
  await mount(); await opened();
  await until(() => expect(button(m.assistant_board_back())).toBeTruthy());
  expect(host.textContent).not.toContain(m.assistant_board_reply_empty());
});

const balloon = () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-description') === m.assistant_board_talk_hint())!;
async function sendFromBoard() {
  routes['POST /api/assistant/messages'] = (init) => {
    const owner = { id: 'm9', at, round: null, kind: 'owner', text: JSON.parse(String(init?.body)).text, card: null };
    messages = [...messages, owner];
    return json(owner);
  };
  const input = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_placeholder()}"]`)!;
  await act(async () => { input.value = 'e o vídeo?'; input.dispatchEvent(new Event('input', { bubbles: true })); });
  await tap(button(m.assistant_send()));
  await until(() => expect(calls('/api/assistant/messages', 'POST')).toHaveLength(1));
}
const arrives = (message: Record<string, unknown>) => {
  messages = [...messages, { at, round: 'r9', kind: 'assistant', text: '', card: null, ...message }];
  return act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 0 })));
};

it('a resposta ao que se envia pelas peças aparece no balão', async () => {
  withBoard();
  await mount(); await boardShown();
  await sendFromBoard();
  await arrives({ id: 'm10', text: 'O **vídeo** saiu ontem.' });
  await until(() => expect(balloon().textContent).toContain('O vídeo saiu ontem.'));
});

it('a rodada que falha depois do envio diz o motivo no balão; o aviso que chega sem envio, não', async () => {
  withBoard();
  await mount(); await boardShown();
  await arrives({ id: 'm8', kind: 'system', text: 'Não consegui ler Slack: sem acesso' });
  await until(() => expect(useAssistantSnapshot.getState().chats.casa.messages.at(-1)?.id).toBe('m8'));
  expect(balloon().textContent).not.toContain('sem acesso');
  await sendFromBoard();
  await arrives({ id: 'm10', kind: 'system', text: 'A rodada falhou: conta sem cota' });
  await until(() => expect(balloon().textContent).toContain('A rodada falhou: conta sem cota'));
});

it('a rodada sem novidade tira o balão do trabalho e diz isso, até chegar uma resposta', async () => {
  withBoard();
  await mount(); await boardShown();
  await sendFromBoard();
  status = { ...status, running: true };
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 0, running: true })));
  await until(() => expect(balloon().textContent).toContain(m.assistant_board_working()));
  status = { ...status, running: false };
  await arrives({ id: 'm10', kind: 'quiet', text: 'Nada novo.' });
  await until(() => expect(balloon().textContent).toContain('Nada novo.'));
  expect(balloon().textContent).not.toContain(m.assistant_board_working());
  await arrives({ id: 'm11', text: 'O vídeo saiu.' });
  await arrives({ id: 'm12', kind: 'quiet', text: 'Nada novo.' });
  await until(() => expect(useAssistantSnapshot.getState().chats.casa.messages.at(-1)?.id).toBe('m12'));
  expect(balloon().textContent).toContain('O vídeo saiu.');
  expect(balloon().textContent).not.toContain('Nada novo.');
});

it('a resposta que é só um cartão pede a aprovação no balão, e o toque abre a conversa com ele', async () => {
  withBoard();
  await mount(); await boardShown();
  await sendFromBoard();
  await arrives({ id: 'm10', card: { ...action, id: 'k9', preview: 'O vídeo segue amanhã.' } });
  await arrives({ id: 'm11', text: 'Mais uma coisa.' });
  await until(() => expect(balloon().textContent).toContain('Mais uma coisa.'));
  expect(balloon().textContent).toContain(m.assistant_board_card_action({ text: 'O vídeo segue amanhã.' }));
  await tap(balloon());
  await opened();
  expect(host.textContent).toContain('O vídeo segue amanhã.');
  // A lista é invertida: a última mensagem é a 0, e a do cartão vem logo acima.
  expect(h.scrollToIndex).toHaveBeenCalledWith(expect.objectContaining({ index: 1 }));
});

async function missedJump() {
  withBoard();
  await mount(); await boardShown();
  await sendFromBoard();
  await arrives({ id: 'm10', card: { ...action, id: 'k9', preview: 'O vídeo segue amanhã.' } });
  await arrives({ id: 'm11', text: 'Mais uma coisa.' });
  await until(() => expect(balloon().textContent).toContain('Mais uma coisa.'));
  h.scrollToIndex.mockImplementation(({ index }: { index: number }) => h.list.onScrollToIndexFailed!({ index, averageItemLength: 0 }));
  await tap(balloon());
  await opened();
  expect(h.scrollToIndex).toHaveBeenCalledTimes(1);
}
const measured = () => act(async () => h.list.onContentSizeChange!());

it('o salto ao cartão que falha se repete quando a lista mede mais linhas, até acertar', async () => {
  await missedJump();
  await measured();
  h.scrollToIndex.mockImplementation(() => {});
  await measured();
  expect(h.scrollToIndex).toHaveBeenCalledTimes(3);
  expect(h.scrollToIndex).toHaveBeenLastCalledWith(expect.objectContaining({ index: 1 }));
  await measured();
  expect(h.scrollToIndex).toHaveBeenCalledTimes(3);
});

it.each([
  ['o dedo que rola a conversa', () => act(async () => h.list.onScrollBeginDrag!())],
  ['a volta às peças', async () => { await tap(button(m.assistant_board_back())); await boardShown(); }],
])('%s encerra o salto pendente', async (_, leave) => {
  await missedJump();
  await leave();
  await measured();
  expect(h.scrollToIndex).toHaveBeenCalledTimes(1);
});

it('o salto que nunca acerta para de tentar', async () => {
  await missedJump();
  for (let i = 0; i < 40; i++) await measured();
  const tries = h.scrollToIndex.mock.calls.length;
  expect(tries).toBeLessThan(40);
  await measured();
  expect(h.scrollToIndex).toHaveBeenCalledTimes(tries);
});

it('o resumo volta ao balão, com a fala embaixo, quando muda a conta do que espera', async () => {
  withBoard();
  await mount(); await boardShown();
  await sendFromBoard();
  await arrives({ id: 'm10', text: 'O vídeo saiu ontem.' });
  await until(() => expect(balloon().textContent).toContain('O vídeo saiu ontem.'));
  expect(balloon().textContent).not.toContain(m.assistant_board_sessions_one());
  waiting = [asking('a')];
  await changed();
  await until(() => expect(balloon().textContent).toContain(m.assistant_board_sessions_one()));
  expect(balloon().textContent).toContain('O vídeo saiu ontem.');
});

const waitingSession = (question: string, last_activity: number) => {
  useSessions.getState().rows = [{ serverId: 'casa', serverLabel: 'Casa', name: 'sessao-a', state: 'awaiting_input', question, last_activity }] as never;
};
it('com uma máquina sem resposta, a peça vazia diz que não sabe em vez de dizer que nada espera', async () => {
  withBoard();
  useSessions.getState().byServer = [{ server: { id: 'longe' }, sessions: [], loaded: true, error: 'offline' }] as never;
  await mount(); await boardShown();
  expect(host.textContent).toContain(m.assistant_board_unknown());
  expect(host.textContent).not.toContain(m.assistant_board_needs_you_empty());
});

it.each([
  ['encerrado', { server: { id: 'convite', invite: true, inviteEnded: true }, sessions: [], loaded: false, error: null }],
  ['fora do ar', { server: { id: 'convite', invite: true }, sessions: [], loaded: false, error: 'offline' }],
])('o convite %s não deixa a peça carregando nem sem saber', async (_, bucket) => {
  withBoard();
  useSessions.getState().byServer = [bucket] as never;
  await mount(); await boardShown();
  expect(host.textContent).toContain(m.assistant_board_needs_you_empty());
  expect(host.textContent).not.toContain(m.assistant_board_unknown());
});

it('a sessão que pergunta com mais de uma resposta entra na conta do balão', async () => {
  withBoard([asking('a'), asking('b', ['Sim', 'Não'])]);
  await mount(); await boardShown();
  expect(balloon().textContent).toContain(m.assistant_board_sessions_many({ count: 2 }));
});

it('a nota da linha tem um tamanho só, também na lista, na citação e nos títulos', async () => {
  withBoard([plain('x', { why: '- um item' })]);
  await mount(); await boardShown();
  const style = h.markdownStyles.get('- um item')!;
  const sizes = ['paragraph', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'list', 'blockquote'].map((block) => style[block]?.fontSize);
  expect(sizes).toEqual(sizes.map(() => expect.any(Number)));
  expect(new Set(sizes).size).toBe(1);
});

it('o código entre crases da nota se escreve na cor do texto da peça, e não na do botão', async () => {
  withBoard([plain('x', { why: 'rode `npm`' })]);
  const view = lookView();
  routes['GET /api/assistant/look'] = () => json({ ...view, look: { ...view.look, accent: '#000000', surface: 'dark' } });
  await mount(); await boardShown();
  expect(h.markdownStyles.get('rode `npm`')?.code.color).toBe(assistantLookColors('#000000', 'dark').text);
});

it('com as peças na tela, a releitura automática que falha não avisa nem tira nada', async () => {
  withBoard([asking('a')]);
  await mount(); await boardShown();
  await until(() => expect(useAssistantSnapshot.getState().chats.casa?.messages).toBeTruthy());
  const paths = ['/api/assistant/pendings', '/api/assistant/messages', '/api/assistant/look'];
  const before = paths.map((path) => calls(path).length);
  for (const path of paths) routes[`GET ${path}`] = unavailable;
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 0, inbox: 24, pendings_rev: 1, look_rev: 'x2' })));
  await until(() => paths.forEach((path, i) => expect(calls(path).length).toBeGreaterThan(before[i])));
  await settle();
  expect(host.querySelector('[role="alert"]')).toBeNull();
  expect(host.textContent).toContain('Pergunta a?');
});

const openSessionA = () => button(`${m.assistant_board_open()} sessao-a`);

it('a sessão respondida volta quando faz outra pergunta, mesmo com a pendência fechada depois dela', async () => {
  withBoard([asking('a')]);
  routes['POST /api/assistant/pendings/a/answer'] = closes('a');
  waitingSession('Pergunta a?', 1);
  await mount(); await boardShown();
  vi.useFakeTimers();
  await tap(button('Pode seguir a sessao-a'));
  await pass(5000);
  await pass(100);
  expect(posts()).toEqual(['/api/assistant/pendings/a/answer']);
  expect(openSessionA()).toBeUndefined();
  waitingSession('E o teste?', 2);
  await changed();
  await pass(100);
  expect(openSessionA()).toBeTruthy();
  expect(host.textContent).toContain('E o teste?');
});

it('fechar o PR de uma sessão não esconde a pergunta que ela faz', async () => {
  withBoard([plain('pr1', { link: 'https://github.com/dono/repo/pull/1', session: 'sessao-a' })]);
  routes['POST /api/assistant/pendings/pr1/resolve'] = closes('pr1');
  waitingSession('Pergunta a?', 1);
  await mount(); await boardShown();
  expect(openSessionA()).toBeTruthy();
  await tap(toggle('Título pr1'));
  vi.useFakeTimers();
  await tap(button(`${m.assistant_pending_done()} Título pr1`));
  await pass(5000);
  await pass(100);
  expect(posts()).toEqual(['/api/assistant/pendings/pr1/resolve']);
  expect(host.textContent).not.toContain('Título pr1');
  expect(openSessionA()).toBeTruthy();
});

it.each([['desligada vira aviso do app', 'x', false], ['ligada fica só na linha', 'y', true]])('com a folha fechada, a falha da peça %s', async (_, id, on) => {
  withBoard([asking(id), asking('b')]);
  routes['GET /api/assistant/look'] = () => json(lookView({ look: { ...lookView().look, pieces: [{ ...pieceOf('needs_you', 'left'), on }, pieceOf('to_open'), pieceOf('reply')] } }));
  routes[`POST /api/assistant/pendings/${id}/answer`] = () => json({ detail: { code: 'assistant_ask_moved', msg: 'x' } }, 409);
  await mount(); await boardShown();
  await changed();
  await until(() => expect(button(m.assistant_inbox_chip_many({ count: 24 }))).toBeTruthy());
  await tap(button(m.assistant_inbox_chip_many({ count: 24 })));
  await until(() => expect(inSheet(`Pode seguir ${id} sessao-${id}`)).toBeTruthy());
  vi.useFakeTimers();
  await tap(inSheet(`Pode seguir ${id} sessao-${id}`));
  await tap([...host.querySelectorAll<HTMLButtonElement>('section button[aria-expanded]')].find((b) => b.textContent?.startsWith('sessao-b')));
  await tap(inSheet(`${m.assistant_inbox_open_session()} sessao-b`));
  expect(host.querySelector('section')).toBeNull();
  await pass(5000);
  await until(() => expect(posts()).toEqual([`/api/assistant/pendings/${id}/answer`]));
  await pass(100);
  const notice = `Título ${id}: ${m.assistant_inbox_err_moved()}`;
  expect(vi.mocked(toast.erro).mock.calls.flat().includes(notice)).toBe(!on);
  expect(host.textContent!.includes(m.assistant_inbox_err_moved())).toBe(on);
});

it('a sessão que uma pendência já pergunta aparece uma vez, com a máquina, e não volta depois de respondida', async () => {
  withBoard([asking('a'), asking('d', ['Renova', 'Usa a outra'])]);
  routes['POST /api/assistant/pendings/a/answer'] = closes('a');
  useSessions.getState().rows = ['sessao-a', 'sessao-z'].map((name) => ({ serverId: 'casa', serverLabel: 'Casa', name, state: 'awaiting_input', question: `Espera ${name}`, last_activity: 1 })) as never;
  await mount(); await boardShown();
  const openRow = (name: string) => button(`${m.assistant_board_open()} ${name}`);
  expect(openRow('sessao-z')).toBeTruthy();
  expect(openRow('sessao-a')).toBeUndefined();
  // Com várias respostas a linha também é da sessão, com a máquina e a pergunta.
  expect(button('Renova sessao-d')).toBeTruthy();
  expect(toggle('sessao-d').textContent).toMatch(/Casa.*Pergunta d\?/);
  vi.useFakeTimers();
  await tap(button('Pode seguir a sessao-a'));
  await pass(5000);
  expect(posts()).toEqual(['/api/assistant/pendings/a/answer']);
  await pass(100);
  expect(button('Pode seguir a sessao-a')).toBeUndefined();
  expect(openRow('sessao-a')).toBeUndefined();
});

it('máquina anterior à aparência fica na tela de hoje, sem pedir a aparência', async () => {
  routes['GET /api/client-api'] = () => json({ api: 86 });
  await mount(); await opened();
  expect(button(m.assistant_look_title())).toBeUndefined();
  expect(calls('/api/assistant/look')).toHaveLength(0);
});

it('a peça que não pôde ser lida diz o motivo, e o Tentar de novo a traz', async () => {
  withBoard();
  routes['GET /api/presentations'] = () => json({ detail: { code: 'erro_pagina_falhou', msg: 'disco' } }, 500);
  await mount();
  const retry = () => button(`${m.assistant_retry()} ${m.assistant_board_to_open()}`);
  await until(() => expect(retry()).toBeTruthy());
  routes['GET /api/presentations'] = () => json([]);
  await tap(retry());
  await until(() => expect(host.textContent).toContain(m.assistant_board_to_open_empty()));
});

it('o Tentar de novo que falha avisa também na peça que já tinha conteúdo', async () => {
  withBoard([asking('a')]);
  routes['GET /api/presentations'] = unavailable;
  await mount();
  const retry = (piece: string) => button(`${m.assistant_retry()} ${piece}`);
  await until(() => expect(retry(m.assistant_board_to_open())).toBeTruthy());
  await until(() => expect(host.textContent).toContain('Pergunta a?'));
  routes['GET /api/assistant/pendings'] = unavailable;
  await tap(retry(m.assistant_board_to_open()));
  await until(() => expect(retry(m.assistant_board_needs_you())).toBeTruthy());
  expect(host.textContent).toContain('Pergunta a?');
});

it('a máquina do Assistente fora do ar mostra a última aparência dela e diz qual é', async () => {
  withBoard();
  useAssistantLook.setState({ owner: 'casa', byServer: { casa: { view: lookView() as never, jobs: [], failed: null } } });
  routes['GET /api/assistant'] = () => json({ detail: { code: 'assistant_unavailable', msg: 'x' } }, 503);
  await mount();
  await until(() => expect(host.textContent).toContain(m.assistant_board_offline({ machine: 'Casa' })));
  expect(host.textContent).toContain(m.assistant_board_needs_you());
  routes['GET /api/assistant'] = () => json(status);
  await tap(button(m.assistant_retry()));
  await boardShown();
});

it('com outra máquina respondendo, a do Assistente fora do ar ainda é a que falta', async () => {
  withBoard();
  useServers.setState({ servers: [casa, note], activeId: 'note' });
  useAssistantLook.setState({ owner: 'casa', byServer: { casa: { view: lookView() as never, jobs: [], failed: null } } });
  routes['GET casa.test/api/assistant'] = () => json({ detail: { code: 'assistant_unavailable', msg: 'x' } }, 503);
  routes['GET note.test/api/assistant'] = () => json({ ...status, settings: { ...settings, enabled: false } });
  await mount();
  await until(() => expect(host.textContent).toContain(m.assistant_board_offline({ machine: 'Casa' })));
  expect(host.textContent).toContain(m.assistant_board_needs_you());
  expect(host.textContent).not.toContain(m.assistant_off_title());
});

it('a aparência que mudou em outro lugar é relida; o arquivo quebrado diz a linha e volta ao último que funcionou', async () => {
  withBoard();
  await mount(); await boardShown();
  routes['GET /api/assistant/look'] = () => json(lookView({ rev: 'r2', error: { line: 4, message: 'vírgula sobrando' } }));
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: false, open_cards: 0, look_rev: 'x2' })));
  await until(() => expect(host.textContent).toContain(m.assistant_look_broken({ line: 4, reason: 'vírgula sobrando' })));
  routes['POST /api/assistant/look/restore'] = () => json(lookView({ rev: 'r3' }));
  await tap(button(m.assistant_look_title()));
  await tap(inSheet(m.assistant_look_restore()));
  await until(() => expect(button(m.assistant_look_restore())).toBeUndefined());
  expect(sent('/api/assistant/look/restore', 'POST')).toEqual([{ rev: 'r2' }]);
});

it('na folha Aparência cada toque já grava, e só aparece o que este app sabe desenhar', async () => {
  withBoard();
  let view = lookView();
  routes['PATCH /api/assistant/look'] = (init) => {
    const { rev: _, ...change } = JSON.parse(String(init?.body));
    view = { ...view, rev: `${view.rev}+`, look: { ...view.look, ...change } };
    return json(view);
  };
  await mount(); await boardShown();
  await tap(button(m.assistant_look_title()));
  expect(host.querySelectorAll('section [role="switch"]')).toHaveLength(3);
  expect(host.querySelector('section')?.textContent).not.toContain('futuro');
  await tap(inSheet(m.assistant_look_character_robot()));
  await tap(inSheet(m.assistant_look_color_teal()));
  await tap(host.querySelector<HTMLButtonElement>(`section [role="switch"][aria-label="${m.assistant_board_reply()}"]`) ?? undefined);
  await until(() => expect(sent('/api/assistant/look', 'PATCH')).toHaveLength(3));
  expect(sent('/api/assistant/look', 'PATCH').map((x) => x.rev)).toEqual(['r1', 'r1+', 'r1++']);
  expect(view.look).toMatchObject({ character: 'robot', accent: '#2ec4b6' });
  // A peça que não aparece volta ao servidor como veio.
  expect(view.look.pieces).toEqual([pieceOf('needs_you', 'left'), pieceOf('to_open'), { ...pieceOf('reply'), on: false }, pieceOf('agenda', 'left')]);
  await until(() => expect(host.textContent).not.toContain(m.assistant_board_reply_empty()));
});

const radio = (label: string) => host.querySelector<HTMLButtonElement>(`section [role="radio"][aria-label="${label}"]`) ?? undefined;

it('a personalidade grava no toque, e o Escrever abre o texto, que grava na pausa', async () => {
  withBoard();
  routes['GET /api/client-api'] = () => json({ api: 88 });
  let view = lookView();
  routes['PATCH /api/assistant/look'] = (init) => {
    const { rev: _, ...change } = JSON.parse(String(init?.body));
    view = { ...view, rev: `${view.rev}+`, look: { ...view.look, ...change } };
    return json(view);
  };
  routes['GET /api/assistant/look/personality'] = () => json({ text: 'Fale pouco.', rev: 't1' });
  routes['PUT /api/assistant/look/personality'] = (init) => json({ text: JSON.parse(String(init?.body)).text, rev: 't2' });
  await mount(); await boardShown();
  await tap(button(m.assistant_look_title()));
  await until(() => expect(radio(m.assistant_personality_direct())?.getAttribute('aria-checked')).toBe('true'));
  await tap(radio(m.assistant_personality_calm()));
  await tap(radio(m.assistant_personality_own()));
  await until(() => expect(sent('/api/assistant/look', 'PATCH')).toEqual([{ rev: 'r1', personality: 'calm' }, { rev: 'r1+', personality: 'own' }]));
  const field = () => host.querySelector<HTMLTextAreaElement>(`section textarea[aria-label="${m.assistant_personality_label()}"]`)!;
  await until(() => expect(field()?.value).toBe('Fale pouco.'));
  vi.useFakeTimers();
  await act(async () => { field().value = 'Fale muito.'; field().dispatchEvent(new Event('input', { bubbles: true })); });
  expect(host.textContent).toContain(m.assistant_page_count({ count: 11, max: 2000 }));
  await pass(1000);
  expect(sent('/api/assistant/look/personality', 'PUT')).toEqual([{ rev: 't1', text: 'Fale muito.' }]);
});

const drawingState = (over: Record<string, unknown> = {}) => ({ state: 'idle', id: null, source: null, description: null, error: null, available: true, ...over });
/** A folha Aparência aberta numa máquina que cria personagens; `drawing` é o que ela responde sobre o desenho. */
async function openCreator(drawing: Record<string, unknown> = {}, own: string[] = ['character-a.png']) {
  withBoard();
  routes['GET /api/client-api'] = () => json({ api: 90 });
  routes['GET /api/assistant/agenda'] = () => json({ state: 'missing', day: '2027-01-01', time_zone: 'UTC', events: [] });
  routes['GET /api/assistant/look'] = () => json(lookView({ own_characters: own }));
  routes['GET /api/assistant/look/drawing'] = () => json(drawingState(drawing));
  await mount(); await boardShown();
  await tap(button(m.assistant_look_title()));
  await until(() => expect(calls('/api/assistant/look/drawing')).not.toHaveLength(0));
  await settle();
}
const picked = (uri: string) => ({ canceled: false, assets: [{ uri, type: 'image', fileName: 'x.png', mimeType: 'image/png', fileSize: 9, width: 1, height: 1 }] });
const wornFile = (init?: RequestInit) => lookView({ rev: 'r2', undo: 'u1', own_characters: ['character-a.png', 'character-b.png'],
  look: { ...lookView().look, ...(init ? { character: JSON.parse(String(init.body)).character } : {}) } });

it('máquina anterior ao personagem próprio não o oferece nem pergunta pelo desenho', async () => {
  withBoard();
  routes['GET /api/client-api'] = () => json({ api: 89 });
  routes['GET /api/assistant/agenda'] = () => json({ state: 'missing', day: '2027-01-01', time_zone: 'UTC', events: [] });
  routes['GET /api/assistant/look'] = () => json(lookView({ own_characters: ['character-a.png'] }));
  await mount(); await boardShown();
  await tap(button(m.assistant_look_title()));
  expect(radio(m.assistant_look_character_robot())).toBeTruthy();
  expect(radio(m.assistant_create_mine({ n: 1 }))).toBeUndefined();
  expect(inSheet(m.assistant_create_tile())).toBeUndefined();
  expect(calls('/api/assistant/look/drawing')).toHaveLength(0);
});

it('a imagem da pessoa vai para a máquina, já fica em uso e traz o Desfazer', async () => {
  await openCreator();
  routes['POST /api/assistant/look/characters'] = () => json({ file: 'character-b.png' });
  routes['PATCH /api/assistant/look'] = (init) => json(wornFile(init));
  routes['POST /api/assistant/look/undo'] = () => json(lookView({ rev: 'r3', own_characters: ['character-a.png', 'character-b.png'] }));
  picker.launchImageLibraryAsync.mockResolvedValue(picked('file:///gato.png'));
  await tap(inSheet(m.assistant_create_tile()));
  await tap(inSheet(m.assistant_create_image()));
  await until(() => expect(radio(m.assistant_create_mine({ n: 2 }))?.getAttribute('aria-checked')).toBe('true'));
  const [, upload] = calls('/api/assistant/look/characters', 'POST')[0];
  expect(upload).toMatchObject({ body: 'file:///gato.png', headers: { 'Content-Type': 'image/png' } });
  expect(sent('/api/assistant/look', 'PATCH')).toEqual([{ rev: 'r1', character: 'own:character-b.png' }]);
  await until(() => expect(inSheet(m.assistant_create_image())).toBeUndefined());
  await tap(inSheet(m.comum_desfazer()));
  await until(() => expect(sent('/api/assistant/look/undo', 'POST')).toEqual([{ id: 'u1' }]));
});

it('a imagem recusada diz o motivo no diálogo e não troca o personagem', async () => {
  await openCreator();
  routes['POST /api/assistant/look/characters'] = () => json({ detail: { code: 'look_image_unsupported', msg: 'tipo não aceito' } }, 415);
  picker.launchImageLibraryAsync.mockResolvedValue(picked('file:///gato.gif'));
  await tap(inSheet(m.assistant_create_tile()));
  await tap(inSheet(m.assistant_create_image()));
  await until(() => expect(host.querySelector('section [role="alert"]')?.textContent).toBe(m.assistant_look_image_unsupported()));
  expect(inSheet(m.assistant_create_image())).toBeTruthy();
  expect(calls('/api/assistant/look', 'PATCH')).toHaveLength(0);
});

it('a foto só é pedida depois do aviso, e o desenho é acompanhado até ficar pronto e ser usado', async () => {
  await openCreator();
  await tap(inSheet(m.assistant_create_tile()));
  await tap(inSheet(m.assistant_create_photo()));
  expect(host.textContent).toContain(m.assistant_create_photo_notice());
  expect(picker.launchCameraAsync).not.toHaveBeenCalled();
  routes['POST /api/assistant/look/drawing'] = () => json(drawingState({ state: 'drawing', id: 'd1', source: 'photo' }));
  picker.launchCameraAsync.mockResolvedValue(picked('file:///eu.jpg'));
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_create_take_photo()));
  await until(() => expect(host.textContent).toContain(m.assistant_create_drawing_hint()));
  expect(calls('/api/assistant/look/drawing', 'POST')[0][1]).toMatchObject({ body: 'file:///eu.jpg', headers: { 'Content-Type': 'image/png' } });
  routes['GET /api/assistant/look/drawing'] = () => json(drawingState({ state: 'ready', id: 'd1', source: 'photo' }));
  await pass(2000);
  await until(() => expect(inSheet(m.assistant_create_use())).toBeTruthy());
  // A foto já foi apagada: outro desenho pede outra foto.
  expect(inSheet(m.assistant_create_again())).toBeUndefined();
  expect(inSheet(m.assistant_create_pick_other())).toBeTruthy();
  const reads = calls('/api/assistant/look/drawing').length;
  await pass(10_000);
  expect(calls('/api/assistant/look/drawing')).toHaveLength(reads);
  routes['POST /api/assistant/look/drawing/use'] = () => json(lookView({ rev: 'r2', undo: 'u1', own_characters: ['character-a.png', 'character-b.png'],
    look: { ...lookView().look, character: 'own:character-b.png' } }));
  await tap(inSheet(m.assistant_create_use()));
  await until(() => expect(radio(m.assistant_create_mine({ n: 2 }))?.getAttribute('aria-checked')).toBe('true'));
  expect(sent('/api/assistant/look/drawing/use', 'POST')).toEqual([{ id: 'd1', rev: 'r1' }]);
  await until(() => expect(inSheet(m.assistant_create_use())).toBeUndefined());
  expect(inSheet(m.assistant_create_tile())).toBeTruthy();
});

it('fechar não cancela: a casa da grade diz em que pé está, e tocar nela volta ao desenho, que se cancela ali', async () => {
  await openCreator({ state: 'drawing', id: 'd1', source: 'description', description: 'Um gato' });
  await until(() => expect(inSheet(m.assistant_create_drawing())).toBeTruthy());
  await tap(inSheet(m.assistant_create_drawing()));
  expect(host.textContent).toContain(m.assistant_create_drawing_hint());
  // O do cartão; o primeiro é o fundo.
  expect(sheetButtons(m.native_close())).toHaveLength(2);
  await tap(sheetButtons(m.native_close())[1]);
  expect(host.textContent).not.toContain(m.assistant_create_drawing_hint());
  expect(calls('/api/assistant/look/drawing', 'DELETE')).toHaveLength(0);
  await tap(inSheet(m.assistant_create_drawing()));
  routes['DELETE /api/assistant/look/drawing'] = () => json(drawingState());
  await tap(inSheet(m.comum_cancelar()));
  await until(() => expect(inSheet(m.assistant_create_describe())).toBeTruthy());
  expect(calls('/api/assistant/look/drawing', 'DELETE').map(([url]) => new URL(String(url)).searchParams.get('id'))).toEqual(['d1']);
  expect(inSheet(m.assistant_create_tile())).toBeTruthy();
});

it('a descrição não enviada continua lá depois de fechar a folha, e o de novo manda a mesma', async () => {
  await openCreator();
  const field = () => host.querySelector<HTMLTextAreaElement>(`section textarea[aria-label="${m.assistant_create_describe_field()}"]`)!;
  const describe = async () => { await tap(inSheet(m.assistant_create_tile())); await tap(inSheet(m.assistant_create_describe())); };
  await describe();
  expect(inSheet(m.assistant_create_draw())?.disabled).toBe(true);
  await act(async () => { field().value = 'Um gato de astronauta'; field().dispatchEvent(new Event('input', { bubbles: true })); });
  await act(async () => h.sheetClosed!());
  expect(host.querySelector('section')).toBeNull();
  await tap(button(m.assistant_look_title()));
  await describe();
  expect(field().value).toBe('Um gato de astronauta');
  routes['POST /api/assistant/look/drawing'] = () => json(drawingState({ state: 'failed', id: 'd1', source: 'description', description: 'Um gato de astronauta',
    error: { code: 'look_drawing_failed', msg: 'o programa caiu' } }));
  await tap(inSheet(m.assistant_create_draw()));
  await until(() => expect(host.textContent).toContain('o programa caiu'));
  expect(host.textContent).toContain(m.assistant_create_err_failed());
  await tap(inSheet(m.assistant_create_again()));
  await until(() => expect(sent('/api/assistant/look/drawing', 'POST')).toEqual(Array(2).fill({ description: 'Um gato de astronauta' })));
});

it('o pedido recusado porque outro aparelho já desenha mostra esse desenho', async () => {
  await openCreator();
  await tap(inSheet(m.assistant_create_tile()));
  await tap(inSheet(m.assistant_create_photo()));
  routes['POST /api/assistant/look/drawing'] = () => json({ detail: { code: 'look_drawing_busy', msg: 'x' } }, 409);
  routes['GET /api/assistant/look/drawing'] = () => json(drawingState({ state: 'drawing', id: 'd9', source: 'description', description: 'Uma arara' }));
  picker.launchImageLibraryAsync.mockResolvedValue(picked('file:///eu.jpg'));
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_create_pick_photo()));
  await until(() => expect(host.textContent).toContain(m.assistant_create_drawing_hint()));
  expect(host.textContent).toContain(m.assistant_create_err_busy());
  // Terminado o do outro aparelho, a recusa não vale mais, e o passo da foto não volta.
  routes['GET /api/assistant/look/drawing'] = () => json(drawingState({ state: 'ready', id: 'd9', source: 'description', description: 'Uma arara' }));
  await pass(2000);
  await until(() => expect(inSheet(m.assistant_create_use())).toBeTruthy());
  expect(host.textContent).not.toContain(m.assistant_create_err_busy());
});

it('o desenho que começou em outro aparelho aparece ao abrir o diálogo', async () => {
  await openCreator();
  routes['GET /api/assistant/look/drawing'] = () => json(drawingState({ state: 'drawing', id: 'd9', source: 'description', description: 'Uma arara' }));
  await tap(inSheet(m.assistant_create_tile()));
  await until(() => expect(host.textContent).toContain(m.assistant_create_drawing_hint()));
});

it.each([
  ['que entrou mostra o desenho, sem erro', { state: 'drawing', id: 'd2', source: 'description', description: 'Um gato' }, true],
  ['que não entrou diz o erro e mantém o texto', {}, false],
])('o pedido sem resposta %s', async (_, after, entered) => {
  definirSemPrazo(() => true);
  await openCreator();
  await tap(inSheet(m.assistant_create_tile()));
  await tap(inSheet(m.assistant_create_describe()));
  const field = () => host.querySelector<HTMLTextAreaElement>(`section textarea[aria-label="${m.assistant_create_describe_field()}"]`);
  await act(async () => { field()!.value = 'Um gato'; field()!.dispatchEvent(new Event('input', { bubbles: true })); });
  routes['POST /api/assistant/look/drawing'] = () => { throw new TypeError('sem rede'); };
  routes['GET /api/assistant/look/drawing'] = () => json(drawingState(after));
  const before = calls('/api/assistant/look/drawing').length;
  await tap(inSheet(m.assistant_create_draw()));
  await until(() => expect(calls('/api/assistant/look/drawing').length).toBeGreaterThan(before));
  await settle();
  expect(host.textContent!.includes(m.assistant_create_drawing_hint())).toBe(entered);
  expect(host.querySelector('section [role="alert"]') === null).toBe(entered);
  expect(field()?.value).toBe(entered ? undefined : 'Um gato');
});

it.each([
  ['até a máquina responder, sem pedir outro', false],
  ['só enquanto a folha está aberta', true],
])('sem resposta do pedido nem da releitura, segue relendo %s', async (_, leaves) => {
  definirSemPrazo(() => true);
  await openCreator();
  await tap(inSheet(m.assistant_create_tile()));
  await tap(inSheet(m.assistant_create_photo()));
  const offline = () => { throw new TypeError('sem rede'); };
  routes['POST /api/assistant/look/drawing'] = offline;
  routes['GET /api/assistant/look/drawing'] = offline;
  picker.launchImageLibraryAsync.mockResolvedValue(picked('file:///eu.jpg'));
  const reads = () => calls('/api/assistant/look/drawing').length;
  const before = reads();
  vi.useFakeTimers();
  await tap(inSheet(m.assistant_create_pick_photo()));
  await until(() => expect(reads()).toBeGreaterThan(before));
  const first = reads();
  await pass(2000);
  await until(() => expect(reads()).toBeGreaterThan(first));
  expect(host.querySelector('section [role="alert"]')).toBeTruthy();
  if (leaves) await act(async () => h.sheetClosed!());
  routes['GET /api/assistant/look/drawing'] = () => json(drawingState({ state: 'drawing', id: 'd1', source: 'photo' }));
  const last = reads();
  await pass(4000);
  await until(() => expect(reads() > last).toBe(!leaves));
  expect(host.textContent!.includes(m.assistant_create_drawing_hint())).toBe(!leaves);
  expect(host.querySelector('section [role="alert"]')).toBeNull();
  expect(calls('/api/assistant/look/drawing', 'POST')).toHaveLength(1);
});

it('a imagem que falha com o diálogo fechado diz o motivo na próxima abertura', async () => {
  await openCreator();
  let answer!: (response: Response) => void;
  routes['POST /api/assistant/look/characters'] = () => new Promise<Response>((resolve) => { answer = resolve; });
  picker.launchImageLibraryAsync.mockResolvedValue(picked('file:///gato.gif'));
  await tap(inSheet(m.assistant_create_tile()));
  await tap(inSheet(m.assistant_create_image()));
  await until(() => expect(calls('/api/assistant/look/characters', 'POST')).toHaveLength(1));
  await tap(inSheet(m.native_close()));
  await act(async () => answer(json({ detail: { code: 'look_image_too_large', msg: 'x' } }, 413)));
  await settle();
  await tap(inSheet(m.assistant_create_tile()));
  await until(() => expect(host.textContent).toContain(m.assistant_look_image_too_large()));
});

it('cancelar a galeria relê o desenho que a escolha deixou de ler', async () => {
  await openCreator();
  await tap(inSheet(m.assistant_create_tile()));
  await settle();
  let choose!: (value: unknown) => void;
  picker.launchImageLibraryAsync.mockReturnValue(new Promise((resolve) => { choose = resolve; }));
  await tap(inSheet(m.assistant_create_image()));
  routes['GET /api/assistant/look/drawing'] = () => json(drawingState({ state: 'drawing', id: 'd9', source: 'photo' }));
  await act(async () => choose({ canceled: true, assets: null }));
  await until(() => expect(host.textContent).toContain(m.assistant_create_drawing_hint()));
});

it.each([
  ['a descrição', { source: 'description', description: 'Um gato' }, m.assistant_create_again],
  ['a foto', { source: 'photo' }, m.assistant_create_pick_other],
])('sem conta do Codex, refazer %s diz o que falta em vez de pedir', async (_, drawing, label) => {
  await openCreator({ state: 'ready', id: 'd1', available: false, ...drawing });
  await tap(inSheet(m.assistant_create_ready()));
  await tap(inSheet(label()));
  expect(host.textContent).toContain(m.assistant_create_no_codex());
  expect(calls('/api/assistant/look/drawing', 'POST')).toHaveLength(0);
  await tap(inSheet(m.comum_voltar()));
  expect(inSheet(m.assistant_create_use())).toBeTruthy();
});

it('sem conta do Codex, a foto diz o que falta, e o Conectar abre as contas com a folha já fechada', async () => {
  await openCreator({ available: false });
  await tap(inSheet(m.assistant_create_tile()));
  await tap(inSheet(m.assistant_create_photo()));
  expect(host.textContent).toContain(m.assistant_create_no_codex());
  expect(inSheet(m.assistant_create_take_photo())).toBeUndefined();
  await tap(inSheet(m.assistant_create_connect_codex()));
  expect(host.querySelector('section')).toBeNull();
  expect(h.push).not.toHaveBeenCalled();
  await act(async () => h.sheetClosed!());
  expect(h.push).toHaveBeenCalledWith('/config/contas');
});

it('o personagem da pessoa em uso se apaga depois de confirmar', async () => {
  await openCreator();
  expect(inSheet(m.assistant_create_delete())).toBeUndefined();
  routes['PATCH /api/assistant/look'] = (init) => json(wornFile(init));
  await tap(radio(m.assistant_create_mine({ n: 1 })));
  const ask = vi.spyOn(Alert, 'alert').mockImplementation(() => {});
  await tap(inSheet(m.assistant_create_delete()));
  expect(calls('/api/assistant/look/images/character-a.png', 'DELETE')).toHaveLength(0);
  routes['DELETE /api/assistant/look/images/character-a.png'] = () => json(lookView({ rev: 'r3', own_characters: [] }));
  await act(async () => ask.mock.calls[0][2]!.find((b) => b.style === 'destructive')!.onPress!());
  await until(() => expect(radio(m.assistant_create_mine({ n: 1 }))).toBeUndefined());
  expect(radio(m.assistant_look_character_orb())?.getAttribute('aria-checked')).toBe('true');
});

it('máquina que ainda não segue a personalidade não a oferece', async () => {
  withBoard();
  await mount(); await boardShown();
  await tap(button(m.assistant_look_title()));
  expect(inSheet(m.assistant_look_character_robot())).toBeTruthy();
  expect(host.querySelector('section')?.textContent).not.toContain(m.assistant_personality_title());
});

/** A aparência de agora saiu da mudança `u7`. */
function withChangedLook() {
  withBoard();
  routes['GET /api/assistant/look'] = () => json(lookView({ undo: 'u7' }));
}

it('a resposta que mudou a aparência traz o Desfazer no balão, e desfeita diz isso', async () => {
  withChangedLook();
  routes['POST /api/assistant/look/undo'] = () => json(lookView({ rev: 'r2' }));
  await mount(); await boardShown();
  await sendFromBoard();
  expect(host.textContent).not.toContain(m.assistant_look_changed());
  await arrives({ id: 'm10', text: 'Pronto, a cidade está no fundo.', look_undo: 'u7' });
  await until(() => expect(host.textContent).toContain(m.assistant_look_changed()));
  await tap(button(m.assistant_look_undo_label()));
  await until(() => expect(button(m.assistant_look_undone())?.disabled).toBe(true));
  expect(sent('/api/assistant/look/undo', 'POST')).toEqual([{ id: 'u7' }]);
});

it('a mudança pela voz traz o Desfazer no balão, que sai com a fala no próximo envio', async () => {
  withChangedLook();
  await mount(); await boardShown();
  await arrives({ id: 'm8', round: 'voz', kind: 'system', text: 'Mudei a aparência da tela.', look_undo: 'u7' });
  await until(() => expect(balloon().textContent).toContain('Mudei a aparência da tela.'));
  expect(button(m.assistant_look_undo_label())).toBeTruthy();
  await sendFromBoard();
  await until(() => expect(button(m.assistant_look_undo_label())).toBeUndefined());
  expect(balloon().textContent).not.toContain('Mudei a aparência da tela.');
});

it('aberta depois da mudança, a última fala no balão ainda traz o Desfazer', async () => {
  withChangedLook();
  messages = [...base, { id: 'm10', at, round: 'r9', kind: 'assistant', text: 'Pronto, a cidade está no fundo.', card: null, look_undo: 'u7' }];
  await mount(); await boardShown();
  await until(() => expect(balloon().textContent).toContain('Pronto, a cidade está no fundo.'));
  expect(button(m.assistant_look_undo_label())).toBeTruthy();
});

async function openChangedTalk() {
  withChangedLook();
  h.params = { server: 'casa', talk: '1' };
  messages = [...base, { id: 'm10', at, round: 'r9', kind: 'assistant', text: 'Antes.', card: null, look_undo: 'u6' },
    { id: 'm11', at, round: 'r9', kind: 'assistant', text: 'Pronto.', card: null, look_undo: 'u7' }];
  await mount(); await opened();
  await until(() => expect(button(m.assistant_look_undo_label())).toBeTruthy());
  expect(host.textContent!.split(m.assistant_look_changed())).toHaveLength(2);
}

it('na conversa, o Desfazer recusado diz o motivo embaixo da resposta e sai', async () => {
  await openChangedTalk();
  routes['POST /api/assistant/look/undo'] = () => json({ detail: { code: 'look_changed', msg: 'x' } }, 409);
  routes['GET /api/assistant/look'] = () => json(lookView({ rev: 'r2', undo: 'u8' }));
  await tap(button(m.assistant_look_undo_label()));
  await until(() => expect(host.textContent).toContain(m.assistant_look_err_undo_missing()));
  await until(() => expect(button(m.assistant_look_undo_label())).toBeUndefined());
});

it('o Desfazer que valeu sem resposta vira "Desfeito" quando a aparência relida já é outra', async () => {
  await openChangedTalk();
  definirSemPrazo(() => true);
  routes['POST /api/assistant/look/undo'] = () => { throw new TypeError('sem rede'); };
  routes['GET /api/assistant/look'] = () => json(lookView({ rev: 'r2' }));
  await tap(button(m.assistant_look_undo_label()));
  await until(() => expect(button(m.assistant_look_undone())).toBeTruthy());
  expect(host.textContent).not.toContain(m.assistant_look_err_undo_missing());
});
