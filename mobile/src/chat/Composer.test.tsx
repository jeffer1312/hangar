// @vitest-environment happy-dom
import { act, createElement, Profiler, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { create } from 'zustand';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { composeWithContextRefs, configureApi, type MotivoFim, type Server } from '@hangar/core';
import type { ConversationDraft, DictationDraft, DraftAttachment } from '../stores/drafts';
import { useDeliveryMode } from './useQueueDelivery';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({
  disk: new Map<string, string>(),
  chat: null as any,
  listeners: [] as ((state: string) => void)[],
  server: { id: 'srv', label: 'server', baseUrl: 'https://example.test', token: 'token' } as Server,
  start: vi.fn(),
  onFinish: null as null | ((file: File, reason: MotivoFim, uri: string, stop?: { stoppedAt: number; fileAt: number; durationMs?: number },
    pieces?: { result: Promise<unknown>; abort: () => void } | null) => Promise<void>),
  transcribe: vi.fn(),
  diskUpload: vi.fn(),
  marks: null as null | { text: string; style?: { textDecorationLine?: string } }[],
  fieldHandlers: null as null | { onChangeText: (text: string) => void; onFocus: () => void; onBlur: () => void },
  navigation: { addListener: () => () => {}, isFocused: () => true },
}));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: (key: string) => h.disk.get(key), getBoolean: () => undefined, set: (key: string, value: string) => h.disk.set(key, value),
  remove: (key: string) => h.disk.delete(key), getAllKeys: () => [...h.disk.keys()],
}) }));
vi.mock('react-native', async (original) => {
  const actual = await original<typeof import('react-native')>();
  return { ...actual, AppState: { currentState: 'active', addEventListener: (_event: string, callback: (state: string) => void) => {
    h.listeners.push(callback);
    return { remove: () => { h.listeners = h.listeners.filter((current) => current !== callback); } };
  } } };
});
vi.mock('expo-router', () => ({ useNavigation: () => h.navigation, useRouter: () => ({ push: vi.fn() }) }));
vi.mock('../net/uploadFromDisk', () => ({ sendFromDisk: () => h.diskUpload, diskFileSize: async () => undefined }));
vi.mock('../stores/chat', async (original) => ({
  ...await original<typeof import('../stores/chat')>(), chatStore: () => h.chat,
}));
vi.mock('../stores/sessions', () => {
  const value = { rows: [{ serverId: 'srv', name: 'sess', provider: 'claude', jsonl: '/sessions/current' },
    { serverId: 'srv', name: 'agy', provider: 'antigravity', jsonl: null, lifecycle_id: 'k:agy-nova:g:1' }], byServerRecord: {} };
  return { useSessions: Object.assign((select: (state: typeof value) => unknown) => select(value), { getState: () => value }) };
});
vi.mock('../stores/servers', () => {
  const state = () => ({ servers: [h.server] });
  return { useServers: Object.assign((select: (value: ReturnType<typeof state>) => unknown) => select(state()), { getState: state }) };
});
vi.mock('../features/ditado/EstiloPill', () => ({ DictationStyleMenu: () => null, useDictationStyleLabel: () => 'raw' }));
vi.mock('../features/ditado/dictationOrganization', () => ({ useDictationOrganization: () => 'off' }));
vi.mock('../features/ditado/ditadoEstiloStore', () => ({ dictationStyleStore: () => ({ getState: () => ({ pronto: true, valor: 'cru' }) }) }));
vi.mock('../features/ditado/useDitado', () => ({ useDitado: ({ onFim }: { onFim: typeof h.onFinish }) => {
  h.onFinish = onFim;
  return { gravando: false, rms: 0, iniciar: h.start, parar: vi.fn() };
} }));
vi.mock('../features/ditado/dictationRun', () => ({
  DictationError: class extends Error {},
  runDictation: (...args: unknown[]) => h.transcribe(...args),
  uploadName: (path: string) => path.split('/').pop(),
  dictationAudio: (_server: Server, _name: string, audio: { uri: string; name: string } | null, path?: string) =>
    audio ?? (path ? { uri: `https://example.test/${path}`, name: path.split('/').pop() } : null),
}));
vi.mock('./draftAttachments', () => ({ retainDraftAttachment: vi.fn(async (attachment: unknown) => attachment), removeDraftAttachment: vi.fn() }));
vi.mock('./ComposerField', () => ({
  ComposerBox: ({ popup, children, field, below, footer }: { popup?: ReactNode; children: ReactNode; field?: ReactNode; below?: ReactNode; footer?: ReactNode }) =>
    createElement('div', null, popup, children, field, below, footer),
  ComposerInput: ({ value, marks, onChangeText, onFocus, onBlur, onCancelRecording }: {
    value: string; marks?: typeof h.marks; onChangeText: (text: string) => void; onFocus: () => void; onBlur: () => void; onCancelRecording?: () => void;
  }) => {
    h.fieldHandlers = { onChangeText, onFocus, onBlur };
    h.marks = marks ?? null;
    return createElement('div', null,
      createElement('textarea', { value, readOnly: true }),
      onCancelRecording ? createElement('button', { 'aria-label': 'cancel-recording', onClick: onCancelRecording }) : null);
  },
  ComposerActions: ({ mic, send, afterSettings }: { mic: { onPress: () => void; disabled: boolean }; send: { onPress: () => void; disabled: boolean }; afterSettings?: ReactNode }) =>
    createElement('div', null,
      createElement('button', { 'aria-label': 'record', disabled: mic.disabled, onClick: mic.onPress }),
      afterSettings,
      createElement('button', { 'aria-label': 'send-fixture', disabled: send.disabled, onClick: send.onPress })),
}));
vi.mock('expo-audio', async () => (await import('../tests/nativeFakes')).audioModule);
vi.mock('@react-native-menu/menu', async () => (await import('../tests/nativeFakes')).menuModule);
vi.mock('./AudioChip', async (original) => ({ ...await original<typeof import('./AudioChip')>(), AudioChip: ({ name, onRemove }: { name: string; onRemove?: () => void }) =>
  createElement('div', { 'data-audio': name }, name, onRemove ? createElement('button', { 'aria-label': `remove-${name}`, onClick: onRemove }) : null) }));
vi.mock('./CommandSheet', () => ({ CommandSheet: () => null, useSessionCommands: () => ({ commands: [], error: '', retry: vi.fn() }) }));
vi.mock('./SessionSettings', () => ({ SessionSettingsButton: () => null }));
vi.mock('./SideQuestionSheet', () => ({ SideQuestionSheet: () => null }));
vi.mock('./SlashSuggest', () => ({ SlashSuggest: () => null }));
vi.mock('./QueuePanel', () => ({ QueuePanel: () => null }));
vi.mock('../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../ui/attachmentPicker', () => ({ readClipboard: vi.fn() }));
vi.mock('../ui/AttachSheet', () => ({ AttachSheet: () => null }));
vi.mock('../ui/AttachmentPreview', () => ({ AttachmentPreview: () => null }));
vi.mock('../ui/ContextRefTray', () => ({ ContextRefTray: () => null }));
vi.mock('./CiteReplyModal', () => ({ CiteReplyModal: () => null }));
vi.mock('../ui/Icon', () => ({ Icon: () => null }));

