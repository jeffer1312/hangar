// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vitest';
import { configureApi, definirSemPrazo, _limparEsfriamentoParaTestes } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';
import { _resetDiagForTests } from '../../../../packages/core/src/diag';
import * as m from '@hangar/core/src/paraglide/messages';

const h = vi.hoisted(() => ({ push: vi.fn(), navigate: vi.fn(), ok: vi.fn(), erro: vi.fn() }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: h.push, navigate: h.navigate, back: vi.fn(), canGoBack: () => true }), useIsFocused: () => true }));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: h.ok, erro: h.erro } }));
vi.mock('expo-linear-gradient', async () => ({ LinearGradient: (await import('react-native')).View }));
vi.mock('../../stores/sessions', () => ({
  useSessions: Object.assign((pick: (s: { rows: unknown[] }) => unknown) => pick({ rows: [] }), { getState: () => ({ retain: () => () => {} }) }),
}));
vi.mock('../../stores/servers', async () => {
  const { create } = await import('zustand');
  const useServers = create(() => ({ servers: [] as { id: string; label: string; baseUrl: string; token: string }[], activeId: null as string | null,
    setActive: (_id: string) => {} }));
  return { useServers };
});

import { useServers } from '../../stores/servers';
import { AssistantPage } from './AssistantPage';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' };
const note = { id: 'note', label: 'Notebook', baseUrl: 'https://note.test', token: 'owner' };
const at = '2026-12-15T11:00:00Z';
type Settings = Record<string, unknown> & { enabled: boolean; beta: boolean };
const baseSettings = (): Settings => ({ enabled: true, beta: true, configured: true, enabled_at: at, times: ['08:00', '14:00'], weekdays: [1, 2, 3, 4, 5],
  model: 'sonnet', budget_usd: 0.5, notes: [{ id: 'n1', text: 'Avisos curtos, sem resumo.', at }], instructions: '', excluded_integrations: [] });
const integrations = [
  { id: 'slack', name: 'Slack', logo: 'slack', status: 'connected', readable: true, used: true },
  { id: 'github', name: 'GitHub', logo: null, status: 'connected', readable: true, used: true },
  { id: 'google-gmail', name: 'Gmail', logo: 'gmail', status: 'not_connected', readable: false, used: true },
];
const overview = {
  days: Array.from({ length: 7 }, (_, i) => ({ date: `2026-12-${10 + i}`, rounds: i, with_news: 1, cards: 1, cards_accepted: 0, sessions_opened: 0, cost_usd: 0.1 })),
  activity: [{ round: 'r1', at, trigger: 'schedule', status: 'done', posted: false, summary: false, cards: 0, actions: [], integrations_read: ['slack'], sessions_read: 6 }],
};
let root: Root;
let host: HTMLDivElement;
let fetchMock: MockInstance<typeof globalThis.fetch>;
let states: Record<string, { settings: Settings; machine: string; running: boolean; next_run_at: string | null; integrations: typeof integrations }>;
let routes: Record<string, (init?: RequestInit) => Response | Promise<Response>>;
const json = (value: unknown, code = 200) => new Response(JSON.stringify(value), { status: code });
const sent = (hostName: string, path: string, method: string) => fetchMock.mock.calls
  .filter(([url, init]) => new URL(String(url)).host === hostName && new URL(String(url)).pathname === path && (init?.method ?? 'GET') === method)
  .map(([, init]) => (init?.body ? JSON.parse(String(init.body)) : null));
const order: string[] = [];

