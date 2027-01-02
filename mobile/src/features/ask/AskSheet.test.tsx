/** @vitest-environment happy-dom */
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import React, { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import type { ViewProps } from 'react-native';
import { configureApi } from '@hangar/core';
import type { AskQuestionPayload } from '@hangar/core';
import { chatStore, _resetChatsForTests } from '../../stores/chat';
import { useAparencia } from '../../stores/aparencia';
import { prefs } from '../../stores/prefs';
import * as m from '@hangar/core/src/paraglide/messages';
import { useDeliveryMode } from '../../chat/useQueueDelivery';
vi.mock('../../stores/servers', () => {
  const state = { servers: [{ id: 'srv', baseUrl: 'http://teste' }, { id: 'other', baseUrl: 'http://other' }] };
  return { useServers: Object.assign((select: (value: typeof state) => unknown) => select(state), { getState: () => state }) };
});

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ back: vi.fn(), replace: vi.fn(), dismissTo: vi.fn(), params: { server: 'srv', name: 'sess' } }));
vi.mock('react-native-unistyles', async original => {
  const actual = await original<typeof import('react-native-unistyles')>();
  return { ...actual, useUnistyles: () => {
    const context = actual.useUnistyles();
    const palette = useAparencia(s => s.paleta);
    return { ...context, theme: { ...context.theme, palette } };
  } };
});
const focusNavigation = vi.hoisted(() => ({
  listener: null as ((event: { data: { closing: boolean } }) => void) | null,
  escape: undefined as ViewProps['onAccessibilityEscape'],
  focused: true, send: vi.fn(),
}));
const nativeNavigation = {
  isFocused: () => focusNavigation.focused,
  addListener: (_name: string, listener: (event: { data: { closing: boolean } }) => void) => {
    focusNavigation.listener = listener;
    return () => { focusNavigation.listener = null; };
  },
};
vi.mock('expo-router', () => ({
  useNavigation: () => nativeNavigation,
  useLocalSearchParams: () => mocks.params,
  useRouter: () => ({ canGoBack: () => true, ...mocks }),
}));
vi.mock('react-native-keyboard-controller', () => ({
  KeyboardAwareScrollView: ({ children }: { children: React.ReactNode }) => React.createElement('div', null, children),
}));
vi.mock('react-native', async (original) => {
  const actual = await original<typeof import('react-native')>();
  return {
    ...actual,
    AccessibilityInfo: { ...actual.AccessibilityInfo, sendAccessibilityEvent: focusNavigation.send },
    View: (props: ViewProps) => {
      if (props.accessibilityViewIsModal) focusNavigation.escape = props.onAccessibilityEscape;
      return React.createElement(actual.View, props);
    },
    TextInput: ({ multiline, secureTextEntry, value, onChangeText }: {
      multiline?: boolean; secureTextEntry?: boolean; value: string; onChangeText: (value: string) => void;
    }) => React.createElement(multiline ? 'textarea' : 'input', {
      type: multiline ? undefined : secureTextEntry ? 'password' : 'text', value,
      onInput: (event: React.FormEvent<HTMLInputElement | HTMLTextAreaElement>) => onChangeText(event.currentTarget.value),
    }),
  };
});

const haptic = vi.hoisted(() => ({ selection: vi.fn(), success: vi.fn(), error: vi.fn() }));
vi.mock('../../ui/haptics', () => ({ haptic }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));

import AskSheet from '../../../app/s/[server]/[name]/ask';
import { AskStepper } from './AskStepper';
import { _resetAskDraftsForTests } from './askDraft';
import { semEmoji } from '../../ui/semEmoji';
import { setFieldValue } from '../../tests/dom';

let root: Root;
let container: HTMLDivElement;
const payload: AskQuestionPayload = {
  provider: 'codex', request_id: 41,
  questions: [{ id: 'choice', header: 'Escolha', question: 'Qual?', multiSelect: false,
    options: [{ label: 'Primeira', description: '' }] }],
};

beforeEach(() => {
  vi.clearAllMocks();
  focusNavigation.escape = undefined;
  useDeliveryMode.setState({ mode: 'queued' });
  mocks.params = { server: 'srv', name: 'sess' };
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"ok":true}', { status: 200 })));
  configureApi({
    getBaseUrl: () => 'http://localhost:8765', getToken: () => 'tok', onUnauthorized: () => {},
    origin: null, createEventSource: vi.fn(),
  });
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  _resetChatsForTests();
  _resetAskDraftsForTests();
  useAparencia.setState(useAparencia.getInitialState(), true);
  prefs.clearAll();
  vi.unstubAllGlobals();
});

