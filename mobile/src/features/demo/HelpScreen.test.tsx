// @vitest-environment happy-dom
import React, { act, type ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ push: vi.fn(), disk: new Map<string, unknown>(), back: null as (() => void) | null }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('expo-constants', () => ({ default: { deviceName: 'fixture-phone' } }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: (key: string) => mocks.disk.get(key), getNumber: (key: string) => mocks.disk.get(key),
  getBoolean: (key: string) => mocks.disk.get(key), set: (key: string, value: unknown) => { mocks.disk.set(key, value); }, remove: (key: string) => mocks.disk.delete(key) }) }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: mocks.push }), useIsFocused: () => true, useFocusEffect: () => {}, Stack: { Screen: () => null } }));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 64, usePreventRemove: (on: boolean, back: () => void) => { mocks.back = on ? back : null; } }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown }: { markdown: string }) => <article>{markdown}</article> }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({}) }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => <div>{children}</div> }));
vi.mock('expo-blur', () => ({ BlurView: ({ children }: { children: ReactNode }) => children, BlurTargetView: ({ children }: { children: ReactNode }) => children }));
vi.mock('expo-glass-effect', () => ({ GlassView: ({ children }: { children: ReactNode }) => children, isLiquidGlassAvailable: () => false }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));

import { CONNECT_SERVICE_URL, useConnect } from '../connect/connectStore';
import { HelpScreen } from './HelpScreen';
import { HELP_ANSWERS } from './helpAnswers';
import { mountElement, setFieldValue, unmountAll } from '../../tests/dom';
import * as m from '@hangar/core/src/paraglide/messages';

const CONSENT = 'ai.help.consent.v1';
const account = { serviceUrl: CONNECT_SERVICE_URL, token: 'account-token', name: 'ana' };
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const reply = (answer: () => Response) => vi.stubGlobal('fetch', vi.fn(async () => answer()));
const asked = () => vi.mocked(fetch).mock.calls.map(([, init]) => JSON.parse(String(init?.body)) as { question: string; history: unknown[] });

let el: HTMLElement;
const field = () => el.querySelector('textarea')!;
const button = (label: string) => el.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
const click = (label: string) => act(async () => button(label)!.click());
const ask = async (question: string) => {
  await act(async () => setFieldValue(field(), question));
  await click(m.pergunta_enviar());
};
const open = async (signedIn: boolean, consent: boolean) => {
  if (consent) mocks.disk.set(CONSENT, true);
  useConnect.setState({ ...useConnect.getInitialState(), ready: true, account: signedIn ? account : null });
  el = await mountElement(<HelpScreen />);
};

beforeEach(() => {
  mocks.disk.clear();
  mocks.push.mockReset();
  reply(() => json({ answer: 'fixture-answer', remaining: 19 }));
});
afterEach(async () => {
  await unmountAll();
  vi.unstubAllGlobals();
});

it('a resposta pronta aparece sem rede, sem conta e sem aviso', async () => {
  await open(false, false);
  const [, picked] = HELP_ANSWERS;
  await click(picked.question());
  expect(el.textContent).toContain(picked.answer());
  expect(button(picked.question())).toBeNull();
  expect(fetch).not.toHaveBeenCalled();
});

it('sem o aceite nada é enviado, e recusar devolve a pergunta ao campo', async () => {
  await open(true, false);
  await ask('Funciona no Mac?');
  expect(el.textContent).toContain(m.help_notice_third_party());
  await click(m.ai_consent_not_now());
  expect(field().value).toBe('Funciona no Mac?');
  expect(mocks.disk.has(CONSENT)).toBe(false);
  expect(fetch).not.toHaveBeenCalled();
});

it('voltar no aviso fecha só o aviso e mantém a conversa', async () => {
  await open(true, false);
  const [picked] = HELP_ANSWERS;
  await click(picked.question());
  expect(mocks.back).toBeNull();
  await ask('Funciona no Mac?');
  await act(async () => mocks.back!());
  expect(el.textContent).toContain(picked.answer());
  expect(field().value).toBe('Funciona no Mac?');
});

it('sem conta o aceite leva ao cadastro e guarda a pergunta', async () => {
  await open(false, false);
  await ask('Funciona no Mac?');
  await click(m.help_notice_create());
  expect(mocks.push).toHaveBeenCalledWith('/connect?mode=create');
  expect(mocks.disk.get(CONSENT)).toBe(true);
  expect(field().value).toBe('Funciona no Mac?');
  expect(fetch).not.toHaveBeenCalled();
});

it('com conta, aceitar envia, e a próxima pergunta leva a conversa', async () => {
  await open(true, false);
  await ask(' Funciona no Mac? ');
  await click(m.ai_consent_continue());
  expect(el.textContent).toContain('fixture-answer');
  expect(field().value).toBe('');
  await ask('E no Linux?');
  expect(asked().map(({ question, history }) => ({ question, history }))).toEqual([
    { question: 'Funciona no Mac?', history: [] },
    { question: 'E no Linux?', history: [{ role: 'user', text: 'Funciona no Mac?' }, { role: 'assistant', text: 'fixture-answer' }] },
  ]);
});

it('no limite do dia mostra o cartão, devolve a pergunta e mantém as respostas prontas', async () => {
  await open(true, true);
  reply(() => json({ error: 'x', reason: 'help_limit', resets_at: 1 }, 429));
  await ask('Funciona no Mac?');
  expect(el.textContent).toContain(m.help_limit_body());
  expect(field().value).toBe('Funciona no Mac?');
  expect(button(HELP_ANSWERS[0].question())).not.toBeNull();
});

it('e-mail não confirmado leva à conta', async () => {
  await open(true, true);
  reply(() => json({ error: 'x', reason: 'email_unconfirmed' }, 403));
  await ask('Funciona no Mac?');
  expect(el.textContent).toContain(m.help_email_unconfirmed());
  await click(m.help_email_confirm());
  expect(mocks.push).toHaveBeenCalledWith('/connect');
});

it('falha mostra o motivo e devolve a pergunta', async () => {
  await open(true, true);
  reply(() => json({ error: 'x', reason: 'help_unavailable' }, 503));
  await ask('Funciona no Mac?');
  expect(el.textContent).toContain(m.help_unavailable());
  expect(field().value).toBe('Funciona no Mac?');
});

it('sessão recusada sai da conta e o próximo envio volta ao aviso', async () => {
  await open(true, true);
  reply(() => json({ error: 'x', reason: null }, 401));
  await ask('Funciona no Mac?');
  expect(useConnect.getState().account).toBeNull();
  expect(el.textContent).toContain(m.connect_session_ended());
  await click(m.pergunta_enviar());
  expect(button(m.help_notice_create())).not.toBeNull();
});
