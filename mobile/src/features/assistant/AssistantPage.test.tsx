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
// O player do vídeo puxa módulos nativos do Expo; o cartão dele não é o que esta página testa.
vi.mock('./AssistantVideo', () => ({ AssistantVideo: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: h.ok, erro: h.erro } }));
// O menu nativo vira os filhos e um botão por ação (o "Avisar depois de" escolhe por ele).
vi.mock('@react-native-menu/menu', () => ({
  MenuView: ({ children, actions, onPressAction }: { children: ReactNode; actions: { id: string; title: string; state?: string }[];
    onPressAction: (event: { nativeEvent: { event: string } }) => void }) => createElement('div', null, children,
    ...actions.map((a) => createElement('button', { key: a.id, 'data-action': a.id, 'data-state': a.state,
      onClick: () => onPressAction({ nativeEvent: { event: a.id } }) }, a.title))),
}));
vi.mock('expo-linear-gradient', async () => ({ LinearGradient: (await import('react-native')).View }));
// A linha do número de agente traz a folha de contatos, que carrega estes módulos nativos.
vi.mock('@lodev09/react-native-true-sheet', () => ({ TrueSheet: () => null }));
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('expo-blur', async () => ({ BlurView: (await import('react-native')).View }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));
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
import { applyAssistantEvent, useAssistantLive } from './model';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' };
const note = { id: 'note', label: 'Notebook', baseUrl: 'https://note.test', token: 'owner' };
const at = '2026-12-15T11:00:00Z';
type Settings = Record<string, unknown> & { enabled: boolean; beta: boolean };
const baseSettings = (): Settings => ({ enabled: true, beta: true, configured: true, enabled_at: at, times: ['08:00', '14:00'], weekdays: [1, 2, 3, 4, 5],
  model: 'sonnet', quota_ceiling_pct: 90, notes: [{ id: 'n1', text: 'Avisos curtos, sem resumo.', at }], instructions: '', excluded_integrations: [] });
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
  useAssistantLive.setState({ byServer: {} });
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
    // Servidor sem o zap: a linha do número de agente não aparece.
    if (method === 'GET' && target.pathname === '/api/zap') return json({ detail: 'Not Found' }, 404);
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
const field = (label: string) => host.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`)!;
const type = (label: string, value: string) => act(async () => { const input = field(label); input.value = value; input.dispatchEvent(new Event('input', { bubbles: true })); });
/** As props do TextInput no DOM do mock, onde o onEndEditing não vira evento. */
const inputProps = (label: string) => {
  const el = field(label) as unknown as Record<string, Record<string, () => void>>;
  return el[Object.keys(el).find((k) => k.startsWith('__reactProps$'))!];
};
const failPut = (hostName: string) => { routes[`PUT ${hostName}/api/assistant/settings`] = () => json({ detail: { code: 'boom', msg: 'servidor caiu' } }, 500); };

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
  await until(() => expect(host.querySelector('[role="alert"]')?.textContent).toBe(m.assistant_page_save_failed({ error: 'servidor caiu' })));
  expect(checked(label)).toBe('false');
});

it('mostra os números da semana e a atividade montada da rodada', async () => {
  await mount(); await opened();
  await until(() => expect(host.textContent).toContain(m.assistant_page_stat_rounds_sub({ count: 7 })));
  expect(host.textContent).toContain('21');
  expect(host.textContent).toContain(`${m.assistant_page_act_quiet()} · ${m.assistant_page_act_read({ what: m.assistant_page_and({ a: 'Slack', b: m.assistant_page_sessions({ count: 6 }) }) })}`);
});

it('falha ao gravar o horário aparece no cartão de horário, não sob as instruções', async () => {
  await mount(); await opened();
  failPut('casa.test');
  await act(async () => find(m.assistant_page_remove_time({ time: '14:00' }))!.click());
  await until(() => expect(host.querySelectorAll('[role="alert"]')).toHaveLength(1));
  expect(host.textContent).toContain('14:00');
  expect(host.textContent).toContain(m.assistant_page_saved_auto());
  expect(host.textContent).not.toContain(m.assistant_page_saving());
});

it('teto de uso que não grava volta ao valor salvo', async () => {
  await mount(); await opened();
  failPut('casa.test');
  await type(m.assistant_page_quota_label(), '80');
  await act(async () => inputProps(m.assistant_page_quota_label()).onEndEditing());
  await until(() => expect(host.querySelector('[role="alert"]')?.textContent).toBe(m.assistant_page_save_failed({ error: 'servidor caiu' })));
  expect(field(m.assistant_page_quota_label()).value).toBe('90');
});

it('teto de uso fora de 50 a 100 não grava', async () => {
  await mount(); await opened();
  await type(m.assistant_page_quota_label(), '30');
  await act(async () => inputProps(m.assistant_page_quota_label()).onEndEditing());
  await until(() => expect(host.textContent).toContain(m.assistant_settings_quota_invalid()));
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([]);
});

it('sair com texto não gravado grava pela fila, depois da gravação anterior', async () => {
  await mount(); await opened();
  let release!: () => void;
  const first = new Promise<void>((resolve) => { release = resolve; });
  routes['PUT casa.test/api/assistant/settings'] = async (init) => {
    const body = JSON.parse(String(init?.body));
    if (body.instructions === 'A') await first;
    states['casa.test'].settings = { ...states['casa.test'].settings, ...body };
    return json(states['casa.test'].settings);
  };
  await type(m.assistant_page_how_label(), 'A');
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ instructions: 'A' }]), 3000);
  await type(m.assistant_page_how_label(), 'AB');
  await act(async () => root.unmount());
  root = createRoot(host);
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ instructions: 'A' }]);
  await act(async () => release());
  await until(() => expect(states['casa.test'].settings.instructions).toBe('AB'));
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ instructions: 'A' }, { instructions: 'AB' }]);
});

it('Rodar agora fica rodando até o evento ao vivo dizer que acabou, sem reler o estado', async () => {
  routes['POST casa.test/api/assistant/run'] = () => new Response(null, { status: 204 });
  await mount(); await opened();
  const reads = sent('casa.test', '/api/assistant', 'GET').length;
  const overviews = sent('casa.test', '/api/assistant/overview', 'GET').length;
  await act(async () => find(m.assistant_run_now())!.click());
  await until(() => expect(find(m.assistant_page_running())).toBeTruthy());
  await until(() => expect(sent('casa.test', '/api/assistant/run', 'POST')).toHaveLength(1));
  expect(find(m.assistant_page_running())).toBeTruthy();
  await act(async () => applyAssistantEvent('casa', JSON.stringify({ messages_changed: true, open_cards: 0, running: false })));
  await until(() => expect(find(m.assistant_run_now())).toBeTruthy());
  await until(() => expect(sent('casa.test', '/api/assistant/overview', 'GET').length).toBe(overviews + 1));
  expect(sent('casa.test', '/api/assistant', 'GET')).toHaveLength(reads);
});

it.each(['ok', 'error'] as const)('a visão geral da máquina anterior que chega depois (%s) não aparece sob a nova', async (late) => {
  let releaseCasa!: () => void;
  const casaHeld = new Promise<void>((resolve) => { releaseCasa = resolve; });
  let casaRead!: () => void;
  const casaConsumed = new Promise<void>((resolve) => { casaRead = resolve; });
  routes['GET casa.test/api/assistant/overview'] = async () => {
    await casaHeld;
    const res = late === 'ok' ? json(overview) : json({ detail: { code: 'casa_caiu', msg: 'x' } }, 500);
    // O sinal de que a página já leu a resposta atrasada.
    for (const read of ['json', 'text'] as const) {
      const original = res[read].bind(res);
      Object.assign(res, { [read]: async () => { try { return await original(); } finally { casaRead(); } } });
    }
    return res;
  };
  routes['GET note.test/api/assistant/overview'] = () => json({ days: overview.days,
    activity: [{ ...overview.activity[0], round: 'r2', integrations_read: [], sessions_read: 2 }] });
  const noteLine = `${m.assistant_page_act_quiet()} · ${m.assistant_page_act_read({ what: m.assistant_page_sessions({ count: 2 }) })}`;
  await mount(); await opened();
  // A dona passa a ser o Notebook com a leitura da Casa ainda no ar.
  states['casa.test'].settings = { ...states['casa.test'].settings, enabled: false, enabled_at: null };
  states['note.test'].settings = { ...states['note.test'].settings, enabled: true, beta: true, enabled_at: at };
  await act(async () => { useServers.setState({ servers: [casa, note], activeId: 'casa' }); });
  await until(() => expect(host.textContent).toContain(noteLine));
  await act(async () => {
    releaseCasa();
    await casaConsumed;
    // Esvazia a fila de microtarefas: a continuação da leitura roda antes da conferência.
    for (let i = 0; i < 20; i += 1) await Promise.resolve();
  });
  expect(host.textContent).toContain(noteLine);
  expect(host.textContent).not.toContain(m.assistant_page_sessions({ count: 6 }));
  expect(host.textContent).not.toContain('casa_caiu');
});

it('máquina anterior à API 48 (sem `instructions`) recebe a configuração inteira com a mudança por cima', async () => {
  const { instructions: _i, excluded_integrations: _e, ...old } = states['casa.test'].settings;
  // A máquina antiga ainda tem o teto em dólar, e o PUT dela sem ele voltaria ao padrão.
  states['casa.test'].settings = { ...old, budget_usd: 1.5 } as Settings;
  await mount(); await opened();
  await act(async () => find(m.assistant_page_remove_time({ time: '14:00' }))!.click());
  const full = { enabled: true, times: ['08:00'], weekdays: [1, 2, 3, 4, 5], model: 'sonnet', budget_usd: 1.5 };
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([full]));

  await act(async () => find(m.assistant_page_master())!.click());
  await until(() => expect(checked(m.assistant_page_master())).toBe('false'));
  expect(sent('casa.test', '/api/assistant/settings', 'PUT').at(-1)).toEqual({ ...full, enabled: false });
});

it('o que ele acompanha: interruptores, horas e a lista do que ignorar gravam só o campo mudado', async () => {
  states['casa.test'].settings = { ...baseSettings(), watch_waiting: true, watch_promised: true, watch_hangar: true, pending_after_hours: 4,
    ignored: ['#alertas'] };
  await mount(); await opened();
  await until(() => expect(host.textContent).toContain(m.assistant_watch_title()));
  expect(checked(m.assistant_watch_promised())).toBe('true');
  await act(async () => find(m.assistant_watch_promised())!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ watch_promised: false }]));
  expect(checked(m.assistant_watch_promised())).toBe('false');

  expect(host.querySelector('[data-action="4"]')?.getAttribute('data-state')).toBe('on');
  await act(async () => host.querySelector<HTMLButtonElement>('[data-action="8"]')!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT').at(-1)).toEqual({ pending_after_hours: 8 }));
  expect(host.querySelector('[data-action="8"]')?.getAttribute('data-state')).toBe('on');

  await type(m.assistant_watch_ignore_placeholder(), '  @bot alerta ');
  await act(async () => find(m.assistant_watch_ignore_add())!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT').at(-1)).toEqual({ ignored: ['#alertas', '@bot alerta'] }));
  // Repetido, sem olhar maiúsculas, não grava de novo.
  const puts = sent('casa.test', '/api/assistant/settings', 'PUT').length;
  await type(m.assistant_watch_ignore_placeholder(), '#ALERTAS');
  await act(async () => find(m.assistant_watch_ignore_add())!.click());
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toHaveLength(puts);
  await act(async () => find(m.assistant_watch_ignore_remove({ name: '#alertas' }))!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT').at(-1)).toEqual({ ignored: ['@bot alerta'] }));
});

it('o que ficaram de entregar só tem interruptor quando o servidor manda o campo', async () => {
  const watch = { ...baseSettings(), watch_waiting: true, watch_promised: true, watch_hangar: true, pending_after_hours: 4, ignored: [] };
  states['casa.test'].settings = watch;
  await mount(); await opened();
  await until(() => expect(host.textContent).toContain(m.assistant_watch_promised()));
  expect(host.textContent).not.toContain(m.assistant_watch_owed());
  await act(async () => root.unmount());
  host = document.createElement('div'); root = createRoot(host);
  states['casa.test'].settings = { ...watch, watch_owed: true };
  await mount(); await opened();
  await until(() => expect(checked(m.assistant_watch_owed())).toBe('true'));
  await act(async () => find(m.assistant_watch_owed())!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ watch_owed: false }]));
});

it('servidor sem o que ele acompanha não mostra a seção; a gravação que falha volta o interruptor', async () => {
  await mount(); await opened();
  expect(host.textContent).not.toContain(m.assistant_watch_title());
  await act(async () => root.unmount());
  host = document.createElement('div'); root = createRoot(host);
  states['casa.test'].settings = { ...baseSettings(), watch_waiting: true, watch_promised: true, watch_hangar: true, pending_after_hours: 4, ignored: [] };
  failPut('casa.test');
  await mount(); await opened();
  await act(async () => find(m.assistant_watch_hangar())!.click());
  await until(() => expect(checked(m.assistant_watch_hangar())).toBe('true'));
  await until(() => expect(host.textContent).toContain(m.assistant_page_save_failed({ error: 'servidor caiu' })));
});

const slackChannels = (complete = true) => json({ integration: 'slack', complete, channels: [
  { id: 'C1', name: 'geral', is_private: false, num_members: 40 }, { id: 'C2', name: 'n3', is_private: true, num_members: 6 }] });

it('dois toques seguidos: um envio por vez, relendo a máquina antes, e o segundo sai com a lista da tela', async () => {
  states['casa.test'].settings = { ...baseSettings(), watched_channels: [] };
  routes['GET casa.test/api/assistant/slack/channels'] = () => slackChannels();
  let release!: () => void;
  const held = new Promise<void>((r) => { release = r; });
  let puts = 0;
  routes['PUT casa.test/api/assistant/settings'] = async (init) => {
    puts += 1;
    if (puts === 1) await held;
    states['casa.test'].settings = { ...states['casa.test'].settings, ...JSON.parse(String(init?.body)) };
    return json(states['casa.test'].settings);
  };
  await mount(); await opened();
  const n3 = m.assistant_channels_label({ name: 'n3' });
  const geral = m.assistant_channels_label({ name: 'geral' });
  await until(() => expect(find(n3)).toBeTruthy());
  await act(async () => find(geral)!.click());
  await act(async () => find(n3)!.click());
  expect([checked(geral), checked(n3)]).toEqual(['true', 'true']);
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toHaveLength(1);
  await act(async () => release());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toHaveLength(2));
  const geralC = { id: 'C1', name: 'geral', integration: 'slack' };
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([
    { watched_channels: [geralC] }, { watched_channels: [geralC, { id: 'C2', name: 'n3', integration: 'slack' }] }]);
  // Cada PUT dos canais vem depois de reler a máquina.
  const puts_ = order.flatMap((key, i) => (key === 'PUT casa.test/api/assistant/settings' ? [order[i - 1]] : []));
  expect(puts_).toEqual(['GET casa.test/api/assistant', 'GET casa.test/api/assistant']);
  await until(() => expect([checked(geral), checked(n3)]).toEqual(['true', 'true']));
});

it('gravação dos canais recusada volta a tela à última resposta da máquina e avisa', async () => {
  states['casa.test'].settings = { ...baseSettings(), watched_channels: [] };
  routes['GET casa.test/api/assistant/slack/channels'] = () => slackChannels();
  failPut('casa.test');
  await mount(); await opened();
  const geral = m.assistant_channels_label({ name: 'geral' });
  await until(() => expect(find(geral)).toBeTruthy());
  await act(async () => find(geral)!.click());
  await until(() => expect(checked(geral)).toBe('false'));
  expect(host.textContent).toContain(m.assistant_page_save_failed({ error: '' }).trim());
});

it('o que outro aparelho mudou nos canais não se desfaz com o toque desta tela', async () => {
  states['casa.test'].settings = { ...baseSettings(), watched_channels: [{ id: 'C9', name: 'antigo' }] };
  routes['GET casa.test/api/assistant/slack/channels'] = () => slackChannels();
  await mount(); await opened();
  const geral = m.assistant_channels_label({ name: 'geral' });
  await until(() => expect(find(geral)).toBeTruthy());
  // Outro aparelho tirou o antigo e marcou o n3 depois desta tela ler.
  states['casa.test'].settings = { ...states['casa.test'].settings, watched_channels: [{ id: 'C2', name: 'n3' }] };
  await act(async () => find(geral)!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toHaveLength(1));
  expect(sent('casa.test', '/api/assistant/settings', 'PUT')[0]).toEqual({ watched_channels: [{ id: 'C2', name: 'n3' }, { id: 'C1', name: 'geral', integration: 'slack' }] });
  await until(() => expect(checked(m.assistant_channels_label({ name: 'n3' }))).toBe('true'));
});

it('o canal marcado que a lista não trouxe continua à vista, e a lista cortada avisa', async () => {
  states['casa.test'].settings = { ...baseSettings(), watched_channels: [{ id: 'C9', name: 'antigo' }] };
  routes['GET casa.test/api/assistant/slack/channels'] = () => slackChannels(false);
  await mount(); await opened();
  await until(() => expect(find(m.assistant_channels_label({ name: 'antigo' }))).toBeTruthy());
  expect(checked(m.assistant_channels_label({ name: 'antigo' }))).toBe('true');
  expect(host.textContent).toContain(m.assistant_channels_not_listed());
  expect(host.textContent).toContain(m.assistant_channels_partial());
});

it('sem Slack ligado o cartão pede para conectar, 404 sem o código é erro com Tentar de novo, e servidor antigo nem mostra o cartão', async () => {
  states['casa.test'].settings = { ...baseSettings(), watched_channels: [] };
  routes['GET casa.test/api/assistant/slack/channels'] = () => json({ detail: { code: 'assistant_slack_missing', msg: 'x' } }, 404);
  await mount(); await opened();
  await until(() => expect(host.textContent).toContain(m.assistant_channels_missing()));
  await act(async () => root.unmount());
  root = createRoot(host);
  routes['GET casa.test/api/assistant/slack/channels'] = () => json({ detail: 'Not Found' }, 404);
  await mount(); await opened();
  await until(() => expect(find(m.assistant_retry())).toBeTruthy());
  expect(host.textContent).not.toContain(m.assistant_channels_missing());
  await act(async () => root.unmount());
  root = createRoot(host);
  states['casa.test'].settings = baseSettings();
  await mount(); await opened();
  expect(host.textContent).not.toContain(m.assistant_channels_title());
});

it('seletor de esforço grava o nível escolhido, limpa com Padrão e some em servidor antigo', async () => {
  states['casa.test'].settings = { ...baseSettings(), effort: null };
  await mount(); await opened();
  expect(host.textContent).toContain(m.assistant_page_effort_title());
  await act(async () => find(m.assistant_page_effort_high())!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ effort: 'high' }]));
  await act(async () => find(m.assistant_page_effort_default())!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ effort: 'high' }, { effort: null }]));

  await act(async () => root.unmount());
  root = createRoot(host);
  states['casa.test'].settings = baseSettings();
  await mount(); await opened();
  expect(host.textContent).not.toContain(m.assistant_page_effort_title());
});

it('duas falhas consecutivas no esforço restauram o último valor confirmado', async () => {
  states['casa.test'].settings = { ...baseSettings(), effort: null };
  await mount(); await opened();
  failPut('casa.test');
  await act(async () => {
    find(m.assistant_page_effort_high())!.click();
    find(m.assistant_page_effort_low())!.click();
  });
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toEqual([{ effort: 'high' }, { effort: 'low' }]));
  await until(() => expect(host.querySelector('[role="alert"]')?.textContent).toBe(m.assistant_page_save_failed({ error: 'servidor caiu' })));
  // Se voltou ao confirmado (null) em vez de ficar preso em 'high', tocar em Alto dispara uma nova gravação.
  await act(async () => find(m.assistant_page_effort_high())!.click());
  await until(() => expect(sent('casa.test', '/api/assistant/settings', 'PUT')).toHaveLength(3));
});