async function open(value = payload) {
  chatStore('srv', 'sess').openAsk(value);
  await act(async () => root.render(React.createElement(AskSheet)));
}

async function click(label: string) {
  const button = [...container.querySelectorAll('button')].find((item) => item.textContent === label);
  expect(button, label).toBeDefined();
  await act(async () => button!.click());
}

test('Direto orienta a resposta assíncrona pelo cartão em que a pessoa tocou', async () => {
  useDeliveryMode.setState({ mode: 'direct' });
  await open({ ...payload, is_async: true, request_id: 'async-1', interaction_id: 'card-1' });
  await click('Primeira');
  await click(m.lista_enviar());
  const post = vi.mocked(fetch).mock.calls.find(([, init]) => init?.method === 'POST')!;
  expect(post[0]).toBe('http://teste/api/sessions/sess/answer');
  expect(JSON.parse(post[1]!.body as string)).toMatchObject({ steer: true, request_id: 'async-1', interaction_id: 'card-1' });
});

test.each([true, false])('Jev só orienta resposta assíncrona quando o servidor o oferece: %s', async (available) => {
  useDeliveryMode.setState({ mode: 'jev' });
  vi.mocked(fetch).mockImplementation(async (url) => new Response(JSON.stringify(
    String(url).endsWith('/api/jev/delivery') ? { available } : { ok: true, fallback: false })));
  await open({ ...payload, is_async: true, request_id: 'async-1', interaction_id: 'card-1' });
  await click('Primeira');
  await click(m.lista_enviar());
  const post = vi.mocked(fetch).mock.calls.find(([, init]) => init?.method === 'POST')!;
  const body = JSON.parse(post[1]!.body as string);
  expect(body.interaction_id).toBe('card-1');
  expect(body.steer).toBe(available ? true : undefined);
  expect(chatStore('srv', 'sess').use.getState().deliveryFeedback).toEqual(available ? null
    : { text: m.mobile_queue_jev_fallback({ reason: m.native_queue_jev_setup() }), warning: true });
});

test('resposta orientada que ficou na fila avisa no chat', async () => {
  useDeliveryMode.setState({ mode: 'direct' });
  vi.mocked(fetch).mockImplementation(async () => new Response('{"ok":true,"fallback":false,"queued":true}'));
  await open({ ...payload, is_async: true, request_id: 'async-1', interaction_id: 'card-1' });
  await click('Primeira');
  await click(m.lista_enviar());
  expect(chatStore('srv', 'sess').use.getState().deliveryFeedback).toEqual({ text: m.mobile_queue_direct_queued(), warning: true });
});

test('envia identidades nativas e mantém a pergunta quando RPC falha', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"detail":"indisponível"}', { status: 503 })));
  await open();
  expect(container.textContent).not.toContain(m.askq_digitar_resposta());
  expect(container.textContent).not.toContain(m.askq_conversar_sobre());
  await click('Primeira');
  await click(m.lista_enviar());
  const options = vi.mocked(fetch).mock.calls[0][1];
  expect(JSON.parse(options?.body as string)).toMatchObject({
    request_id: 41, answers: [{ question_id: 'choice', indices: [0] }],
  });
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(true);
  expect(mocks.replace).not.toHaveBeenCalled();
  expect(container.textContent).toContain('indisponível');
  expect(vi.mocked(fetch).mock.calls[0][0]).toBe('http://teste/api/sessions/sess/answer');
});

test('foco entra na solicitação depois da apresentação e muda só para nova pergunta', async () => {
  await open();
  expect(focusNavigation.send).not.toHaveBeenCalled();
  act(() => focusNavigation.listener?.({ data: { closing: false } }));
  const heading = container.querySelector('[role="header"]');
  expect(heading).not.toBeNull();
  expect(focusNavigation.send).toHaveBeenCalledExactlyOnceWith(heading, 'focus');
  await act(async () => chatStore('srv', 'sess').use.setState({ preview: 'token novo' }));
  expect(focusNavigation.send).toHaveBeenCalledTimes(1);
  await act(async () => chatStore('srv', 'sess').openAsk({ ...payload, request_id: 42 }));
  expect(focusNavigation.send).toHaveBeenCalledTimes(2);
  act(() => focusNavigation.listener?.({ data: { closing: true } }));
  await act(async () => chatStore('srv', 'sess').openAsk({ ...payload, request_id: 43 }));
  expect(focusNavigation.send).toHaveBeenCalledTimes(2);
});