beforeEach(() => {
  _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); _resetDiagForTests();
  h.push.mockReset(); h.navigate.mockReset(); h.ok.mockReset(); h.erro.mockReset(); order.length = 0;
  useServers.setState({ servers: [casa], activeId: 'casa' });
  configureApi({ getBaseUrl: () => casa.baseUrl, getToken: () => casa.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  states = {
    'casa.test': { settings: baseSettings(), machine: 'jefferson-pc', running: false, next_run_at: null, integrations },
    'note.test': { settings: { ...baseSettings(), enabled: false, beta: false, enabled_at: null, notes: [] }, machine: 'notebook-jefferson', running: false,
      next_run_at: null, integrations },
  };
  routes = {};
  fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
    const method = init?.method ?? 'GET';
    const target = new URL(String(url));
    const key = `${method} ${target.host}${target.pathname}`;
    order.push(key);
    if (routes[key]) return routes[key](init);
    const state = states[target.host];
    if (target.pathname.startsWith('/api/diag')) return new Response(null, { status: 204 });
    if (!state) throw new Error(`Rota inesperada: ${key}`);
    if (method === 'GET' && target.pathname === '/api/assistant') return json(state);
    if (method === 'GET' && target.pathname === '/api/assistant/overview') return json(overview);
    if (method === 'PUT' && target.pathname === '/api/assistant/settings') {
      state.settings = { ...state.settings, ...JSON.parse(String(init?.body)) };
      return json(state.settings);
    }
    if (method === 'PUT' && target.pathname === '/api/assistant/beta') {
      state.settings = { ...state.settings, beta: JSON.parse(String(init?.body)).beta };
      return json(state);
    }
    if (method === 'DELETE' && target.pathname.startsWith('/api/assistant/notes/')) {
      const id = decodeURIComponent(target.pathname.split('/').pop()!);
      state.settings = { ...state.settings, notes: (state.settings.notes as { id: string }[]).filter((n) => n.id !== id) };
      return new Response(null, { status: 204 });
    }
    throw new Error(`Rota inesperada: ${key}`);
  });
  host = document.createElement('div'); root = createRoot(host);
});
afterEach(async () => { await act(async () => root.unmount()); vi.restoreAllMocks(); definirSemPrazo(() => false); _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); _resetDiagForTests(); });

const mount = () => act(async () => { root.render(createElement(AssistantPage)); });
const until = (check: () => void, timeout = 1000) => act(async () => { await vi.waitFor(check, { timeout }); });
const find = (label: string) => [...host.querySelectorAll<HTMLElement>('button')].find((b) => b.getAttribute('aria-label') === label || b.textContent === label);
const opened = () => until(() => expect(find(m.assistant_page_master())).toBeTruthy());
const checked = (label: string) => find(label)?.getAttribute('aria-checked');

it('o interruptor único desliga em toda máquina ligada e religa na dona', async () => {
  useServers.setState({ servers: [casa, note], activeId: 'casa' });
  states['note.test'].settings = { ...states['note.test'].settings, enabled: true, beta: false };
  await mount(); await opened();
  expect(checked(m.assistant_page_master())).toBe('true');
  await act(async () => find(m.assistant_page_master())!.click());
  await until(() => expect(checked(m.assistant_page_master())).toBe('false'));
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ enabled: false }]);
  expect(sent('note.test', '/api/assistant/settings', 'PUT')).toEqual([{ enabled: false }]);
  expect(host.textContent).toContain(m.assistant_page_off());

  await act(async () => find(m.assistant_page_master())!.click());
  await until(() => expect(checked(m.assistant_page_master())).toBe('true'));
  expect(sent('casa.test', '/api/assistant/settings', 'PUT').at(-1)).toEqual({ enabled: true });
  expect(sent('casa.test', '/api/assistant/beta', 'PUT')).toEqual([]);
});

it('ligar numa máquina fora do Beta liga o Beta antes', async () => {
  states['casa.test'].settings = { ...states['casa.test'].settings, enabled: false, beta: false };
  await mount(); await opened();
  await act(async () => find(m.assistant_page_master())!.click());
  await until(() => expect(checked(m.assistant_page_master())).toBe('true'));
  const writes = order.filter((k) => k.startsWith('PUT'));
  expect(writes).toEqual(['PUT casa.test/api/assistant/beta', 'PUT casa.test/api/assistant/settings']);
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ enabled: true }]);
});

