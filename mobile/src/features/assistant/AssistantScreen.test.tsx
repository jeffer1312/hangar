// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vitest';
import { configureApi, _limparEsfriamentoParaTestes } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';
import { _resetDiagForTests } from '../../../../packages/core/src/diag';
import * as m from '@hangar/core/src/paraglide/messages';

const h = vi.hoisted(() => ({ push: vi.fn(), back: vi.fn(), params: {} as Record<string, string> }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: h.push, back: h.back, replace: vi.fn(), canGoBack: () => true }), useLocalSearchParams: () => h.params }));
vi.mock('react-native-keyboard-controller', async () => ({ KeyboardAvoidingView: (await import('react-native')).View }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown }: { markdown: string }) => createElement('article', null, markdown) }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({}) }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../machines/parts', () => ({ Notice: ({ text }: { text: string }) => (text ? createElement('p', { role: 'alert' }, text) : null) }));
vi.mock('../create/SettingRow', () => ({ SettingRow: () => null }));
vi.mock('../scheduledTasks/TaskRow', () => ({ taskWeekdays: () => ['dom', 'seg', 'ter', 'qua', 'qui', 'sex', 'sáb'] }));
vi.mock('../../stores/sessions', () => ({ useSessions: { getState: () => ({ retain: () => () => {} }) } }));
vi.mock('../../stores/servers', async () => {
  const { create } = await import('zustand');
  const useServers = create(() => ({ servers: [] as { id: string; label: string; baseUrl: string; token: string }[], activeId: null as string | null }));
  return { useServers };
});

import { useServers } from '../../stores/servers';
import { AssistantScreen } from './AssistantScreen';
import { applyAssistantEvent, useAssistantLive } from './model';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' };
const settings = { enabled: true, beta: true, configured: true, times: ['08:00'], weekdays: [1, 2, 3, 4, 5], model: 'sonnet', budget_usd: 0.5, notes: [] };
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
  h.push.mockReset(); h.back.mockReset(); h.params = {};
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
  };
  fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
    const route = routes[`${init?.method ?? 'GET'} ${new URL(String(url)).pathname}`];
    if (!route) throw new Error(`Rota inesperada: ${init?.method ?? 'GET'} ${String(url)}`);
    return route(init, new URL(String(url)));
  });
  host = document.createElement('div'); root = createRoot(host);
});
afterEach(async () => { await act(async () => root.unmount()); vi.restoreAllMocks(); _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); _resetDiagForTests(); });

const mount = () => act(async () => { root.render(createElement(AssistantScreen)); });
// Espera pela condição: as leituras passam pelo fetch falso, que responde na hora.
const until = (check: () => void) => act(async () => { await vi.waitFor(check); });
const button = (label: string) => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label') === label || b.textContent === label);
const opened = () => until(() => expect(host.textContent).toContain(m.assistant_task_tag()));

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
  await act(async () => quiet[0].click());
  await until(() => expect(host.textContent).toContain('search_messages({"query":"to:me"})'));
  await act(async () => quiet[1].click());
  await until(() => expect(host.textContent).toContain(m.assistant_round_gone()));
});

it('aprovar troca o cartão pelo estado devolvido; ocultar cartão que já não está aberto relê a conversa sem erro', async () => {
  routes['POST /api/assistant/cards/k2/approve'] = () => json({ ...action, state: 'sent' });
  routes['POST /api/assistant/cards/k1/hide'] = () => json({ detail: { code: 'assistant_card_not_open', msg: 'x' } }, 409);
  await mount(); await opened();
  await act(async () => button(m.assistant_approve())!.click());
  await until(() => expect(host.textContent).toContain(m.assistant_state_sent()));
  messages = [{ ...base[3], card: { ...task, state: 'hidden' } }];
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

it('Iniciar leva à criação de sessão sem marcar o cartão', async () => {
  await mount(); await opened();
  await act(async () => button(m.assistant_start())!.click());
  expect(h.push).toHaveBeenCalledWith('/assistant-start');
  expect(calls('/api/assistant/cards/k1/start', 'POST')).toHaveLength(0);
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

it('sem conversa mostra o vazio', async () => {
  messages = [];
  await mount();
  await until(() => expect(host.textContent).toContain(m.assistant_empty()));
});

it('desligado oferece ligar, manda a configuração inteira e abre a conversa', async () => {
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
  expect(JSON.parse(String(calls('/api/assistant/settings', 'PUT')[0][1]?.body))).toEqual({ enabled: true, times: ['08:00'], weekdays: [1, 2, 3, 4, 5], model: 'sonnet', budget_usd: 0.5 });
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