test('dois toques e cancelar durante resposta fazem só uma mutação', async () => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { finish = resolve; })));
  await open({ ...payload, is_async: true, request_id: 'async-1' });
  await click('Primeira');
  const send = [...container.querySelectorAll('button')].find((b) => b.textContent === m.lista_enviar())!;
  const cancel = [...container.querySelectorAll('button')].find((b) => b.textContent === m.comum_cancelar())!;
  act(() => { send.click(); send.click(); cancel.click(); });
  expect(fetch).toHaveBeenCalledTimes(1);
  await act(async () => finish(new Response('{"ok":true}')));
});

test('gesto de voltar do VoiceOver fecha a folha sem descartar a pergunta assíncrona', async () => {
  await open({ ...payload, is_async: true, request_id: 'async-1' });
  expect(focusNavigation.escape).toBeDefined();
  await act(async () => focusNavigation.escape?.());
  expect(mocks.back).toHaveBeenCalledTimes(1);
  expect(fetch).not.toHaveBeenCalled();
  await act(async () => root.render(null));
  expect(chatStore('srv', 'sess').use.getState().askPayload?.request_id).toBe('async-1');
  expect(fetch).not.toHaveBeenCalled();
});

test('o destaque âmbar continua visível no Neutro sem título opcional e na revisão', async () => {
  useAparencia.setState({ paleta: 'neutral', destaquePergunta: 'amber' });
  await open({ ...payload, questions: [{ ...payload.questions[0], header: '' }] });
  const highlight = () => [...container.querySelectorAll('span')].find(el => el.textContent === '?')?.style.color;
  expect(highlight()).toBe('#f90');
  await click('Primeira');
  expect(container.textContent).toContain(m.askq_revisar());
  expect(highlight()).toBe('#f90');
});

test('trocar a paleta mantém o cabeçalho e as escolhas e só envia na ordem dos toques após revisar', async () => {
  const recommended = 'primeira (Recomendado)';
  const item = { ...payload.questions[0], multiSelect: true, options: [
    { label: recommended, description: 'detalhe', preview: 'prévia' },
    { label: 'segunda', description: '' },
    { label: 'terceira', description: '' },
  ] };
  await open({ ...payload, questions: [item], more_after: 1 });
  expect(container.querySelector('[role="header"]')?.textContent).toBe(m.board_precisa_de_voce());
  expect(container.textContent?.split(m.board_precisa_de_voce())).toHaveLength(2);
  expect(container.textContent).toContain(m.askq_more_after({ n: 1 }));
  const boxes = () => [...container.querySelectorAll<HTMLButtonElement>('[role="checkbox"]')];
  const checked = () => boxes().map(box => box.getAttribute('aria-checked'));
  expect(checked()).toEqual(['false', 'false', 'false']);
  expect(boxes()[0].textContent).toContain('Recomendado');
  expect(boxes()[0].textContent).not.toContain('(Recomendado)');
  expect(boxes()[0].textContent).toContain('prévia');
  await act(async () => boxes()[2].click());
  await act(async () => boxes()[0].click());
  expect(checked()).toEqual(['true', 'false', 'true']);
  const heading = container.querySelector('[role="header"]');
  act(() => useAparencia.setState({ paleta: 'neutral' }));
  expect(container.querySelector('[role="header"]')).toBe(heading);
  expect(container.textContent?.split(m.board_precisa_de_voce())).toHaveLength(2);
  expect(container.textContent).toContain(m.estado_aguardando());
  expect(boxes()[0].textContent).not.toContain('(Recomendado)');
  expect(checked()).toEqual(['true', 'false', 'true']);
  await click(m.askq_proximo());
  expect(container.textContent).toContain(item.header);
  expect(container.textContent).toContain(item.question);
  expect(container.textContent).toContain('terceira, primeira (Recomendado)');
  await click(m.comum_voltar());
  expect(checked()).toEqual(['true', 'false', 'true']);
  await click(m.askq_proximo());
  expect(fetch).not.toHaveBeenCalled();
  await click(m.lista_enviar());
  expect(JSON.parse(vi.mocked(fetch).mock.calls[0][1]?.body as string)).toMatchObject({
    answers: [{ question_id: 'choice', kind: 'option', multi: true, indices: [2, 0], labels: ['terceira', recommended] }],
  });
});