import { AppState, Keyboard } from 'react-native';
import { finishDictation, readDictation, readDraft, readRecoverableDraft, segmentsOf, writeDictation, writeDraft } from '../stores/drafts';
import { submitConversationDraft } from '../stores/chat';
import { overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';
import * as m from '@hangar/core/src/paraglide/messages';
import { Composer } from './Composer';
import { DISCARD_UNDO_MS, _reloadPendingForTests, chatScreen, savePending, usePendingDictations } from '../stores/pendingDictations';
import { prefs } from '../stores/prefs';
import { restoreAttempt, useNewConversation } from '../stores/newConversation';
import { addContextRef, contextRefsSnapshot, useContextRefs } from '../stores/contextRefs';
import { removeDraftAttachment, retainDraftAttachment } from './draftAttachments';
import { deliverShared, useSharedIntake } from '../stores/sharedIntake';
import { toast } from '../ui/Toast';

const roots: Root[] = [];
const props = { serverId: 'srv', name: 'sess', queuePanel: { entries: [], revision: 0 } as any };
async function mount() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  await act(async () => root.render(createElement(Composer, props)));
  return { container, root };
}
const changeState = (state: string) => {
  Object.assign(AppState, { currentState: state });
  h.listeners.forEach((listener) => listener(state));
};
const record = async (container: HTMLElement, name = 'voice.m4a') => {
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="record"]')!.click());
  await act(async () => h.onFinish!(new File(['audio'], name, { type: 'audio/m4a' }), 'botao', `file:///${name}`));
};
/** Como `record`, mas volta com a transcrição ainda no ar: quem a segura é o teste. */
const recordHeld = async (container: HTMLElement, name = 'voice.m4a') => {
  const calls = h.transcribe.mock.calls.length;
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="record"]')!.click());
  await act(async () => {
    void h.onFinish!(new File(['audio'], name, { type: 'audio/m4a' }), 'botao', `file:///${name}`);
    await vi.waitFor(() => expect(h.transcribe.mock.calls.length).toBeGreaterThan(calls));
  });
};

const button = (container: HTMLElement, label: string) => {
  const nodes = [...container.querySelectorAll('button')];
  return nodes.find((node) => node.getAttribute('aria-label') === label) ?? nodes.find((node) => node.textContent === label);
};
const click = (container: HTMLElement, label: string) => act(async () => button(container, label)!.click());
// Os números dos ditados que estão na linha de áudios.
const audiosIn = (container: HTMLElement) => [1, 2, 3].filter((n) => button(container, m.dictation_remove_audio_n({ n })));