it('trocar de máquina pede confirmação, liga o Beta da escolhida, desliga a dona e liga a escolhida com a configuração', async () => {
  useServers.setState({ servers: [casa, note], activeId: 'casa' });
  await mount(); await opened();
  await until(() => expect(find('Notebook')).toBeTruthy());
  await act(async () => find('Notebook')!.click());
  expect(host.textContent).toContain(m.assistant_page_move_question({ from: 'Casa', to: 'Notebook' }));
  await act(async () => find(m.assistant_page_move())!.click());
  await until(() => expect(states['note.test'].settings.enabled).toBe(true));
  expect(states['note.test'].settings.beta).toBe(true);
  expect(states['casa.test'].settings.enabled).toBe(false);
  expect(sent('note.test', '/api/assistant/settings', 'PUT')[0]).toMatchObject({ enabled: true, times: ['08:00', '14:00'], model: 'sonnet' });
  await until(() => expect(h.ok).toHaveBeenCalledWith(m.assistant_page_moved({ machine: 'Notebook' })));
});

it('as instruções gravam sozinhas depois da pausa, só com o campo mudado', async () => {
  await mount(); await opened();
  const input = host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.assistant_page_how_label()}"]`)!;
  await act(async () => { input.value = 'Seja breve.'; input.dispatchEvent(new Event('input', { bubbles: true })); });
  expect(host.textContent).toContain(m.assistant_page_saving());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ instructions: 'Seja breve.' }]), 3000);
  await until(() => expect(host.textContent).toContain(m.assistant_page_saved()));
  expect(host.textContent).toContain(m.assistant_page_count({ count: 11, max: 2000 }));
});

it('apagar a nota exige segurar; a nota some depois de apagada', async () => {
  await mount(); await opened();
  const hold = find(m.assistant_page_note_hold_label({ note: 'Avisos curtos, sem resumo.' }))!;
  expect(hold).toBeTruthy();
  await act(async () => hold.click());
  expect(sent('casa.test', '/api/assistant/notes/n1', 'DELETE')).toHaveLength(0);
  const props = (hold as unknown as Record<string, { onLongPress: () => void }>)[Object.keys(hold).find((k) => k.startsWith('__reactProps$'))!];
  await act(async () => props.onLongPress());
  await until(() => expect(host.textContent).not.toContain('Avisos curtos, sem resumo.'));
  expect(sent('casa.test', '/api/assistant/notes/n1', 'DELETE')).toHaveLength(1);
  expect(host.textContent).toContain(m.assistant_page_notes_empty());
});

it('"Ele usa" tira o app do Assistente; falha volta o interruptor e mostra o erro', async () => {
  await mount(); await opened();
  const label = m.assistant_page_uses_label({ app: 'GitHub' });
  await until(() => expect(checked(label)).toBe('true'));
  expect(host.textContent).toContain(m.assistant_page_apps_count({ connected: 2, used: 2 }));
  await act(async () => find(label)!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ excluded_integrations: ['github'] }]));
  expect(checked(label)).toBe('false');
  expect(host.textContent).toContain(m.assistant_page_apps_count({ connected: 2, used: 1 }));

  routes['PUT casa.test/api/assistant/settings'] = () => json({ detail: { code: 'boom', msg: 'servidor caiu' } }, 500);
  await act(async () => find(label)!.click());
  await until(() => expect(host.querySelector('[role="alert"]')?.textContent).toBe(m.assistant_page_save_failed({ error: 'boom' })));
  expect(checked(label)).toBe('false');
});

it('mostra os números da semana e a atividade montada da rodada', async () => {
  await mount(); await opened();
  await until(() => expect(host.textContent).toContain(m.assistant_page_stat_rounds_sub({ count: 7 })));
  expect(host.textContent).toContain('21');
  expect(host.textContent).toContain(`${m.assistant_page_act_quiet()} · ${m.assistant_page_act_read({ what: m.assistant_page_and({ a: 'Slack', b: m.assistant_page_sessions({ count: 6 }) }) })}`);
});