test('cancelamento assíncrono usa o servidor da rota e bloqueia a resposta', async () => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { finish = resolve; })));
  await open({ ...payload, is_async: true, request_id: 'async-1' });
  await click('Primeira');
  await click(m.comum_cancelar());
  await click(m.lista_enviar());
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(vi.mocked(fetch).mock.calls[0][0]).toBe('http://teste/api/sessions/sess/question/skip');
  await act(async () => finish(new Response('{"ok":true}')));
});

test.each([false, true])('resultado tardio não fecha pergunta sem ID nem mostra erro antigo: %s', async (fail) => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { finish = resolve; })));
  await open({ questions: payload.questions });
  await click('Primeira');
  await click(m.lista_enviar());
  const next = { questions: [{ ...payload.questions[0], question: 'Outra?', options: [] }] };
  await act(async () => chatStore('srv', 'sess').openAsk(next));
  await act(async () => finish(new Response(fail ? '{"detail":"erro-antigo"}' : '{"ok":true}', { status: fail ? 503 : 200 })));
  expect(chatStore('srv', 'sess').use.getState().askPayload).toBe(next);
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(true);
  expect(container.textContent).toContain('Outra?');
  expect(container.textContent).not.toContain('erro-antigo');
  expect(mocks.replace).not.toHaveBeenCalled();
});

test.each([false, true])('A e B idênticas usam tokens próprios; retorno atrasado não fecha B: %s', async (fail) => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn()
    .mockImplementationOnce(() => new Promise<Response>((resolve) => { finish = resolve; }))
    .mockImplementation(async () => new Response('{"ok":true}')));
  const first = { ...payload, request_id: 0, interaction_id: 'form-a' };
  const second = { ...first, interaction_id: 'form-b' };
  await open(first);
  chatStore('srv', 'sess').use.setState({ stateEvent: {
    session: 'sess', state: 'awaiting_input', question: 'Permitir?', options: ['Sim'], interaction_id: 'approval-a',
  } });
  await click('Primeira');
  await click(m.lista_enviar());
  expect(JSON.parse(vi.mocked(fetch).mock.calls[0][1]?.body as string)).toMatchObject({ request_id: 0, interaction_id: 'form-a' });
  await act(async () => chatStore('srv', 'sess').openAsk(second));
  expect(first.questions).toEqual(second.questions);
  expect(container.textContent).not.toContain(m.askq_revisar());
  await act(async () => finish(new Response(fail ? '{"detail":"erro-antigo"}' : '{"ok":true}', { status: fail ? 409 : 200 })));
  expect(chatStore('srv', 'sess').use.getState().askPayload).toBe(second);
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(true);
  expect(container.textContent).not.toContain('erro-antigo');
  expect(mocks.back).not.toHaveBeenCalled();
  await click('Primeira');
  await click(m.lista_enviar());
  expect(JSON.parse(vi.mocked(fetch).mock.calls[1][1]?.body as string)).toMatchObject({ request_id: 0, interaction_id: 'form-b' });
  expect(chatStore('srv', 'sess').use.getState().stateEvent?.interaction_id).toBe('approval-a');
});

test('erro de identidade Claude preserva rascunho e não redireciona nem repete', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"detail":"interaction_stale"}', { status: 409 })));
  await open({ questions: payload.questions, interaction_id: 'form-a' });
  await click('Primeira');
  await click(m.lista_enviar());
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(true);
  expect(container.textContent).toContain('interaction_stale');
  expect(container.textContent).toContain(m.askq_revisar());
  expect(mocks.replace).not.toHaveBeenCalled();
  expect(fetch).toHaveBeenCalledTimes(1);
});

test('fallback é entrega por texto e resposta incerta mantém a pergunta visível', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"ok":false}')));
  await open();
  await click('Primeira');
  await click(m.lista_enviar());
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(true);
  expect(container.textContent).toContain(m.native_action_uncertain());
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"ok":true,"fallback":true}')));
  await click(m.lista_enviar());
  expect(mocks.dismissTo).toHaveBeenCalledWith(expect.stringMatching(/^\/s\/srv\/sess\?askFallback=\d+$/));
  expect(mocks.replace).not.toHaveBeenCalled();
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(false);
});