beforeEach(() => {
  overwriteGetLocale(() => 'pt');
  useDeliveryMode.setState({ mode: 'queued' });
  h.disk.clear(); h.listeners = []; vi.clearAllMocks();
  _reloadPendingForTests();
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const path = new URL(String(url)).pathname;
    if (path === '/api/jev/delivery') return new Response('{"available":false}');
    // A cópia do áudio no aparelho.
    if (String(url).startsWith('file:')) return new Response('fala');
    throw new Error(`unexpected-request:${path}`);
  }));
  useContextRefs.setState({ drafts: {} });
  Object.assign(AppState, { currentState: 'active' });
  h.chat = { use: create(() => ({ pending: [], events: [], draftUpdate: 0, queueEdit: null, queueEditExit: null })), dropQueueEdit: vi.fn() };
  h.transcribe.mockImplementation(async (_server: Server, serverId: string, name: string, voice: DictationDraft,
    _source: unknown, opts: { check: () => void; isActive: () => boolean }) => {
    opts.check();
    const path = `/uploads/${voice.audio?.name ?? 'voice.m4a'}`;
    const result = { text: 'Texto ditado', raw: 'Texto ditado', issue: '', serverPath: path, applied: 'cru' };
    return { completed: finishDictation(serverId, name, voice.id, result, opts.isActive()), text: result.text,
      raw: result.raw, aviso: '', path, applied: 'cru' };
  });
});
afterEach(async () => {
  act(() => roots.splice(0).forEach((root) => root.unmount()));
  (await vi.importActual<typeof import('../stores/chat')>('../stores/chat'))._resetChatsForTests();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const expectedImageMessage = () => `nova versao — 📎 ${m.board_imagem()}: /up/a.png`;

async function autocorrectSend(hasAttachment: boolean) {
  const real = await vi.importActual<typeof import('../stores/chat')>('../stores/chat');
  h.chat = real.chatStore('srv', 'sess');
  configureApi({ getBaseUrl: () => h.server.baseUrl, getToken: () => h.server.token, onUnauthorized: () => {}, origin: null,
    createEventSource: () => ({ addEventListener() {}, close() {},
      onerror: null, onopen: null, readyState: 1 }) });
  let acknowledge!: (response: Response) => void;
  const input = vi.fn((_url: string, _options?: RequestInit) => new Promise<Response>((resolve) => { acknowledge = resolve; }));
  vi.stubGlobal('fetch', (url: string, options?: RequestInit) => String(url).endsWith('/input')
    ? input(url, options) : Promise.resolve(new Response('{"available":false}')));
  let finishUpload!: () => void;
  h.diskUpload.mockImplementation(() => new Promise<Response>((resolve) => { finishUpload = () => resolve(new Response('{"path":"/up/a.png"}')); }));
  writeDraft('srv', 'sess', { version: 1, text: 'nova versao', revision: 7, transcript: '/sessions/current', submission: null,
    attachments: hasAttachment ? [{ uri: 'file:///a.png', name: 'a.png', mime: 'image/png', kind: 'image' }] : [] });
  const { container } = await mount();
  const field = container.querySelector('textarea')!;
  await act(async () => h.fieldHandlers!.onFocus());
  vi.spyOn(Keyboard, 'dismiss').mockImplementationOnce(() => {
    h.fieldHandlers!.onChangeText('nova versão');
    h.fieldHandlers!.onBlur();
  });
  const send = container.querySelector<HTMLButtonElement>('[aria-label="send-fixture"]')!;
  await act(async () => send.click());
  expect(Keyboard.dismiss).toHaveBeenCalledTimes(1);
  const sentText = (index = 0) => JSON.parse(input.mock.calls[index]![1]!.body as string).text;
  return { field, send, input, sentText, acknowledge: (response = new Response('{}')) => acknowledge(response), finishUpload: () => finishUpload() };
}

it('reenvia após recusa sem refocar o campo nem subir o anexo de novo', async () => {
  const { field, send, input, sentText, acknowledge, finishUpload } = await autocorrectSend(true);
  await act(async () => finishUpload());
  await act(async () => acknowledge(new Response('{"detail":"recusado"}', { status: 400 })));
  await act(async () => h.fieldHandlers!.onChangeText('nova versão'));
  expect(field.value).toBe('nova versao');
  await act(async () => send.click());
  expect(input).toHaveBeenCalledTimes(2);
  expect(h.diskUpload).toHaveBeenCalledTimes(1);
  await act(async () => acknowledge());
  expect(sentText(1)).toBe(expectedImageMessage());
  expect(field.value).toBe('');
  expect(readDraft('srv', 'sess')?.submission ?? null).toBeNull();
});

it.each([false, true])('limpa o campo quando fechar o teclado aplica autocorreção no envio (anexo: %s)', async (hasAttachment) => {
  const { field, input, sentText, acknowledge, finishUpload } = await autocorrectSend(hasAttachment);
  if (hasAttachment) {
    expect(h.diskUpload).toHaveBeenCalledTimes(1);
    expect(input).not.toHaveBeenCalled();
    await act(async () => h.fieldHandlers!.onChangeText('nova versão'));
    await act(async () => finishUpload());
  }
  expect(input).toHaveBeenCalledTimes(1);
  expect(sentText()).toBe(hasAttachment ? expectedImageMessage() : 'nova versao');
  expect(field.value).toBe('');
  // O evento nativo pode chegar depois da limpeza ou da confirmação do servidor.
  await act(async () => h.fieldHandlers!.onChangeText('nova versão'));
  expect(field.value).toBe('');
  await act(async () => acknowledge());
  await act(async () => h.fieldHandlers!.onChangeText('nova versão'));
  expect(field.value).toBe('');
  expect(readDraft('srv', 'sess')?.text ?? '').toBe('');
  expect(readDraft('srv', 'sess')?.attachments ?? []).toEqual([]);
});

it.each([false, true])('preserva texto novo após retomar o foco durante o envio (anexo: %s)', async (hasAttachment) => {
  const { field, acknowledge, finishUpload } = await autocorrectSend(hasAttachment);
  if (hasAttachment) await act(async () => finishUpload());
  expect(field.value).toBe('');
  await act(async () => {
    h.fieldHandlers!.onFocus();
    h.fieldHandlers!.onChangeText('próxima mensagem');
  });
  await act(async () => acknowledge());
  expect(field.value).toBe('próxima mensagem');
  expect(readDraft('srv', 'sess')?.text).toBe('próxima mensagem');
});

it('preserva a edição retomada durante o upload em vez de limpá-la com o envio anterior', async () => {
  const { field, input, sentText, acknowledge, finishUpload } = await autocorrectSend(true);
  expect(input).not.toHaveBeenCalled();
  await act(async () => {
    h.fieldHandlers!.onFocus();
    h.fieldHandlers!.onChangeText('próxima mensagem');
  });
  await act(async () => finishUpload());
  expect(sentText()).toBe(expectedImageMessage());
  await act(async () => acknowledge());
  expect(field.value).toBe('próxima mensagem');
  expect(readDraft('srv', 'sess')?.text).toBe('próxima mensagem');
});

it.each([false, true])('devolve o texto enviado ao campo se o servidor recusar após autocorreção (anexo: %s)', async (hasAttachment) => {
  const { field, acknowledge, finishUpload } = await autocorrectSend(hasAttachment);
  if (hasAttachment) await act(async () => finishUpload());
  expect(field.value).toBe('');
  await act(async () => acknowledge(new Response('{"detail":"recusado"}', { status: 400 })));
  expect(field.value).toBe('nova versao');
  expect(readDraft('srv', 'sess')?.submission?.status).toBe('rejected');
  expect(readDraft('srv', 'sess')?.attachments).toHaveLength(hasAttachment ? 1 : 0);
  await act(async () => {
    h.fieldHandlers!.onFocus();
    h.fieldHandlers!.onChangeText('texto revisado');
  });
  expect(field.value).toBe('texto revisado');
  expect(readDraft('srv', 'sess')?.text).toBe('texto revisado');
});

it.each(['', 'Confira este trecho'])('limpa o campo após enviar citação com comentário e texto %j', async (typed) => {
  const real = await vi.importActual<typeof import('../stores/chat')>('../stores/chat');
  real._resetChatsForTests();
  h.chat = real.chatStore('srv', 'sess');
  configureApi({ getBaseUrl: () => h.server.baseUrl, getToken: () => h.server.token, onUnauthorized: () => {}, origin: null,
    createEventSource: () => ({ addEventListener() {}, close() {},
      onerror: null, onopen: null, readyState: 1 }) });
  let acknowledge!: () => void;
  const input = vi.fn((_url: string, _options?: RequestInit) => new Promise<Response>((resolve) => { acknowledge = () => resolve(new Response('{}')); }));
  vi.stubGlobal('fetch', (url: string, options?: RequestInit) => String(url).endsWith('/input')
    ? input(url, options) : Promise.resolve(new Response('{"available":false}')));
  const quote = { kind: 'quote' as const, source: 'reply-1', before: '', after: '', text: 'Trecho citado', comment: 'Corrija a anotação' };
  addContextRef('srv::sess', quote);
  writeDraft('srv', 'sess', { version: 1, text: typed, revision: 7, transcript: '/sessions/current', attachments: [], submission: null });
  const { container } = await mount();
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="send-fixture"]')!.click());
  expect(input).toHaveBeenCalledTimes(1);
  expect(JSON.parse(input.mock.calls[0]![1]!.body as string).text).toBe(composeWithContextRefs([quote], typed));
  // O campo esvazia no envio; a citação só sai da bandeja com a confirmação.
  expect(container.querySelector('textarea')!.value).toBe('');
  expect(contextRefsSnapshot('srv::sess')).toHaveLength(1);
  await act(async () => acknowledge());
  expect(container.querySelector('textarea')!.value).toBe('');
  expect(readDraft('srv', 'sess')?.text ?? '').toBe('');
  expect(contextRefsSnapshot('srv::sess')).toEqual([]);
});

it('Enviar respeita Mandar direto sem ignorar a revisão do rascunho', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"available":true}')));
  useDeliveryMode.setState({ mode: 'direct' });
  writeDraft('srv', 'sess', { version: 1, text: 'usar azul', revision: 7, transcript: '/sessions/current', attachments: [], submission: null });
  h.chat.use.setState({ stateEvent: { state: 'working' }, events: [] });
  h.chat.send = vi.fn();
  const { container } = await mount();
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="send-fixture"]')!.click());
  expect(h.chat.send).toHaveBeenCalledWith('usar azul', expect.any(Number), { kind: 'direct', terminalClaude: true });
});

it('Orientar no Antigravity com terminal leva o texto pelo /input com steer, como no desktop', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"available":true}')));
  writeDraft('srv', 'agy', { version: 1, text: 'e diga ok', revision: 3, transcript: null, attachments: [], submission: null });
  h.chat.use.setState({ stateEvent: { state: 'working' }, events: [] });
  h.chat.send = vi.fn(async () => {});
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  await act(async () => root.render(createElement(Composer, { ...props, name: 'agy' })));
  const steer = container.querySelector<HTMLElement>(`[aria-label="${m.composer_steer_current_text()}"]`);
  expect(steer, 'o Orientar aparece para o agy com terminal').not.toBeNull();
  await act(async () => steer!.click());
  expect(h.chat.send).toHaveBeenCalledWith('e diga ok', expect.any(Number), { kind: 'direct', terminalClaude: true });
});

it.each([true, false])('Orientar leva as citações da bandeja e só as tira com o envio aceito (aceito: %s)', async (accepted) => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"available":true}')));
  const quote = { kind: 'quote' as const, source: 'reply-1', before: '', after: '', text: 'Trecho citado', comment: 'Veja isto' };
  addContextRef('srv::agy', quote);
  writeDraft('srv', 'agy', { version: 1, text: 'e diga ok', revision: 3, transcript: null, attachments: [], submission: null });
  h.chat.use.setState({ stateEvent: { state: 'working' }, events: [] });
  h.chat.send = vi.fn(async () => { if (!accepted) throw new Error('falhou'); });
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  await act(async () => root.render(createElement(Composer, { ...props, name: 'agy' })));
  await act(async () => container.querySelector<HTMLElement>(`[aria-label="${m.composer_steer_current_text()}"]`)!.click());
  expect(h.chat.send).toHaveBeenCalledWith(composeWithContextRefs([quote], 'e diga ok'), expect.any(Number), { kind: 'direct', terminalClaude: true });
  expect(contextRefsSnapshot('srv::agy')).toHaveLength(accepted ? 0 : 1);
});