test.each(['review', 'text'])('cancelar Expo guarda o token exibido mesmo com objeto reutilizado: %s', async (step) => {
  const displayed: AskQuestionPayload = { ...payload, is_async: true,
    request_id: 'same-native-id', interaction_id: 'form-a',
    questions: step === 'text' ? [{ ...payload.questions[0], options: [] }] : payload.questions };
  const onClose = vi.fn();
  await act(async () => root.render(React.createElement(AskStepper, {
    scope: 'srv/sess', payload: displayed, onSubmit: vi.fn(), onClose,
  })));
  if (step === 'review') await click('Primeira');
  displayed.interaction_id = 'form-b';
  await click(m.comum_cancelar());
  expect(onClose).toHaveBeenLastCalledWith(expect.objectContaining({
    request_id: 'same-native-id', interaction_id: 'form-a',
  }));
});

test('enviar Expo transmite a pergunta exibida mesmo com objeto reutilizado', async () => {
  const displayed: AskQuestionPayload = { ...payload, request_id: 'same-native-id', interaction_id: 'form-a' };
  const onSubmit = vi.fn(async () => {});
  await act(async () => root.render(React.createElement(AskStepper, { scope: 'srv/sess', payload: displayed, onSubmit })));
  await click('Primeira');
  displayed.interaction_id = 'form-b';
  await click(m.lista_enviar());
  expect(onSubmit).toHaveBeenLastCalledWith(
    [expect.objectContaining({ question_id: 'choice', indices: [0] })],
    expect.objectContaining({ request_id: 'same-native-id', interaction_id: 'form-a' }),
  );
});

test.each(['accepted', 'rejected', 'unknown'])('descarte Expo envia A exibida e preserva B no retorno %s', async (outcome) => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn()
    .mockImplementationOnce(() => new Promise<Response>((resolve) => { finish = resolve; }))
    .mockImplementation(async () => new Response('{"ok":true}')));
  const first = { ...payload, is_async: true, request_id: 'same-native-id', interaction_id: 'form-a' };
  const second = { ...first, interaction_id: 'form-b' };
  await open(first);
  await click('Primeira');
  await click(m.comum_cancelar());
  expect(JSON.parse(vi.mocked(fetch).mock.calls[0][1]?.body as string)).toEqual({
    request_id: 'same-native-id', interaction_id: 'form-a',
  });
  await act(async () => chatStore('srv', 'sess').openAsk(second));
  await act(async () => finish(new Response(outcome === 'rejected' ? '{"detail":"erro-antigo"}'
    : JSON.stringify({ ok: outcome === 'accepted' }), { status: outcome === 'rejected' ? 409 : 200 })));
  expect(chatStore('srv', 'sess').use.getState().askPayload).toBe(second);
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(true);
  expect(container.textContent).not.toContain('erro-antigo');
  expect(mocks.back).not.toHaveBeenCalled();
  await click('Primeira');
  await click(m.comum_cancelar());
  expect(JSON.parse(vi.mocked(fetch).mock.calls[1][1]?.body as string)).toEqual({
    request_id: 'same-native-id', interaction_id: 'form-b',
  });
});

test('ACK de cancelamento antigo não fecha pergunta em outro servidor', async () => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { finish = resolve; })));
  await open({ ...payload, is_async: true, request_id: 'async-1' });
  await click('Primeira');
  await click(m.comum_cancelar());
  mocks.params = { server: 'other', name: 'sess' };
  chatStore('other', 'sess').openAsk({ ...payload, request_id: 42 });
  await act(async () => root.render(React.createElement(AskSheet)));
  const backs = mocks.back.mock.calls.length;
  await act(async () => finish(new Response('{"ok":true}')));
  expect(chatStore('other', 'sess').use.getState().askOpen).toBe(true);
  expect(mocks.back).toHaveBeenCalledTimes(backs);
  expect(mocks.replace).not.toHaveBeenCalled();
});

test('SSE resolvido antes do ACK ainda mostra fallback da própria resposta', async () => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { finish = resolve; })));
  await open();
  await click('Primeira');
  await click(m.lista_enviar());
  await act(async () => chatStore('srv', 'sess').use.setState({ askPayload: null, askOpen: false }));
  expect(mocks.back).not.toHaveBeenCalled();
  await act(async () => finish(new Response('{"ok":true,"fallback":true}')));
  expect(mocks.dismissTo).toHaveBeenCalledWith(expect.stringMatching(/^\/s\/srv\/sess\?askFallback=\d+$/));
  expect(mocks.replace).not.toHaveBeenCalled();
});

test('reemissão sem ID preserva a revisão e a trava da resposta em voo', async () => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { finish = resolve; })));
  await open({ questions: payload.questions });
  await click('Primeira');
  await click(m.lista_enviar());
  await act(async () => chatStore('srv', 'sess').openAsk({ questions: payload.questions }));
  expect(container.textContent).toContain(m.askq_revisar());
  await click(m.askq_enviando());
  expect(fetch).toHaveBeenCalledTimes(1);
  await act(async () => finish(new Response('{"ok":true}')));
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(false);
});

test('erro atual fora do Codex mantém o espelho como saída com aviso', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"detail":"indisponível"}', { status: 503 })));
  await open({ questions: payload.questions });
  await click('Primeira');
  await click(m.lista_enviar());
  expect(mocks.replace).toHaveBeenCalledWith(`/s/srv/sess/terminal?aviso=${encodeURIComponent('503: indisponível')}`);
  expect(fetch).toHaveBeenCalledTimes(1);
});

test('resolução externa depois de erro fecha a folha sem conservar o aviso velho', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"detail":"indisponível"}', { status: 503 })));
  await open();
  await click('Primeira');
  await click(m.lista_enviar());
  expect(container.textContent).toContain('indisponível');
  await act(async () => chatStore('srv', 'sess').use.setState({ askPayload: null, askOpen: false }));
  expect(container.textContent).not.toContain('indisponível');
  expect(mocks.back).toHaveBeenCalled();
});

test('geração muda mesmo com payload reutilizado e transições agrupadas pelo React', async () => {
  let finish!: (response: Response) => void;
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { finish = resolve; })));
  const request = { questions: payload.questions };
  await open(request);
  await click('Primeira');
  await click(m.lista_enviar());
  await act(async () => {
    const chat = chatStore('srv', 'sess');
    chat.markAskDismissed();
    chat.openAsk(request);
  });
  await act(async () => finish(new Response('{"ok":true}')));
  expect(chatStore('srv', 'sess').use.getState().askPayload).toBe(request);
  expect(chatStore('srv', 'sess').use.getState().askOpen).toBe(true);
  expect(container.textContent).not.toContain(m.askq_revisar());
});

test('volta da revisão para a pergunta em vez de obrigar o cancelar', async () => {
  // Escolha única avança sozinha ao tocar: um toque errado precisa de volta, não de recomeço.
  await open({ provider: 'codex', request_id: 43, questions: [{
    id: 'choice', header: 'Escolha', question: 'Qual?', multiSelect: false,
    options: [{ label: 'Primeira', description: '' }, { label: 'Segunda', description: '' }],
  }] });
  await click('Segunda');
  expect(container.textContent).toContain(m.askq_revisar());
  await click(m.comum_voltar());
  expect(container.textContent).not.toContain(m.askq_revisar());
  await click('Primeira');
  await click(m.lista_enviar());
  expect(JSON.parse(vi.mocked(fetch).mock.calls[0][1]?.body as string)).toMatchObject({
    request_id: 43, answers: [{ question_id: 'choice', indices: [0] }],
  });
});