it.each(['claude', 'kimi'])('%s: evento novo na conversa não redesenha o campo; só a fila do Kimi entra na contagem', async (sessionProvider) => {
  // Sem resposta: a leitura do Jev redesenharia o campo no meio da conta.
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>(() => {})));
  h.chat.use.setState({ stateEvent: { state: 'working' } });
  const commits = vi.fn();
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  await act(async () => root.render(createElement(Profiler, { id: 'composer', onRender: commits },
    createElement(Composer, { ...props, sessionProvider }))));
  expect(commits).toHaveBeenCalled();
  commits.mockClear();
  const reply = { id: 'a1', kind: 'assistant_msg', text: 'resposta' };
  await act(async () => h.chat.use.setState({ events: [reply] }));
  expect(commits).not.toHaveBeenCalled();
  await act(async () => h.chat.use.setState({ events: [reply, { id: 'queued-1', kind: 'user_msg', text: 'depois', queued_delivered: false }] }));
  const counted = sessionProvider === 'kimi';
  expect(commits.mock.calls.length > 0).toBe(counted);
  expect(container.textContent!.includes(m.composer_fila_contagem({ n: 1 }))).toBe(counted);
});

it('Jev salvo e sem configuração avisa no envio que foi pela fila', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"available":false}')));
  useDeliveryMode.setState({ mode: 'jev' });
  writeDraft('srv', 'sess', { version: 1, text: 'usar azul', revision: 7, transcript: '/sessions/current', attachments: [], submission: null });
  h.chat.use.setState({ stateEvent: { state: 'working' }, events: [] });
  h.chat.send = vi.fn(async () => {});
  h.chat.showDeliveryFeedback = vi.fn();
  const { container } = await mount();
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="send-fixture"]')!.click());
  expect(h.chat.send).toHaveBeenCalledWith('usar azul', expect.any(Number));
  expect(h.chat.showDeliveryFeedback).toHaveBeenCalledWith({ text: m.mobile_queue_jev_fallback({ reason: m.native_queue_jev_setup() }), warning: true });
});

it('turno que acaba durante o upload do anexo não manda direto para uma sessão parada', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"available":true}')));
  h.diskUpload.mockImplementation(async () => {
    act(() => h.chat.use.setState({ stateEvent: { state: 'idle' } }));
    return new Response('{"path":"/up/a.png"}');
  });
  useDeliveryMode.setState({ mode: 'direct' });
  writeDraft('srv', 'sess', { version: 1, text: 'usar azul', revision: 7, transcript: '/sessions/current', submission: null,
    attachments: [{ uri: 'file:///a.png', name: 'a.png', mime: 'image/png', kind: 'image' }] });
  h.chat.use.setState({ stateEvent: { state: 'working' }, events: [] });
  h.chat.send = vi.fn();
  const { container } = await mount();
  await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="send-fixture"]')!.click());
  expect(h.chat.send).toHaveBeenCalledTimes(1);
  expect(h.chat.send.mock.calls[0]).toHaveLength(2);
});

it('o que veio do Compartilhar entra depois do que já estava no campo e fica no rascunho', async () => {
  const shot = { uri: 'file:///foto.jpg', name: 'foto.jpg', mime: 'image/jpeg', kind: 'image' as const };
  writeDraft('srv', 'sess', { version: 1, text: 'olha isto', revision: 1, transcript: '/sessions/current', attachments: [], submission: null });
  h.diskUpload.mockImplementation(async () => new Response('{"path":"/up/foto.jpg"}'));
  h.chat.send = vi.fn();
  const { container } = await mount();
  await act(async () => deliverShared('srv::sess', { files: [shot], text: 'https://exemplo.test/a' }));
  expect(container.querySelector('textarea')!.value).toBe('olha isto\nhttps://exemplo.test/a');
  expect(readDraft('srv', 'sess')).toMatchObject({ text: 'olha isto\nhttps://exemplo.test/a', attachments: [{ uri: shot.uri }] });
  expect(useSharedIntake.getState().waiting).toEqual({});
  expect(h.chat.send).not.toHaveBeenCalled();
});