test('troca a pergunta aberta pelo ID novo e protege texto secreto na entrada e revisão', async () => {
  await open();
  await click('Primeira');
  await act(async () => chatStore('srv', 'sess').openAsk({
    provider: 'codex', request_id: 42,
    questions: [{ id: 'secret', header: 'Segredo', question: 'Qual segredo?', multiSelect: false,
      isSecret: true, options: [] }],
  }));
  const input = container.querySelector('input')!;
  expect(input.type).toBe('password');
  await act(async () => {
    input.value = 'valor-secreto';
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await click(m.comum_confirmar());
  expect(container.textContent).toContain('••••••');
  expect(container.textContent).not.toContain('valor-secreto');
  await click(m.lista_enviar());
  expect(JSON.parse(vi.mocked(fetch).mock.calls[0][1]?.body as string)).toMatchObject({
    request_id: 42, answers: [{ question_id: 'secret', value: 'valor-secreto' }],
  });
});

test('marcar opção vibra seleção; envio vibra sucesso ou erro', async () => {
  const onSubmit = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error('x'));
  await act(async () => root.render(React.createElement(AskStepper, { scope: 'srv/sess', payload, onSubmit })));
  await click('Primeira');
  expect(haptic.selection).toHaveBeenCalledTimes(1);
  await click(m.lista_enviar());
  expect(haptic.success).toHaveBeenCalledTimes(1);
  await click(m.lista_enviar());
  expect(haptic.error).toHaveBeenCalledTimes(1);
});

test('Antigravity segue o contrato do desktop: respeita isOther, omite conversar e mostra pergunta na revisão', async () => {
  const onSubmit = vi.fn().mockResolvedValue(undefined);
  // 1) Sem isOther: não mostra "Digitar resposta" nem "Conversar sobre isso"; revisão cai para q.question quando header é vazio.
  const agyBase: AskQuestionPayload = {
    provider: 'antigravity',
    interaction_id: 'agy-1',
    questions: [{
      header: '',
      question: 'Qual banco usar?',
      multiSelect: false,
      isOther: false,
      options: [{ label: 'Postgres', description: '' }, { label: 'SQLite', description: '' }],
    }],
  };
  const typeAnswer = semEmoji(m.askq_digitar_resposta());
  const chatAbout = semEmoji(m.askq_conversar_sobre());
  await act(async () => root.render(React.createElement(AskStepper, { scope: 'srv/sess', payload: agyBase, onSubmit })));
  expect(container.textContent).not.toContain(typeAnswer);
  expect(container.textContent).not.toContain(chatAbout);
  await click('Postgres');
  expect(container.textContent).toContain(m.askq_revisar());
  expect(container.textContent).toContain('Qual banco usar?');

  // 2) Escolha única com isOther: mostra "Digitar resposta" e segue sem "Conversar sobre isso".
  await act(async () => root.render(React.createElement(AskStepper, {
    scope: 'srv/sess', payload: { ...agyBase, interaction_id: 'agy-2', questions: [{ ...agyBase.questions[0], isOther: true }] },
    onSubmit,
  })));
  expect(container.textContent).toContain(typeAnswer);
  expect(container.textContent).not.toContain(chatAbout);

  // 3) Múltipla escolha com isOther: não oferece campo livre (no agy Enter em Other enviaria o menu).
  await act(async () => root.render(React.createElement(AskStepper, {
    scope: 'srv/sess', payload: { ...agyBase, interaction_id: 'agy-3', questions: [{ ...agyBase.questions[0], multiSelect: true, isOther: true }] },
    onSubmit,
  })));
  expect(container.textContent).not.toContain(typeAnswer);
  expect(container.textContent).not.toContain(chatAbout);

  // 3b) Pelo formulário do ACP (sem terminal), a múltipla escolha aceita o texto.
  await act(async () => root.render(React.createElement(AskStepper, {
    scope: 'srv/sess', payload: { ...agyBase, form: true, interaction_id: 'agy-3b', questions: [{ ...agyBase.questions[0], multiSelect: true, isOther: true }] },
    onSubmit,
  })));
  expect(container.textContent).toContain(typeAnswer);

  // 4) Sem opções: abre campo de texto diretamente.
  await act(async () => root.render(React.createElement(AskStepper, {
    scope: 'srv/sess', payload: { ...agyBase, interaction_id: 'agy-4', questions: [{ ...agyBase.questions[0], options: [] }] },
    onSubmit,
  })));
  expect(container.querySelector('textarea')).not.toBeNull();
});

test('OpenCode: texto livre com isOther também na múltipla escolha, sem "Conversar sobre isso"', async () => {
  const typeAnswer = semEmoji(m.askq_digitar_resposta());
  const question = { id: 'q1', header: '', question: 'Qual banco usar?', multiSelect: true, options: [{ label: 'Postgres', description: '' }] };
  for (const isOther of [true, false]) {
    await act(async () => root.render(React.createElement(AskStepper, {
      scope: 'srv/sess', payload: { provider: 'opencode', form: true, interaction_id: `oc-${isOther}`, questions: [{ ...question, isOther }] },
      onSubmit: vi.fn(),
    })));
    expect(container.textContent!.includes(typeAnswer)).toBe(isOther);
    expect(container.textContent).not.toContain(semEmoji(m.askq_conversar_sobre()));
  }
});

test('fechar e reabrir a folha volta na mesma pergunta com as escolhas feitas', async () => {
  const two: AskQuestionPayload = {
    provider: 'antigravity', interaction_id: 'draft-1',
    questions: [
      { id: 'q1', header: '', question: 'Cor?', multiSelect: false, options: [{ label: 'Azul', description: '' }, { label: 'Verde', description: '' }] },
      { id: 'q2', header: '', question: 'Frutas?', multiSelect: true, options: [{ label: 'Maçã', description: '' }, { label: 'Uva', description: '' }] },
    ],
  };
  const onSubmit = vi.fn(async () => {});
  await act(async () => root.render(React.createElement(AskStepper, { scope: 'srv/sess', payload: two, onSubmit })));
  await click('Azul');
  expect(container.textContent).toContain('Frutas?');
  await act(async () => root.render(React.createElement('div')));
  await act(async () => root.render(React.createElement(AskStepper, { scope: 'srv/sess', payload: { ...two }, onSubmit })));
  expect(container.textContent).toContain('Frutas?');
  expect(container.textContent).not.toContain('Cor?');
  // A mesma pergunta noutra conversa (Pi e Kimi não mandam identidade) começa do zero.
  await act(async () => root.render(React.createElement('div')));
  await act(async () => root.render(React.createElement(AskStepper, { scope: 'srv/outra', payload: { ...two }, onSubmit })));
  expect(container.textContent).toContain('Cor?');
});

test('a resposta livre em digitação volta com a folha reaberta', async () => {
  const one: AskQuestionPayload = {
    provider: 'antigravity', interaction_id: 'draft-3',
    questions: [{ id: 'q1', header: '', question: 'Cor?', multiSelect: false, isOther: true, options: [{ label: 'Azul', description: '' }] }],
  };
  const reopen = async () => {
    await act(async () => root.render(React.createElement('div')));
    await act(async () => root.render(React.createElement(AskStepper, { scope: 'srv/sess', payload: { ...one }, onSubmit: async () => {} })));
  };
  await reopen();
  await click(semEmoji(m.askq_digitar_resposta()));
  await act(async () => {
    const input = container.querySelector('textarea')!;
    input.value = 'Roxo';
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await reopen();
  expect(container.querySelector('textarea')?.value).toBe('Roxo');
});

test('texto colado com quebra de linha segue numa linha só', async () => {
  const onSubmit = vi.fn(async () => {});
  await act(async () => root.render(React.createElement(AskStepper, {
    scope: 'srv/sess', payload: { interaction_id: 'paste-1', questions: [{ id: 'q1', header: '', question: 'Cor?', multiSelect: false, options: [] }] }, onSubmit,
  })));
  await click(semEmoji(m.askq_digitar_resposta()));
  await act(async () => setFieldValue(container.querySelector('textarea')!, 'Azul\n  e verde'));
  await click(m.comum_confirmar());
  await click(m.lista_enviar());
  expect(onSubmit).toHaveBeenCalledWith([expect.objectContaining({ kind: 'text', value: 'Azul e verde' })], expect.anything());
});

test('o rascunho só sai quando a resposta foi entregue', async () => {
  const one: AskQuestionPayload = {
    provider: 'antigravity', interaction_id: 'draft-2',
    questions: [{ id: 'q1', header: '', question: 'Cor?', multiSelect: false, options: [{ label: 'Azul', description: '' }, { label: 'Verde', description: '' }] }],
  };
  const reopen = async (onSubmit: () => Promise<boolean | void>) => {
    await act(async () => root.render(React.createElement('div')));
    await act(async () => root.render(React.createElement(AskStepper, { scope: 'srv/sess', payload: { ...one }, onSubmit })));
  };
  await reopen(async () => {});
  await click('Azul');
  await click(m.lista_enviar());
  // Falha de envio ou consentimento recusado: a folha reaberta continua na revisão.
  await reopen(async () => true);
  expect(container.textContent).toContain(m.askq_revisar());
  await click(m.lista_enviar());
  await reopen(async () => true);
  expect(container.textContent).not.toContain(m.askq_revisar());
  expect(container.textContent).toContain('Cor?');
});