describe('Composer — ditado', () => {
  it('parar depois de voltar ao app transcreve e não rearma autoenvio', async () => {
    const { container } = await mount();
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="record"]')!.click());
    act(() => { changeState('background'); changeState('active'); });
    await act(async () => h.onFinish!(new File(['audio'], 'voice.m4a', { type: 'audio/m4a' }), 'silencio', 'file:///voice.m4a'));
    expect(readDraft('srv', 'sess')?.text).toBe('Texto ditado');
    expect(audiosIn(container)).toEqual([1]);
    expect(container.textContent).not.toContain('interrompida');
    expect(container.textContent).not.toContain('Enviando em');
  });

  it('cancelar a gravação aborta os pedaços em voo e não transcreve', async () => {
    const { container } = await mount();
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="record"]')!.click());
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="cancel-recording"]')!.click());
    const pieces = { result: new Promise<never>(() => {}), abort: vi.fn() };
    await act(async () => h.onFinish!(new File(['audio'], 'ditado.wav', { type: 'audio/wav' }), 'botao', 'file:///ditado.wav', undefined, pieces));
    expect(pieces.abort).toHaveBeenCalled();
    expect(h.transcribe).not.toHaveBeenCalled();
  });

  it('os pedaços vão junto com o arquivo; a subida que falha depois do texto aparece e o texto fica', async () => {
    h.transcribe.mockImplementationOnce(async (_server: Server, serverId: string, name: string, voice: DictationDraft,
      _source: unknown, opts: { isActive: () => boolean }) => {
      const result = { text: 'Texto dos pedaços', raw: 'texto dos pedaços', issue: '', applied: 'prosa' };
      const saved = Promise.reject(new Error('413: grande demais'));
      saved.catch(() => {});
      return { completed: finishDictation(serverId, name, voice.id, result, opts.isActive()), text: result.text,
        raw: result.raw, aviso: '', path: '', applied: 'prosa', saved };
    });
    const { container } = await mount();
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="record"]')!.click());
    const pieces = { result: Promise.resolve({ raw: 'texto dos pedaços', aviso: '' }), abort: vi.fn() };
    await act(async () => h.onFinish!(new File(['audio'], 'ditado.wav', { type: 'audio/wav' }), 'botao', 'file:///ditado.wav', undefined, pieces));
    expect(h.transcribe.mock.calls[0][4]).toMatchObject({ pieces });
    expect(readDraft('srv', 'sess')?.text).toBe('Texto dos pedaços');
    expect(container.textContent).toContain('413: grande demais');
    expect(pieces.abort).not.toHaveBeenCalled();
  });

  it('a falha da subida soma ao aviso já mostrado e não apaga a cópia local (o ditado guardado a usa)', async () => {
    let failUpload!: (e: Error) => void;
    h.transcribe.mockImplementationOnce(async (_server: Server, serverId: string, name: string, voice: DictationDraft,
      _source: unknown, opts: { isActive: () => boolean }) => {
      const result = { text: 'Texto dos pedaços', raw: 'texto dos pedaços', issue: 'organização parcial', applied: 'prosa' };
      const saved = new Promise<void>((_, reject) => { failUpload = reject; });
      saved.catch(() => {});
      return { completed: finishDictation(serverId, name, voice.id, result, opts.isActive()), text: result.text,
        raw: result.raw, aviso: 'organização parcial', path: '', applied: 'prosa', saved };
    });
    const { container } = await mount();
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="record"]')!.click());
    await act(async () => h.onFinish!(new File(['audio'], 'ditado.wav', { type: 'audio/wav' }), 'botao', 'file:///ditado.wav', undefined,
      { result: Promise.resolve({ raw: 'texto dos pedaços', aviso: '' }), abort: vi.fn() }));
    expect(container.textContent).toContain('organização parcial');
    await act(async () => { failUpload(new Error('413: grande demais')); });
    expect(container.textContent).toContain('organização parcial');
    expect(container.textContent).toContain('413: grande demais');
    expect(removeDraftAttachment).not.toHaveBeenCalled();
  });

  it('a falha da subida com a conversa já fechada vai a um aviso', async () => {
    let failUpload!: (e: Error) => void;
    h.transcribe.mockImplementationOnce(async (_server: Server, serverId: string, name: string, voice: DictationDraft,
      _source: unknown, opts: { isActive: () => boolean }) => {
      const result = { text: 'Texto', raw: 'texto', issue: '', applied: 'prosa' };
      const saved = new Promise<void>((_, reject) => { failUpload = reject; });
      saved.catch(() => {});
      return { completed: finishDictation(serverId, name, voice.id, result, opts.isActive()), text: result.text,
        raw: result.raw, aviso: '', path: '', applied: 'prosa', saved };
    });
    const { container, root } = await mount();
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="record"]')!.click());
    await act(async () => h.onFinish!(new File(['audio'], 'ditado.wav', { type: 'audio/wav' }), 'botao', 'file:///ditado.wav', undefined,
      { result: Promise.resolve({ raw: 'texto', aviso: '' }), abort: vi.fn() }));
    await act(async () => root.render(null));
    await act(async () => { failUpload(new Error('413: grande demais')); });
    expect(toast.erro).toHaveBeenCalledWith('413: grande demais');
  });

  it('mantém os áudios ao gravar novamente, e tirar só o áudio preserva o texto, inclusive após remontar', async () => {
    const { container, root } = await mount();
    await record(container, 'first.m4a');
    await record(container, 'second.m4a');
    expect(audiosIn(container)).toEqual([1, 2]);
    expect(container.textContent).not.toContain('first.m4a');
    const text = readDraft('srv', 'sess')?.text;
    await click(container, m.dictation_remove_audio_n({ n: 1 }));
    await click(container, m.dictation_remove_audio_only());
    expect(readDraft('srv', 'sess')?.text).toBe(text);
    expect(readDraft('srv', 'sess')?.recordings).toEqual([expect.objectContaining({ serverPath: '/uploads/second.m4a' })]);
    await act(async () => root.render(null));
    await act(async () => root.render(createElement(Composer, props)));
    expect(audiosIn(container)).toEqual([2]);
  });

  it('tirar mostra riscado o que sai e o digitado que fica; Desfazer vale até o texto mudar', async () => {
    const { container } = await mount();
    const field = container.querySelector('textarea')!;
    await record(container);
    await act(async () => h.fieldHandlers!.onChangeText('Texto bem ditado'));
    await click(container, m.dictation_remove_audio_n({ n: 1 }));
    expect(container.textContent).toContain(m.dictation_remove_typed());
    expect(h.marks!.map((mark) => [mark.text, mark.style?.textDecorationLine])).toEqual([
      ['Texto ', 'line-through'], ['bem ', undefined], ['ditado', 'line-through'],
    ]);
    await click(container, m.comum_cancelar());
    expect(h.marks).toBeNull();
    expect(field.value).toBe('Texto bem ditado');

    await click(container, m.dictation_remove_audio_n({ n: 1 }));
    await click(container, m.dictation_remove_both());
    expect(field.value.trim()).toBe('bem');
    expect(audiosIn(container)).toEqual([]);
    await click(container, m.comum_desfazer());
    expect(field.value).toBe('Texto bem ditado');
    expect(audiosIn(container)).toEqual([1]);

    await click(container, m.dictation_remove_audio_n({ n: 1 }));
    await click(container, m.dictation_remove_both());
    await act(async () => h.fieldHandlers!.onChangeText('outra coisa'));
    expect(button(container, m.comum_desfazer())).toBeUndefined();
  });

  it('Desfazer sai quando o texto muda por outro caminho, para não apagar o que entrou', async () => {
    const { container } = await mount();
    await record(container);
    await click(container, m.dictation_remove_audio_n({ n: 1 }));
    await click(container, m.dictation_remove_audio_only());
    expect(button(container, m.comum_desfazer())).toBeDefined();
    const kept = readDraft('srv', 'sess')!;
    writeDraft('srv', 'sess', { ...kept, text: '1A Texto ditado', revision: kept.revision + 1 });
    await act(async () => h.chat.use.setState((s: { draftUpdate: number }) => ({ draftUpdate: s.draftUpdate + 1 })));
    expect(container.querySelector('textarea')!.value).toBe('1A Texto ditado');
    expect(button(container, m.comum_desfazer())).toBeUndefined();
  });

  it('tocando, o trecho do áudio fica marcado no campo', async () => {
    const { container } = await mount();
    await record(container);
    await record(container);
    const second = m.native_media_section_audio({ n: 2 });
    await click(container, m.anexos_tocar({ nome: second }));
    expect(h.marks!.filter((mark) => mark.style).map((mark) => mark.text)).toEqual(['Texto ditado']);
    expect(h.marks!.map((mark) => mark.text).join('')).toBe('Texto ditado Texto ditado');
    await click(container, m.anexos_pausar({ nome: second }));
    expect(h.marks).toBeNull();
  });

  it('parou no limite: avisa que está tudo ali, e Continuar grava de novo no mesmo campo', async () => {
    const { container } = await mount();
    const finish = (reason: MotivoFim) => act(async () => h.onFinish!(new File(['audio'], 'voice.m4a', { type: 'audio/m4a' }), reason,
      'file:///voice.m4a', { stoppedAt: 0, fileAt: 0, durationMs: 600_000 }));
    await click(container, 'record');
    await finish('teto');
    expect(container.textContent).toContain(m.dictation_limit_stopped({ time: '10:00' }));
    await click(container, m.dictation_continue());
    expect(h.start).toHaveBeenCalledTimes(2);
    expect(container.textContent).not.toContain(m.dictation_limit_stopped({ time: '10:00' }));
    await finish('botao');
    expect(container.querySelector('textarea')!.value).toBe('Texto ditado Texto ditado');
    expect(audiosIn(container)).toEqual([1, 2]);
    expect(button(container, m.dictation_continue())).toBeUndefined();
  });

  it('rascunho de antes dos trechos só oferece tirar o áudio', async () => {
    writeDraft('srv', 'sess', { version: 1, text: 'fala antiga', revision: 2, transcript: '/sessions/current',
      recordings: [{ id: 'old', serverPath: '/uploads/old.m4a' }], attachments: [], submission: null });
    const { container } = await mount();
    await click(container, m.dictation_remove_audio_n({ n: 1 }));
    expect(button(container, m.dictation_remove_both())).toBeUndefined();
    await click(container, m.dictation_remove_audio_only());
    expect(readDraft('srv', 'sess')).toMatchObject({ text: 'fala antiga', recordings: [] });
  });

  describe('a fala que não virou texto', () => {
    const issue = '400: formato recusado';
    const voiceId = () => readDraft('srv', 'sess')?.attachments.find((a) => a.voiceId)?.voiceId;
    // Função: o idioma do teste só vale depois do `beforeEach`.
    const pill = () => m.dictation_remove_audio_n({ n: 1 });
    beforeEach(() => {
      h.chat.send = vi.fn(async () => {});
      h.diskUpload.mockImplementation(async () => new Response('{"path":"/up/voice.m4a"}'));
    });
    const recordFailed = async () => {
      const mounted = await mount();
      h.transcribe.mockRejectedValueOnce(new Error(issue));
      await record(mounted.container);
      return mounted;
    };

    it('vai como anexo, sem erro na tela, e o Enviar a leva sozinha com o pedido; a cópia só sai com o envio aceito', async () => {
      const { container } = await recordFailed();
      expect(container.textContent).toContain(m.dictation_goes_as_audio());
      expect(container.textContent).not.toContain(issue);
      expect(button(container, 'record')!.disabled).toBe(false);
      expect(button(container, 'send-fixture')!.disabled).toBe(false);
      expect(removeDraftAttachment).not.toHaveBeenCalled();
      await click(container, 'send-fixture');
      expect(h.chat.send.mock.calls[0][0]).toBe(`📎 ${m.board_arquivo()}: /up/voice.m4a ${m.dictation_audio_request()}`);
      expect(removeDraftAttachment).toHaveBeenCalledExactlyOnceWith('file:///voice.m4a');
      expect(button(container, pill())).toBeUndefined();
    });

    it('primeira mensagem que ficou por enviar e sai pela conversa não volta ao rascunho', async () => {
      h.disk.set('create.attempt.v1:srv', JSON.stringify({ id: 'first', serverId: 'srv', text: 'olá', phase: 'created', sessionName: 'sess',
        body: { name: 'sess', cwd: '/repo' }, attachments: [spoken('file:///voice.m4a')] }));
      restoreAttempt('srv');
      const container = document.createElement('div');
      const root = createRoot(container);
      roots.push(root);
      await act(async () => root.render(createElement(Composer, { ...props, firstInputId: 'first' })));
      await click(container, 'send-fixture');
      expect(h.chat.send).toHaveBeenCalledOnce();
      expect(useNewConversation.getState().attempts.srv).toBeUndefined();
      expect(restoreAttempt('srv')).toBeNull();
      expect(voiceId()).toBeUndefined();
    });

    it('envio recusado mantém o áudio', async () => {
      const { container } = await recordFailed();
      h.chat.send.mockRejectedValueOnce(new Error('caiu'));
      await click(container, 'send-fixture');
      expect(voiceId()).toBeDefined();
      expect(removeDraftAttachment).not.toHaveBeenCalled();
    });

    it('a repetição automática mostra o áudio e o aviso, e o texto que chega entra no campo', async () => {
      const { container } = await mount();
      const usual = h.transcribe.getMockImplementation()!;
      const second = Promise.withResolvers<void>();
      h.transcribe.mockImplementationOnce(async (...args: any[]) => { args[5].onRepeat(); await second.promise; return usual(...args); });
      await recordHeld(container);
      expect(container.textContent).toContain(m.dictation_retrying());
      expect(button(container, pill())).toBeDefined();
      expect(button(container, m.composer_transcrever_de_novo())).toBeUndefined();
      await act(async () => second.resolve());
      expect(container.querySelector('textarea')!.value).toBe('Texto ditado');
      expect(container.textContent).not.toContain(m.dictation_retrying());
    });

    // O id começa pela hora da gravação, que é a vez dela na linha.
    const turn = () => voiceId()?.split('-')[0];
    const field = (container: HTMLElement) => container.querySelector('textarea')!.value;
    const spoken = (uri: string, patch: Partial<DraftAttachment> = {}): DraftAttachment =>
      ({ uri, name: 'voice.m4a', mime: 'audio/m4a', kind: 'file', voiceId: '1-a', durationMs: 134_000, ...patch });
    const uploaded = { uploadedPath: '/up/old.m4a', uploadedFor: { serverId: 'srv', name: 'sess', transcript: '/sessions/current' } };
    const store = (attachments: DraftAttachment[], patch: Partial<ConversationDraft> = {}) => writeDraft('srv', 'sess',
      { version: 1, text: '', revision: 1, transcript: '/sessions/current', attachments, submission: null, ...patch });

    it('o de novo parte da cópia do aparelho, põe o texto no campo e tira o áudio da mensagem; falhando, ele volta à linha com a mesma vez', async () => {
      const { container } = await recordFailed();
      const first = turn();
      h.transcribe.mockRejectedValueOnce(new Error(issue));
      await click(container, m.composer_transcrever_de_novo());
      expect(turn()).toBe(first);
      await click(container, m.composer_transcrever_de_novo());
      expect(h.transcribe.mock.lastCall![4]).toEqual({ file: expect.any(File) });
      expect(field(container)).toBe('Texto ditado');
      expect(readDraft('srv', 'sess')?.attachments).toEqual([]);
    });

    it('sem a cópia do aparelho, o de novo usa o arquivo que já está no servidor', async () => {
      store([spoken('gone:///voice.m4a', uploaded)]);
      const { container } = await mount();
      await click(container, m.composer_transcrever_de_novo());
      expect(h.transcribe.mock.lastCall![4]).toEqual({ arquivo: 'old.m4a' });
      expect(field(container)).toBe('Texto ditado');
    });

    it('de antes de um /clear e sem a cópia do aparelho, o de novo acha o arquivo pelo caminho guardado', async () => {
      h.diskUpload.mockRejectedValue(new Error('arquivo sumiu'));
      store([spoken('gone:///voice.m4a', { ...uploaded, uploadedFor: { ...uploaded.uploadedFor, transcript: '/sessions/before-clear' } })]);
      const { container } = await mount();
      await click(container, m.composer_transcrever_de_novo());
      expect(h.transcribe.mock.lastCall![4]).toEqual({ arquivo: '/up/old.m4a' });
      expect(field(container)).toBe('Texto ditado');
    });

    it('o que o servidor já apagou sobe de novo da cópia do aparelho', async () => {
      store([spoken('file:///voice.m4a', uploaded)]);
      vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) =>
        new Response(init?.method === 'HEAD' ? null : '{"available":false}', { status: init?.method === 'HEAD' ? 404 : 200 })));
      const { container } = await mount();
      await click(container, 'send-fixture');
      expect(h.diskUpload).toHaveBeenCalledOnce();
      expect(h.chat.send.mock.calls[0][0]).toContain('/up/voice.m4a');
    });

    it('sem espaço para copiar, vale o arquivo do gravador, e a gravação seguinte não o descarta', async () => {
      vi.mocked(retainDraftAttachment).mockRejectedValueOnce(new Error('sem espaço'));
      const { container } = await recordFailed();
      h.transcribe.mockRejectedValueOnce(new Error(issue));
      await record(container, 'other.m4a');
      expect(readDraft('srv', 'sess')?.attachments.map((a) => a.uri)).toEqual(expect.arrayContaining(['file:///voice.m4a', 'file:///other.m4a']));
      expect(button(container, 'record')!.disabled).toBe(false);
    });

    it('a de antes de um /clear não trava o microfone: vira anexo desta conversa', async () => {
      writeDictation('srv', 'sess', { version: 1, id: '1-a', audio: { uri: 'file:///old.m4a', name: 'old.m4a', mime: 'audio/m4a', kind: 'file' },
        transcript: '/sessions/before-clear', draftRevision: 0, before: '', motivo: 'botao', status: 'failed', text: '', raw: '', issue });
      const { container } = await mount();
      expect(readDraft('srv', 'sess')?.attachments).toMatchObject([{ uri: 'file:///old.m4a', voiceId: '1-a' }]);
      expect(button(container, 'record')!.disabled).toBe(false);
    });

    it('áudio à espera de outra sessão que teve este nome fica no rascunho anterior; o desta entra na mensagem', async () => {
      const waiting = (id: string, transcript: string) => ({ id, screen: chatScreen('srv', 'sess'), serverId: 'srv', uri: `file:///${id}.wav`, name: 'v.wav', mime: 'audio/wav', transcript });
      savePending([waiting('1-a', '/sessions/old'), waiting('2-b', '/sessions/current'), { ...waiting('3-c', '/sessions/old'), silent: true }]);
      await mount();
      expect(readDraft('srv', 'sess')?.attachments).toMatchObject([{ voiceId: '2-b' }]);
      expect(readRecoverableDraft('srv', 'sess')?.attachments).toMatchObject([{ voiceId: '1-a' }, { voiceId: '3-c' }]);
      expect(usePendingDictations.getState().items).toEqual([]);
    });

    it('falhando a limpeza no meio do descarte, o áudio continua no rascunho anterior', async () => {
      store([spoken('file:///old.m4a')], { transcript: '/sessions/old' });
      const { container } = await mount();
      const remove = vi.spyOn(prefs, 'remove').mockImplementationOnce(() => { throw new Error('disco cheio'); });
      await click(container, m.composer_draft_discard());
      remove.mockRestore();
      expect(readRecoverableDraft('srv', 'sess')?.attachments).toMatchObject([{ voiceId: '1-a' }]);
      expect(usePendingDictations.getState().items).toEqual([]);
      expect(removeDraftAttachment).not.toHaveBeenCalled();
    });

    it('o áudio à parte não dobra o texto do rascunho anterior ao reabrir a conversa', async () => {
      store([], { text: 'abc', revision: 5, transcript: '/sessions/old' });
      savePending([{ id: '1-a', screen: chatScreen('srv', 'sess'), serverId: 'srv', uri: 'file:///1.wav', name: 'v.wav', mime: 'audio/wav', transcript: '/sessions/old' }]);
      const { root } = await mount();
      await act(async () => root.render(null));
      await mount();
      expect(readRecoverableDraft('srv', 'sess')).toMatchObject({ text: 'abc', attachments: [{ voiceId: '1-a' }] });
    });

    it('ditado interrompido de outra sessão que teve este nome não entra na mensagem', async () => {
      writeDictation('srv', 'agy', { version: 1, id: '1-a', audio: { uri: 'file:///old.m4a', name: 'old.m4a', mime: 'audio/m4a', kind: 'file' },
        transcript: '/sessions/claude', life: 'k:claude-velha', draftRevision: 0, before: '', motivo: 'botao', status: 'failed', text: '', raw: '', issue });
      const container = document.createElement('div');
      const root = createRoot(container);
      roots.push(root);
      await act(async () => root.render(createElement(Composer, { ...props, name: 'agy' })));
      expect(readDraft('srv', 'agy')?.attachments ?? []).toEqual([]);
      expect(readRecoverableDraft('srv', 'agy')?.attachments).toMatchObject([{ voiceId: '1-a' }]);
      expect(readDictation('srv', 'agy')).toBeNull();
    });

    it('sem fala, apagada no meio da repetição e desfeita, continua fora da mensagem', async () => {
      savePending([{ id: '1-a', screen: chatScreen('srv', 'sess'), serverId: 'srv', uri: 'file:///1.wav', name: 'v.wav', mime: 'audio/wav', silent: true }]);
      const { container } = await mount();
      h.transcribe.mockImplementationOnce(() => new Promise(() => {}));
      await act(async () => {
        button(container, m.composer_transcrever_de_novo())!.click();
        await vi.waitFor(() => expect(h.transcribe).toHaveBeenCalledOnce());
      });
      await click(container, pill());
      await click(container, m.comum_desfazer());
      expect(voiceId()).toBeUndefined();
      expect(usePendingDictations.getState().items).toMatchObject([{ silent: true }]);
    });

    it('sem espaço para guardar o apagado, o áudio continua na mensagem', async () => {
      const { container } = await recordFailed();
      const write = vi.spyOn(prefs, 'set').mockImplementation(() => { throw new Error('disco cheio'); });
      await click(container, pill());
      write.mockRestore();
      expect(voiceId()).toBeDefined();
      expect(button(container, pill())).toBeDefined();
      expect(removeDraftAttachment).not.toHaveBeenCalled();
    });

    it('descartar o rascunho anterior diz que há áudio nele, e o Desfazer traz o áudio para esta conversa', async () => {
      store([spoken('file:///old.m4a')], { transcript: '/sessions/old' });
      const { container } = await mount();
      expect(container.textContent).toContain('2:14');
      await click(container, m.composer_draft_discard());
      expect(readRecoverableDraft('srv', 'sess')).toBeNull();
      expect(removeDraftAttachment).not.toHaveBeenCalled();
      await click(container, m.comum_desfazer());
      expect(readDraft('srv', 'sess')?.attachments).toMatchObject([{ uri: 'file:///old.m4a', voiceId: '1-a' }]);
    });

    it('descartar o rascunho anterior com fala que só existe no aparelho também tem Desfazer', async () => {
      store([], { text: 'fala', transcript: '/sessions/old', recordings: [{ id: '1-a', uri: 'file:///old.wav' }],
        dictations: [{ id: '1-a', number: 1, durationMs: 3000, raw: 'fala', applied: 'cru', versions: { cru: 'fala' } }] });
      const { container } = await mount();
      await click(container, m.composer_draft_discard());
      expect(readRecoverableDraft('srv', 'sess')).toBeNull();
      expect(removeDraftAttachment).not.toHaveBeenCalled();
      await click(container, m.comum_desfazer());
      expect(readDraft('srv', 'sess')?.attachments).toMatchObject([{ uri: 'file:///old.wav', mime: 'audio/wav', voiceId: '1-a', durationMs: 3000 }]);
    });

    it('Recuperar o envio devolve o áudio que só existe no aparelho, mesmo sem espaço para guardá-lo ao abrir', async () => {
      const dictation = { id: '1-a', number: 1, durationMs: 3000, raw: 'fala', applied: 'cru', versions: { cru: 'fala' } };
      store([], { text: '', recordings: [], submission: { text: 'fala', typed: 'fala', draftRevision: 1, status: 'unknown', recordingIds: ['1-a'],
        held: { recordings: [{ id: '1-a', uri: 'file:///1.wav' }], dictations: [dictation] } } });
      const write = vi.spyOn(prefs, 'set').mockImplementation(() => { throw new Error('disco cheio'); });
      const { container } = await mount();
      write.mockRestore();
      expect(readDraft('srv', 'sess')?.recordings).toEqual([]);
      await click(container, m.composer_draft_recover());
      expect(readDraft('srv', 'sess')).toMatchObject({ text: 'fala', submission: null, recordings: [{ id: '1-a', uri: 'file:///1.wav' }], dictations: [dictation] });
    });

    it('o Desfazer vale também com outra fala sendo transcrita', async () => {
      const { container } = await recordFailed();
      await click(container, pill());
      const usual = h.transcribe.getMockImplementation()!;
      const second = Promise.withResolvers<void>();
      h.transcribe.mockImplementationOnce(async (...args: any[]) => { await second.promise; return usual(...args); });
      await recordHeld(container, 'other.m4a');
      await click(container, m.comum_desfazer());
      expect(voiceId()).toBeDefined();
      await act(async () => second.resolve());
      expect(voiceId()).toBeDefined();
      expect(removeDraftAttachment).not.toHaveBeenCalledWith('file:///voice.m4a');
    });

    it('apagada no meio da repetição, o microfone fica livre na hora e o texto que chega não entra', async () => {
      const { container } = await mount();
      const usual = h.transcribe.getMockImplementation()!;
      const second = Promise.withResolvers<void>();
      h.transcribe.mockImplementationOnce(async (...args: any[]) => { args[5].onRepeat(); await second.promise; return usual(...args); });
      await recordHeld(container);
      await click(container, pill());
      expect(container.textContent).not.toContain(m.dictation_retrying());
      expect(button(container, 'record')!.disabled).toBe(false);
      await act(async () => second.resolve());
      expect(field(container)).toBe('');
      await click(container, m.comum_desfazer());
      expect(voiceId()).toBeDefined();
    });

    it('apagar e desfazer numa tela aparecem na outra da mesma conversa', async () => {
      store([spoken('file:///voice.m4a')]);
      const one = (await mount()).container;
      const two = (await mount()).container;
      await click(one, pill());
      expect(button(two, pill())).toBeUndefined();
      await click(two, m.comum_desfazer());
      for (const screen of [one, two]) expect(button(screen, pill())).toBeDefined();
      expect(readDraft('srv', 'sess')?.attachments).toHaveLength(1);
    });

    it('o X tem Desfazer, e o arquivo só sai do disco quando ele deixa de valer', async () => {
      const { container, root } = await recordFailed();
      vi.useFakeTimers();
      try {
        await click(container, pill());
        expect(container.textContent).toContain(m.dictation_audio_deleted());
        expect(voiceId()).toBeUndefined();
        await click(container, m.comum_desfazer());
        await act(async () => { vi.advanceTimersByTime(DISCARD_UNDO_MS); });
        expect(voiceId()).toBeDefined();
        expect(removeDraftAttachment).not.toHaveBeenCalled();
        await click(container, pill());
        await act(async () => root.render(null));
        vi.advanceTimersByTime(DISCARD_UNDO_MS);
        expect(removeDraftAttachment).toHaveBeenCalledExactlyOnceWith('file:///voice.m4a');
      } finally { vi.useRealTimers(); }
    });

    it('a que ficou de antes, interrompida, volta à linha ao abrir a conversa', async () => {
      writeDictation('srv', 'sess', { version: 1, id: 'old', audio: { uri: 'file:///old.m4a', name: 'old.m4a', mime: 'audio/m4a', kind: 'file' },
        transcript: '/sessions/current', draftRevision: 0, before: '', motivo: 'botao', durationMs: 134_000, status: 'failed', text: '', raw: '', issue });
      const { container } = await mount();
      expect(container.textContent).toContain('2:14');
      expect(container.textContent).toContain(m.dictation_goes_as_audio());
      expect(readDictation('srv', 'sess')).toBeNull();
    });
  });

  it('recuperar um envio que falhou com o campo já mexido devolve também o trecho do ditado', async () => {
    writeDraft('srv', 'sess', { version: 1, text: 'Texto ditado ', revision: 2, transcript: '/sessions/current',
      spans: { text: 'Texto ditado ', list: [{ id: 'd1', start: 0, end: 12, typed: [], joined: false }] },
      dictations: [{ id: 'd1', number: 1, raw: 'cru', applied: 'cru', versions: { cru: 'Texto ditado' } }],
      recordings: [{ id: 'd1', serverPath: '/uploads/d1.m4a' }], attachments: [], submission: null });
    await expect(submitConversationDraft('srv', 'sess', 'Texto ditado', async () => {
      const typing = readDraft('srv', 'sess')!;
      writeDraft('srv', 'sess', { ...typing, text: 'outro', revision: typing.revision + 1 });
      throw new Error('caiu');
    })).rejects.toThrow('caiu');
    const { container } = await mount();
    await act(async () => [...container.querySelectorAll('button')].find((node) => node.textContent === 'Recuperar')!.click());
    const recovered = readDraft('srv', 'sess')!;
    expect(recovered.text).toBe('outro\nTexto ditado ');
    expect(segmentsOf(recovered).map((s) => [s.id, recovered.text.slice(s.start, s.end)])).toEqual([['d1', 'Texto ditado']]);
    await click(container, m.dictation_remove_audio_n({ n: 1 }));
    expect(button(container, m.dictation_remove_both())).toBeDefined();
  });

  it('recuperar o rascunho de outra conversa conserva também seus chips', async () => {
    writeDraft('srv', 'sess', { version: 1, text: 'Texto anterior', revision: 2, transcript: '/sessions/old',
      recordings: [{ id: 'old', serverPath: '/uploads/old.m4a' }], attachments: [], submission: null });
    const { container } = await mount();
    const recover = [...container.querySelectorAll('button')].find((button) => button.textContent === 'Recuperar')!;
    await act(async () => recover.click());
    expect(readDraft('srv', 'sess')).toMatchObject({ text: 'Texto anterior',
      recordings: [{ id: 'old', serverPath: '/uploads/old.m4a' }] });
    expect(audiosIn(container)).toEqual([1]);
  });

  it('sessão de outro agente com o mesmo nome e sem transcript não traz o rascunho do Claude anterior', async () => {
    writeDraft('srv', 'agy', { version: 1, text: 'digitado no Claude', revision: 2, transcript: '/sessions/claude', life: 'k:claude-velha',
      attachments: [], submission: null });
    const container = document.createElement('div');
    const root = createRoot(container);
    roots.push(root);
    await act(async () => root.render(createElement(Composer, { ...props, name: 'agy' })));
    expect(container.querySelector('textarea')!.value).toBe('');
    expect(container.textContent).toContain(m.composer_draft_previous({ text: 'digitado no Claude' }));
  });

  it('o X retira também o chip persistido quando a limpeza do ditado aplicado falhou', async () => {
    writeDraft('srv', 'sess', { version: 1, text: 'Texto já transcrito', revision: 2, transcript: '/sessions/current',
      dictationId: 'applied', recordings: [{ id: 'applied', serverPath: '/uploads/voice.m4a' }], attachments: [], submission: null });
    writeDictation('srv', 'sess', { version: 1, id: 'applied',
      audio: { uri: 'file:///voice.m4a', name: 'voice.m4a', mime: 'audio/m4a', kind: 'file' },
      serverPath: '/uploads/voice.m4a', transcript: '/sessions/current', draftRevision: 1, before: '', motivo: 'botao',
      status: 'applied', text: 'Texto já transcrito', raw: 'Texto já transcrito', issue: 'cleanup-failed' });
    const { container, root } = await mount();
    expect(container.querySelectorAll('[data-audio]')).toHaveLength(1);
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="remove-voice.m4a"]')!.click());
    expect(readDictation('srv', 'sess')).toBeNull();
    expect(readDraft('srv', 'sess')).toMatchObject({ text: 'Texto já transcrito', revision: 2, recordings: [] });
    expect(container.querySelectorAll('[data-audio]')).toHaveLength(0);
    await act(async () => root.render(null));
    await act(async () => root.render(createElement(Composer, props)));
    expect(container.querySelectorAll('[data-audio]')).toHaveLength(0);
    expect(audiosIn(container)).toEqual([]);
    expect(container.querySelector('textarea')?.value).toBe('Texto já transcrito');
  });
});
