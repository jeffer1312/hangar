// @vitest-environment happy-dom
import React, { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { AppState, type AppStateStatus } from 'react-native';
import { afterEach, beforeEach, expect, it, onTestFinished, vi } from 'vitest';
import { configureLocale, localeAtual, mergeReports, PERIODO_RENOVACAO, zeroUso, type ComboRow, type CostReport, type CostsWeekAccount, type CostsWeekSpent, type Renovacao, type Server, type UsoFiltros } from '@hangar/core';
const net = vi.hoisted(() => ({ costs: vi.fn(), usage: vi.fn(), week: vi.fn(), push: vi.fn(), back: vi.fn(), navigate: vi.fn(), screen: vi.fn(), canGoBack: false, focused: true }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), fetchCostsForServer: net.costs, fetchUsoForServer: net.usage, fetchCostsWeekForServer: net.week }));
vi.mock('react-native-unistyles', async (original) => {
  const module = await original<typeof import('react-native-unistyles')>();
  return { ...module, useUnistyles: () => { const value = module.useUnistyles(); return { ...value, theme: new Proxy(value.theme, {}) }; } };
});
const router = { push: net.push, back: net.back, navigate: net.navigate, canGoBack: () => net.canGoBack };
vi.mock('expo-router', () => ({
  useRouter: () => router,
  useIsFocused: () => net.focused,
  Stack: { Screen: ({ options }: { options: { title: string; headerLeft?: () => ReactNode; headerRight?: () => ReactNode } }) => {
    net.screen(options);
    return React.createElement(React.Fragment, null, options.headerLeft?.(), options.headerRight?.());
  } },
}));
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true, useHeaderHeight: () => 72 }));
vi.mock('expo-router/unstable-native-tabs', () => {
  const Trigger = Object.assign(({ name, children }: { name: string; children: ReactNode }) => React.createElement('div', { 'data-tab': name }, children), {
    Label: ({ children }: { children: ReactNode }) => React.createElement('span', null, children),
    Icon: () => null,
    // Como no aparelho: com texto dentro, o `hidden` não esconde o selo.
    Badge: ({ children }: { hidden?: boolean; children: ReactNode }) => React.createElement('span', { 'data-badge': true }, children),
  });
  return { NativeTabs: Object.assign(({ children }: { children: ReactNode }) => React.createElement('nav', null, children), { Trigger }) };
});
vi.mock('expo-blur', () => ({ BlurView: ({ children }: { children: ReactNode }) => children }));
vi.mock('expo-glass-effect', () => ({ GlassView: ({ children }: { children: ReactNode }) => children, isLiquidGlassAvailable: () => false }));
vi.mock('expo-secure-store', () => ({ getItemAsync: vi.fn(async () => null), setItemAsync: vi.fn(async () => {}), deleteItemAsync: vi.fn(async () => {}) }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ open, onDismiss, children }: { open: boolean; onDismiss?: () => void; children: ReactNode }) => {
  // Como no aparelho: fechar é um pedido, e o aviso de que a folha saiu vem depois.
  React.useEffect(() => { if (!open) onDismiss?.(); }, [open]);
  return React.createElement('section', { 'data-sheet-mounted': true }, open ? React.createElement('aside', null, children) : null);
} }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('react-native', async (original) => {
  const module = await original<typeof import('react-native')>();
  return { ...module,
    // O toque longo vira o menu de contexto do DOM: é o gesto que o teste consegue disparar.
    Pressable: ({ onPress, onLongPress, ...props }: React.ComponentProps<typeof module.Pressable>) => React.createElement(module.Pressable, { ...props, onPress: () => onPress?.({ nativeEvent: { locationX: 0 } } as never), onContextMenu: onLongPress ? () => onLongPress({} as never) : undefined } as never),
    // Puxar para atualizar vira um botão dentro da rolagem.
    RefreshControl: ({ onRefresh }: { onRefresh?: () => void }) => React.createElement('button', { 'aria-label': 'refresh-control', onClick: onRefresh }),
    ScrollView: ({ refreshControl, ref: _ref, children, ...props }: { refreshControl?: ReactNode; ref?: unknown; children?: ReactNode }) => React.createElement(module.ScrollView, props as never, refreshControl, children),
    TextInput: ({ value, onChangeText, accessibilityLabel }: { value: string; onChangeText: (text: string) => void; accessibilityLabel: string }) => React.createElement('input', { value, 'aria-label': accessibilityLabel, onInput: (event: React.FormEvent<HTMLInputElement>) => onChangeText(event.currentTarget.value) }),
  };
});
vi.mock('react-native-svg', () => {
  const tag = (name: string) => ({ children, ...props }: Record<string, unknown>) => React.createElement(name, props, children as ReactNode);
  return { default: tag('svg'), Rect: tag('rect'), Line: tag('line'), Polyline: tag('polyline'), Polygon: tag('polygon'), Path: tag('path'), Circle: tag('circle'), Text: tag('text'), Defs: tag('defs'), ClipPath: tag('clipPath'), G: tag('g'), LinearGradient: tag('linearGradient'), Stop: tag('stop') };
});
import StatsScreen from '../../../app/stats';
import { useServers } from '../../stores/servers';
import { useUsagePreferences } from './ReportUI';
import { CostsLayout } from './CostsLayout';
import { CostsProvider } from './CostsModel';
import { CostsSummaryTab } from './CostsSummaryTab';
import { CostsWeekTab } from './CostsWeekTab';
import { CostsSpendTab } from './CostsSpendTab';
import { CostsWhoTab } from './CostsWhoTab';
import { CostsCompareTab } from './CostsCompareTab';
import { dayAndHour, dayMonth } from './WeekLimit';
import * as m from '@hangar/core/src/paraglide/messages';
import { getLocale, overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const a: Server = { id: 'a', label: 'Machine A', baseUrl: 'https://a.test', token: 'token' };
const b: Server = { ...a, id: 'b', label: 'Machine B' };
const combo: ComboRow = { dia: '2026-10-01', provider: 'provider-one', source: 'claude', project: '/project-one', model: 'missing', subagente: false, sessions: 1, session_ids: ['one'], input: 100, output: 20, cache_write: 10, cache_read: 50, cost: 0, cost_input: 0, cost_output: 0, cost_cache_write: 0, cost_cache_read: 0 };
const costs = (period: string): Partial<CostReport> => {
  const full = mergeReports([{ id: a.id, report: { applied: { period }, totals: { key: 'totals', ...combo }, combos: [combo], by_model: [{ key: combo.model, ...combo }], by_provider: [{ key: combo.provider, ...combo }], by_project: [{ key: combo.project, ...combo }], by_day: [{ key: combo.dia, ...combo }], sessoes: [{ ...combo, session_id: 'one', inicio: combo.dia, fim: combo.dia, subagentes: 0, custo_regravado: 0 }] } }], period).report;
  return full;
};
const skill = { ...zeroUso('plugin:heavy'), plugin: 'plugin', chamadas: 4, ctx_tokens_est: 20, ocupados_eq_tokens_est: 800, input: 10, output: 2, cost: 0.1, sessions: 2 };
const usage = (period: string, filters: UsoFiltros) => ({ ...filters, applied: { period }, totals: skill, by_skill: [skill], by_plugin: [{ ...skill, key: 'plugin' }], by_conta: [{ ...zeroUso('account'), label: 'account' }], by_projeto: [zeroUso('/project-one')], by_modelo: [zeroUso('known')], by_agente: [{ ...skill, key: 'reviewer', input: 200, output: 40, cost: 2 }], by_tool: [{ ...skill, key: 'Read' }, { ...skill, key: 'Agent', chamadas: 100 }], by_contexto: [{ ...skill, key: 'instructions' }], by_area: [{ ...skill, key: 'front' }], by_day: filters.foco ? [{ ...skill, key: '2026-10-02' }] : [{ ...skill, key: '2026-10-01' }] });
const spentOf = (fresh: number, cost: number): CostsWeekSpent => ({ input: fresh, output: 0, cache_write: 0, cache_read: 0, cost_input: cost, cost_output: 0, cost_cache_write: 0, cost_cache_read: 0 });
const WEEK_SECS = 7 * 86_400;
const limitAccount = (id: string, label: string, provedor: string, weeks?: [pct: number | null, fresh: number, cost: number][]): CostsWeekAccount => ({ id, label, provedor, pct: 10, inicio_ts: 2_000_000, reset_ts: 2_000_000 + WEEK_SECS, lido_ts: null, uso: spentOf(0, 0),
  limite: weeks?.map(([pct, fresh, cost], k) => ({ inicio_ts: 2_000_000 - k * WEEK_SECS, ate_ts: 2_100_000 - k * WEEK_SECS, bateu_ts: null, pct, uso: spentOf(fresh, cost) })) });
const weekNow = new Date('2026-12-04T22:00:00Z').getTime() / 1000;
const felizardo: CostsWeekAccount = { id: 'one', label: 'Felizardo', provedor: 'claude', pct: 70, inicio_ts: weekNow - 2.5 * 86400, reset_ts: weekNow + 4.5 * 86400, lido_ts: weekNow,
  uso: { input: 30e3, output: 12.9e6, cache_write: 123.7e6, cache_read: 3.1e9, cost_input: 0.2, cost_output: 264, cost_cache_write: 921, cost_cache_read: 655 } };
const fakeWeekClock = () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  onTestFinished(() => { vi.useRealTimers(); });
  vi.setSystemTime(new Date('2026-12-04T22:00:00Z'));
};
let root: Root;
let node: HTMLDivElement;
const render = (...tabs: React.ComponentType[]) => act(async () => root.render(React.createElement(CostsProvider, null, ...tabs.map((Tab, index) => React.createElement('section', { key: index }, React.createElement(Tab))))));
const click = async (label: string) => {
  const find = () => [...node.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === label || b.getAttribute('aria-label')?.startsWith(`${label}: `) || b.textContent === label || /^\d{4}-\d{2}-\d{2}$/.test(label) && b.textContent?.startsWith(`${label}: `));
  // Os nomes das dimensões também rotulam os seletores dos gráficos: abre o filtro antes de procurar.
  const filterLabel = [m.custos_dim_provedor(), m.custos_dim_fonte(), m.custos_dim_projeto(), m.custos_dim_modelo(), m.custos_dim_maquina(), m.custos_servidores_relatorio(), m.custos_limpar_filtros(), m.custos_so_subagente(), m.custos_so_conversa()].some((value) => value === label);
  const filtersOpen = () => node.querySelector(`button[aria-label="${m.custos_servidores_relatorio()}"]`);
  if (!node.querySelector('aside')) {
    if (filterLabel && !filtersOpen()) await click(m.custos_filtros());
    else if (!find() && /^\d{4}-\d{2}-\d{2}$/.test(label)) await click(m.custos_dia());
  }
  const button = find();
  expect(button, label).toBeTruthy();
  await act(async () => button!.click());
};
const choosePeriod = async (label: string) => { await click(m.custos_periodo()); await click(label); };
const refresh = () => click('refresh-control');
const tap = async (name: string) => {
  const row = node.querySelector<HTMLButtonElement>(`button[aria-label^="${name}. "]`);
  expect(row, name).toBeTruthy();
  await act(async () => row!.click());
};
const longPress = async (name: string) => {
  const row = node.querySelector(`button[aria-label^="${name}. "]`);
  expect(row, name).toBeTruthy();
  await act(async () => { row!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true })); });
};
const span = (text: string) => [...node.querySelectorAll('span')].find((item) => item.textContent === text);
const panel = (title: string) => [...node.querySelectorAll('span[role="header"]')].find((item) => item.textContent === title)?.parentElement;
// O rótulo do herói fica numa linha própria; o cartão inteiro é o avô dele.
const hero = (label = m.custos_custo_periodo()) => span(label)?.parentElement?.parentElement;
const tile = (label: string) => node.querySelector(`button[aria-label^="${label}. "]`)?.getAttribute('aria-label');
const plain = (element: Element | null | undefined) => element?.textContent?.replace(/\s/g, ' ');
const previousLocale = localeAtual();
const previousMessageLocale = getLocale();
beforeEach(() => {
  configureLocale({ getLocale: () => 'pt' });
  overwriteGetLocale(() => 'pt');
  vi.clearAllMocks(); net.focused = true; net.canGoBack = false;
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve(costs(period)));
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve(usage(period, filters)));
  net.week.mockResolvedValue({ contas: [], maquinas: [], usd_brl: null });
  useServers.setState({ servers: [a, b, { ...a, id: 'guest', invite: true }, { ...a, id: 'disabled', disabled: true }] });
  useUsagePreferences.setState({ period: '30d', off: [] });
  node = document.createElement('div'); root = createRoot(node);
});
afterEach(async () => { await act(async () => root.unmount()); configureLocale({ getLocale: () => previousLocale }); overwriteGetLocale(() => previousMessageLocale); });

it.each([false, true])('custos mostram as cinco abas e o cabeçalho leva às estatísticas e à metodologia; voltar só sem histórico: %s', async (canGoBack) => {
  net.canGoBack = canGoBack;
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), usd_brl: 5, sem_tarifa: ['known'] }));
  await act(async () => root.render(React.createElement(CostsLayout)));
  for (const label of [m.custos_menu_resumo(), m.mobile_costs_tab_week(), m.mobile_costs_tab_spend(), m.mobile_costs_tab_who(), m.custos_menu_comparar()]) expect(node.textContent, label).toContain(label);
  expect(net.screen).toHaveBeenLastCalledWith(expect.objectContaining({ headerShown: true, headerTransparent: true }));
  const initial = net.screen.mock.calls.at(-1)![0];
  await act(async () => root.render(React.createElement(CostsLayout)));
  expect(net.screen.mock.calls.at(-1)![0]).toBe(initial);
  if (canGoBack) {
    expect(initial.headerLeft).toBeUndefined();
    expect(node.querySelector(`button[aria-label="${m.comum_voltar()}"]`)).toBeNull();
  } else {
    await click(m.comum_voltar());
    expect(net.back).toHaveBeenCalledTimes(1);
  }
  await click(m.uso_painel_titulo());
  expect(net.push).toHaveBeenCalledWith('/stats');
  expect(node.textContent).not.toContain(m.custos_aviso_estimativa());
  await click(m.custos_como_calculamos());
  for (const label of [m.custos_aviso_estimativa(), m.custos_usd_brl({ taxa: '5' }), m.custos_preco_tabela(), m.custos_fontes(), m.custos_tarifas(), m.custos_modelos_sem_tarifa(), m.custos_equivalente_cobrado()]) expect(node.textContent, label).toContain(label);
});

it('selo da aba Semana conta as contas acima de 90% e some sem nenhuma', async () => {
  net.week.mockResolvedValue({ contas: [{ ...limitAccount('hot', 'Hot', 'claude'), pct: 95 }, { ...limitAccount('cold', 'Cold', 'claude'), pct: 20 }], maquinas: [{ id: 'a', estado: 'ok' }], usd_brl: null });
  await act(async () => root.render(React.createElement(CostsLayout)));
  expect(node.querySelector('[data-tab="semana"] [data-badge]')?.textContent).toBe('1');
  await act(async () => root.unmount());
  net.week.mockResolvedValue({ contas: [], maquinas: [], usd_brl: null });
  root = createRoot(node);
  await act(async () => root.render(React.createElement(CostsLayout)));
  expect(node.querySelector('[data-badge]')).toBeNull();
});

it('resumo identifica sessões, subagentes, média, comparação, máquinas e reuso diário', async () => {
  useUsagePreferences.setState({ off: ['b'] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), anterior: { ...combo, key: 'previous', cost: 2 }, combos: [{ ...combo, cost: 3, custo_sem_cache: 6 }, { ...combo, subagente: true, session_ids: ['child'], cost: 1, custo_sem_cache: 2 }] }));
  await render(CostsSummaryTab);
  const top = hero()!;
  expect(top.textContent).toContain(`1 ${m.sessao_singular()}`);
  expect(top.textContent).toContain(`1 ${m.custos_subagente()}`);
  expect(top.textContent).toContain(`US$ 0,13 ${m.custos_por_dia()}`);
  expect(top.textContent).toContain(m.custos_veio_subagente({ pct: '25%' }));
  expect(top.textContent).toContain(m.custos_delta_vs({ n: '100', rot: m.custos_periodo_30d() }));
  expect(top.textContent).toContain(m.custos_somando_maquinas({ n: 1, m: 2 }));
  expect(tile(m.custos_cache_na_entrada())).toContain(m.custos_cada_gravado_lido({ x: '5' }));
  expect(tile(m.custos_economia_cache())).toContain(m.custos_abaixo_preco_cheio({ n: '50' }));
  await click('2026-10-01');
  expect(node.querySelector('aside')?.textContent).toContain(`1 ${m.sessao_singular()} · 1 ${m.custos_subagente()}`);
  expect(node.querySelector('aside')?.textContent).toContain(m.custos_dia_reuso({ pct: '31,3%' }));
});

it('cartões do resumo abrem a explicação e o valor exato no toque', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [{ ...combo, input: 1_234_567 }] }));
  await render(CostsSummaryTab);
  const label = tile(m.custos_tokens_processados())!;
  expect(node.textContent).not.toContain('1.234.647');
  await click(label);
  expect(node.textContent).toContain('1.234.647');
});

it('grupos do OpenCode grátis mostram zero e "grátis" mesmo com uso pago no período; sem preço continua traço', async () => {
  useServers.setState({ servers: [a] });
  const free = { ...combo, source: 'opencode', provider: 'opencode', project: '/gift', model: 'gift', cost: 0 };
  const tokens = free.input + free.output + free.cache_write + free.cache_read;
  const paid = { ...combo, model: 'known', cost: 2 };
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), sessoes: [], combos: [{ ...free, free_tokens: tokens }, paid] }));
  await render(CostsWhoTab);
  expect(node.textContent).toContain(m.custos_gratis());
  expect(node.textContent).not.toContain(m.custos_sem_tarifa());
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), sessoes: [], combos: [free, paid] }));
  await refresh();
  expect(node.textContent).toContain(m.custos_sem_tarifa());
});

it('resumo grátis e estimativa hipotética ausente não se confundem com economia zero', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [{ ...combo, model: 'free-model:free' }], sem_tarifa: ['free-model:free'] }));
  await render(CostsSummaryTab);
  expect(hero()!.textContent).toContain('US$ 0,00');
  expect(hero()!.textContent).toContain(m.custos_modelo_gratis_nada());
  expect(node.textContent).not.toContain(m.custos_estimativa_incompleta({ n: 1 }));
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [{ ...combo, cost: 2 }] }));
  await refresh();
  expect(tile(m.custos_economia_cache())?.startsWith(`${m.custos_economia_cache()}. —`)).toBe(true);
  expect(tile(m.custos_economia_cache())).not.toContain('US$ 0,00');
});

it('recorte vazio usa ausência e aviso de tarifa considera só a seleção', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), sem_tarifa: ['missing'], combos: [{ ...combo, model: 'known', source: 'claude', cost: 4 }, { ...combo, model: 'missing', source: 'codex', cost: 0 }] }));
  await render(CostsSummaryTab);
  await click(m.custos_dim_fonte()); await click(`${m.custos_dim_fonte()}: claude`); await click(m.native_close());
  expect(node.textContent).not.toContain(m.custos_estimativa_incompleta({ n: 1 }));
  await click(m.custos_so_subagente());
  expect(hero()!.textContent).toContain(m.custos_recorte_vazio());
  expect(hero()!.textContent).not.toContain('US$ 0,00');
});

it('período novo remove escolhas indisponíveis sem apagar as que ainda existem', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [{ ...combo, source: 'claude', project: period === '30d' ? '/old-project' : '/new-project', cost: 4 }] }));
  await render(CostsSummaryTab);
  await click(m.custos_dim_projeto()); await click(`${m.custos_dim_projeto()}: /old-project`); await click(m.native_close());
  await click(m.custos_dim_fonte()); await click(`${m.custos_dim_fonte()}: claude`); await click(m.native_close());
  await choosePeriod(m.custos_periodo_7d());
  expect(node.textContent).not.toContain('/old-project');
  expect(node.textContent).toContain(`${m.custos_dim_fonte()}: claude`);
  await click(m.custos_dim_projeto());
  expect(node.querySelector('aside')?.textContent).toContain('/new-project');
});

it('falha parcial ao atualizar conserva o projeto exclusivo da máquina ausente', async () => {
  let offline = false;
  net.costs.mockImplementation((server: Server, period: string) => server.id === b.id && offline ? Promise.reject(new Error('offline')) : Promise.resolve({ ...costs(period), combos: [{ ...combo, project: server.id === b.id ? '/wanted' : '/other', cost: 4 }] }));
  await render(CostsSummaryTab);
  await click(m.custos_dim_projeto()); await click(`${m.custos_dim_projeto()}: /wanted`); await click(m.native_close());
  offline = true;
  await refresh();
  expect(node.textContent).toContain(`${m.custos_dim_projeto()}: /wanted`);
  expect(node.textContent).toContain(`Machine B: ${m.native_network_error()}`);
  expect(hero()!.textContent).not.toContain('US$ 4,00');
});

it('atualização preserva filtros cruzados enquanto outra máquina ainda entrega os detalhes', async () => {
  await render(CostsSummaryTab);
  await click(m.custos_dim_provedor()); await click(`${m.custos_dim_provedor()}: provider-one`); await click(m.native_close());
  await click(m.custos_dim_projeto()); await click(`${m.custos_dim_projeto()}: /project-one`); await click(m.native_close());
  let finish!: (report: Partial<CostReport>) => void;
  net.costs.mockImplementation((server: Server, period: string) => server.id === 'a' ? Promise.resolve({ applied: { period }, totals: { ...combo, key: 'totals', sessions: 0, input: 0, output: 0, cache_write: 0, cache_read: 0 }, combos: [] }) : new Promise((resolve) => { finish = resolve; }));
  await refresh();
  expect(node.textContent).toContain(`${m.custos_dim_projeto()}: /project-one`);
  await act(async () => finish(costs('30d')));
  expect(node.textContent).toContain(`${m.custos_dim_projeto()}: /project-one`);
});

it('opções dos filtros mostram só o item e preservam contexto acessível e chave do filtro', async () => {
  await render(CostsSummaryTab);
  await click(m.custos_servidores_relatorio());
  const server = node.querySelector<HTMLButtonElement>(`aside button[aria-label="${m.custos_servidores_relatorio()}: Machine B"]`)!;
  expect(server.textContent).toBe('Machine B');
  await act(async () => server.click());
  expect(useUsagePreferences.getState().off).toEqual(['b']);
  await click(m.native_close());
  await click(m.custos_dim_projeto());
  const project = node.querySelector<HTMLButtonElement>(`aside button[aria-label="${m.custos_dim_projeto()}: /project-one"]`)!;
  expect(project.textContent).toBe('/project-one');
  await act(async () => project.click());
  expect(net.usage).toHaveBeenLastCalledWith(a, '30d', { projeto: ['/project-one'], modelo: [] }, false);
});

it('resumo começa compacto com filtros recolhidos e intervalo inteiro no gráfico', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: Array.from({ length: 90 }, (_, index) => ({ ...combo, dia: new Date(Date.UTC(2026, 7, 1 + index)).toISOString().slice(0, 10) })) }));
  await render(CostsSummaryTab);
  expect(node.querySelector(`button[aria-label="${m.custos_dim_projeto()}"]`)).toBeNull();
  await click(m.custos_filtros());
  expect(node.querySelector(`button[aria-label="${m.custos_dim_projeto()}"]`)).toBeTruthy();
  await click(m.custos_filtros());
  expect(node.querySelector(`button[aria-label="${m.custos_dim_projeto()}"]`)).toBeNull();
  const chart = node.querySelector(`[aria-label="${m.custos_grafico_diario({ metrica: m.ctx_tokens() })}"]`)!;
  expect(Number(chart.querySelector('svg')?.getAttribute('width'))).toBeLessThanOrEqual(264);
  expect(chart.querySelectorAll('rect')).toHaveLength(270);
});

it.each(['pt', 'en'] as const)('diário usa colunas empilhadas tocáveis, legenda e custo por fonte em %s', async (locale) => {
  configureLocale({ getLocale: () => locale }); overwriteGetLocale(() => locale);
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [{ ...combo, cost: 4, cost_input: 1, cost_output: 2, cost_cache_write: 0.8, cost_cache_read: 0.2 }, { ...combo, dia: '2026-10-03', source: 'codex', cost: 6, cost_input: 2, cost_output: 3, cost_cache_write: 0.8, cost_cache_read: 0.2 }] }));
  await render(CostsSummaryTab);
  const chart = () => node.querySelector(`[aria-label="${m.custos_grafico_diario({ metrica: m.ctx_tokens() })}"]`)!;
  const layer = (name: string) => node.querySelector(`button[role="checkbox"][aria-label="${name}"]`)?.getAttribute('aria-checked');
  expect(node.textContent).toContain(m.mobile_costs_daily_hint());
  expect([layer(m.custos_output_total()), layer(m.custos_tipo_cache_lido())]).toEqual(['true', 'false']);
  expect(chart().querySelectorAll('rect')).toHaveLength(6);
  const dayButton = () => chart().querySelector('button[aria-label^="2026-10-01:"]')!;
  expect(dayButton().getAttribute('aria-label')).toContain('130');
  await click(m.custos_tipo_cache_lido());
  expect(chart().querySelectorAll('rect')).toHaveLength(8);
  expect(dayButton().getAttribute('aria-label')).toContain('180');
  await click('2026-10-02');
  expect(node.querySelector('aside')?.textContent).toContain(m.custos_tipo_cache_lido());
  await click(m.native_close());
  await click(m.custos_estimativa_api());
  expect([layer('codex'), layer(m.custos_output_total())]).toEqual(['true', undefined]);
  const costChart = node.querySelector(`[aria-label="${m.custos_grafico_diario({ metrica: m.custos_estimativa_api() })}"]`)!;
  expect(costChart.querySelectorAll('rect')).toHaveLength(2);
  await click(m.custos_dia());
  expect(node.querySelector('aside')?.textContent).toContain('2026-10-03:');
  expect(node.querySelector('aside')?.textContent).toContain('codex');
  await click(m.native_close());
  await click('codex');
  expect(costChart.querySelectorAll('rect')).toHaveLength(1);
});

it('diário legado estima por tipo e não desenha custo desconhecido como zero', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [] }));
  await render(CostsSummaryTab);
  await click(m.custos_estimativa_api());
  expect(node.textContent).toContain(m.custos_recorte_parcial());
  expect(node.querySelector(`button[role="checkbox"][aria-label="${m.custos_output_total()}"]`)).toBeTruthy();
  const chart = node.querySelector(`[aria-label="${m.custos_grafico_diario({ metrica: m.custos_estimativa_api() })}"]`)!;
  expect(chart.querySelectorAll('rect')).toHaveLength(0);
  expect(chart.querySelector('button')?.getAttribute('aria-label')).toContain('—');
});

it.each([
  ['pt', '311,8 Mi', 'US$ 2,7 mil', 'R$ 13,7 mil'],
  ['en', '311.8 M', 'US$ 2.7K', 'R$ 13.7K'],
] as const)('gráfico compacta eixo e datas sem perder moeda ou valores exatos em %s', async (locale, tokenAxis, usdAxis, brlAxis) => {
  configureLocale({ getLocale: () => locale }); overwriteGetLocale(() => locale);
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), usd_brl: 5, combos: ['2026-10-01', '2026-10-02', '2026-10-03'].map((dia) => ({ ...combo, dia, input: 311_768_499, output: 0, cache_write: 0, cache_read: 0, cost: 2_730.88 })) }));
  await render(CostsSummaryTab);
  const chart = (metric: string) => node.querySelector(`[aria-label="${m.custos_grafico_diario({ metrica: metric })}"]`)!;
  const axis = (metric: string) => chart(metric).firstElementChild!.firstElementChild as HTMLElement;
  const text = (element: Element) => element.textContent!.replace(/ /g, ' ');
  expect(text(axis(m.ctx_tokens()).firstElementChild!)).toBe(tokenAxis);
  expect(axis(m.ctx_tokens()).style.flexShrink).toBe('0');
  const scroll = axis(m.ctx_tokens()).nextElementSibling as HTMLElement;
  expect(Number.parseFloat(scroll.style.minWidth)).toBe(0); expect(scroll.style.flexShrink).toBe('1');
  expect(chart(m.ctx_tokens()).textContent).toContain('01/10'); expect(chart(m.ctx_tokens()).textContent).toContain('03/10');
  await click(m.custos_dia());
  const last = [...node.querySelectorAll<HTMLButtonElement>('aside button')].find((button) => button.textContent?.startsWith('2026-10-03:'))!;
  expect(last.getAttribute('aria-label')).toContain(locale === 'pt' ? '311.768.499' : '311,768,499');
  await act(async () => last.click());
  expect(node.querySelector('aside')?.textContent).toContain('2026-10-03');
  expect(node.querySelector('aside')?.textContent).toContain(locale === 'pt' ? '311.768.499' : '311,768,499');
  await click(m.native_close());
  await click(m.custos_estimativa_api());
  expect(text(axis(m.custos_estimativa_api()).firstElementChild!)).toBe(usdAxis);
  expect(chart(m.custos_estimativa_api()).querySelector('button')!.getAttribute('aria-label')).toContain(locale === 'pt' ? 'US$ 2.730,88' : 'US$ 2,730.88');
  await click('R$');
  expect(text(axis(m.custos_estimativa_api()).firstElementChild!)).toBe(brlAxis);
  expect(chart(m.custos_estimativa_api()).querySelector('button')!.getAttribute('aria-label')).toMatch(locale === 'pt' ? /R\$\s13\.654,40/ : /R\$13,654\.40/);
});

it.each([
  ['pt', 'R$ 13,7 mil', 'R$ 13.654,40'],
  ['en', 'R$ 13.7K', 'R$13,654.40'],
] as const)('eixo BRL compacto funciona sem compactação de moeda do Hermes em %s', async (locale, compact, detailed) => {
  const original = Number.prototype.toLocaleString;
  const formatter = vi.spyOn(Number.prototype, 'toLocaleString').mockImplementation(function (this: number, locales, options) {
    return original.call(this, locales, options?.style === 'currency' && options.notation === 'compact' ? { ...options, notation: 'standard' } : options);
  });
  try {
    configureLocale({ getLocale: () => locale }); overwriteGetLocale(() => locale);
    useServers.setState({ servers: [a] });
    net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), usd_brl: 5, combos: [{ ...combo, cost: 2_730.88 }] }));
    await render(CostsSummaryTab);
    await click(m.custos_estimativa_api()); await click('R$');
    const chart = node.querySelector(`[aria-label="${m.custos_grafico_diario({ metrica: m.custos_estimativa_api() })}"]`)!;
    const axis = chart.firstElementChild!.firstElementChild!;
    expect(axis.firstElementChild!.textContent?.replace(/ /g, ' ')).toBe(compact);
    expect(axis.lastElementChild!.textContent?.replace(/ /g, ' ')).toBe('R$ 0');
    const day = chart.querySelector<HTMLButtonElement>('button[aria-label^="2026-10-01:"]')!;
    expect(day.getAttribute('aria-label')?.replace(/ /g, ' ')).toContain(detailed);
    await act(async () => day.click());
    expect(node.querySelector('aside')?.textContent?.replace(/ /g, ' ')).toContain(detailed);
  } finally {
    formatter.mockRestore();
  }
});

it.each([
  ['pt', 0, 'US$ 0,00', 'R$ 0,00'],
  ['pt', 91.9602, 'US$ 91,96', 'R$ 459,80'],
  ['pt', 1_234_567.8912, 'US$ 1.234.567,89', 'R$ 6.172.839,46'],
  ['en', 0, 'US$ 0.00', 'R$0.00'],
  ['en', 91.9602, 'US$ 91.96', 'R$459.80'],
  ['en', 1_234_567.8912, 'US$ 1,234,567.89', 'R$6,172,839.46'],
] as const)('moedas do resumo mantêm duas casas em %s para %s', async (locale, value, usd, brl) => {
  configureLocale({ getLocale: () => locale });
  overwriteGetLocale(() => locale);
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), usd_brl: 5, combos: [{ ...combo, input: value === 0 ? 0 : 100, output: 0, cache_write: 0, cache_read: 0, cost: value, cost_input: value }] }));
  await render(CostsSummaryTab);
  expect.soft(plain(hero())).toContain(usd);
  await click('R$');
  expect.soft(plain(hero())).toContain(brl);
});

it('detalhe do dia usa participação em dólares e preserva rótulo e valores grandes', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [{ ...combo, cost: 10, cost_input: 2, cost_output: 6, cost_cache_write: 1, cost_cache_read: 1 }, { ...combo, dia: '2026-10-02', input: 786_211_945, cost: 2_730.88, cost_input: 2_730.88 }] }));
  await render(CostsSummaryTab);
  await click('2026-10-01');
  const day = node.querySelector('aside')!;
  for (const [label, detail, width] of [
    [m.custos_input_sem_cache(), '100 · US$ 2,00', '20%'],
    [m.custos_output_total(), '20 · US$ 6,00', '60%'],
    [m.custos_tipo_cache_escrito(), '10 · US$ 1,00', '10%'],
    [m.custos_tipo_cache_lido(), '50 · US$ 1,00', '10%'],
  ]) {
    const bar = day.querySelector(`[aria-label^="${label}:"]`)!;
    expect(bar.getAttribute('aria-label')).toBe(`${label}: ${detail} · ${m.custos_col_pct_conta()}: ${width}`);
    expect((bar.firstElementChild!.lastElementChild!.firstElementChild as HTMLElement).style.width).toBe(width);
  }
  await click(m.native_close());
  await click('2026-10-02');
  const big = node.querySelector(`aside [aria-label^="${m.custos_input_sem_cache()}: 786,2 Mi"]`)!;
  expect(big.getAttribute('aria-label')).toContain(`${m.custos_input_sem_cache()}: 786,2 Mi · US$ 2.730,88`);
  const label = [...big.querySelectorAll('span')].find((item) => item.textContent === m.custos_input_sem_cache())!;
  const detail = [...big.querySelectorAll('span')].find((item) => item.textContent?.startsWith('786,2 Mi · US$ 2.730,88'))!;
  expect(label.parentElement).toBe(detail.parentElement);
  expect(detail.parentElement!.style.flexDirection).not.toBe('row');
});

it('dia sem movimento entre dois dias abre detalhe com zero explícito', async () => {
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [combo, { ...combo, dia: '2026-10-03' }] }));
  await render(CostsSummaryTab);
  await click('2026-10-02');
  const detail = node.querySelector('aside');
  expect(detail?.textContent?.replace(/\s/g, '')).toContain('0(0)·US$0,00');
  expect(detail?.textContent).toContain(m.custos_tipo_cache_lido());
});

it.each([
  ['pt', 'Sem resposta do servidor.'],
  ['en', 'The server did not respond.'],
] as const)('custos distinguem carregamento, sucesso incremental, parcial, falha total e período vazio em %s', async (locale, networkError) => {
  configureLocale({ getLocale: () => locale });
  overwriteGetLocale(() => locale);
  const notebook = { ...b, label: 'notebook-lhais' };
  useServers.setState({ servers: [a, notebook] });
  const canceled = 'fetch failed: Fetch request has been canceled';
  let finishA!: (report: Partial<CostReport>) => void;
  let failB!: (error: Error) => void;
  net.costs.mockImplementation((server: Server) => server.id === 'a' ? new Promise((resolve) => { finishA = resolve; }) : new Promise((_resolve, reject) => { failB = reject; }));
  await render(CostsSummaryTab);
  expect(node.textContent).toContain(m.custos_carregando_maquinas({ n: 2 }));
  expect(node.textContent).not.toContain(m.custos_custo_periodo());
  await act(async () => finishA(costs('30d')));
  expect(node.textContent).toContain(m.custos_custo_periodo());
  expect(node.textContent).toContain(m.custos_carregando_maquinas({ n: 1 }));
  await act(async () => failB(new Error(canceled)));
  expect(node.textContent).toContain(`notebook-lhais: ${networkError}`);
  expect(node.textContent).not.toMatch(/fetch failed|Fetch request has been canceled/);
  expect(node.textContent).toContain(m.custos_total_parcial());
  expect(node.textContent).toContain(m.custos_custo_periodo());
  net.costs.mockRejectedValue(new Error(canceled));
  await refresh();
  expect(net.costs).toHaveBeenLastCalledWith(notebook, '30d', true, false);
  expect(node.textContent).toContain(`Machine A: ${networkError}`);
  expect(node.textContent).toContain(`notebook-lhais: ${networkError}`);
  expect(node.textContent).not.toMatch(/fetch failed|Fetch request has been canceled/);
  expect(node.textContent).toContain(m.home_usage_load_failed());
  expect(node.textContent).not.toContain(m.custos_total_parcial());
  expect(node.textContent).not.toContain(m.custos_custo_periodo());
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve(mergeReports([{ id: a.id, report: { applied: { period } } }], period).report));
  await refresh();
  expect(node.textContent).toContain(m.custos_sem_dados_periodo());
  expect(node.textContent).toContain(m.custos_custo_periodo());
  expect(node.textContent).not.toContain(networkError);
  expect(node.textContent).not.toContain(m.home_usage_load_failed());
});

it('escolha de máquinas e período é compartilhada com as estatísticas, sem consultas em tela sem foco', async () => {
  await render(CostsSummaryTab);
  await click(m.custos_servidores_relatorio());
  await click(`${m.custos_servidores_relatorio()}: Machine B`);
  await click(m.native_close());
  await choosePeriod(m.custos_periodo_7d());
  await act(async () => root.render(React.createElement(StatsScreen)));
  expect(net.usage).toHaveBeenLastCalledWith(a, '7d', {}, false);
  net.usage.mockClear(); net.focused = false;
  await act(async () => root.render(React.createElement(StatsScreen)));
  expect(net.usage).not.toHaveBeenCalled();
});

it('limite semanal diz quais contas ficaram fora, na máquina ativa e na outra, e soma o resto', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  net.week.mockResolvedValue({ usd_brl: 5, contas: [felizardo],
    contas_fora: [{ id: 'codex:/x', label: 'Codex X', provedor: 'codex', motivo: 'login_ilegivel' }],
    maquinas: [{ id: 'a', estado: 'ok', local: true }, { id: 'b', estado: 'falhou', contas_fora: ['Pessoal', 'Trabalho'] }] });
  await render(CostsWeekTab);
  expect(node.textContent).toContain(m.custos_limite_contas_fora({ contas: 'Codex X' }));
  expect(node.textContent).toContain(m.custos_limite_fora({ maquinas: `b (${m.custos_limite_estado_contas({ contas: 'Pessoal, Trabalho' })})` }));
  expect(node.textContent).toContain('Felizardo');
});

it('limite semanal mostra cada conta e o detalhe aberto diz quanto sobra, quando acaba e para onde foi o uso', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  net.week.mockResolvedValue({ usd_brl: 5, maquinas: [{ id: 'a', estado: 'ok', local: true }, { id: 'b', estado: 'ok' }, { id: 'c', estado: 'fora' }], contas: [felizardo] });
  await render(CostsWeekTab);
  const text = () => node.textContent!.replace(/\s/g, ' ');
  expect(text()).toContain(m.custos_semana_sem_servidor());
  expect(text()).toContain(m.custos_limite_fora({ maquinas: `c (${m.custos_limite_estado_fora()})` }));
  expect(text()).not.toContain(m.custos_limite_conta({ conta: 'Felizardo' }));
  await click('Felizardo');
  expect(text()).toContain(m.custos_limite_conta({ conta: 'Felizardo' }));
  expect(text()).toContain(m.custos_limite_maquinas({ n: 2 }));
  expect(text()).toContain(m.custos_limite_acaba());
  expect(text()).toContain('123,7 milhões de tokens');
  expect(text()).toContain(m.custos_limite_grafico_poucos());
  expect(text()).toContain('US$ 1.840');
  expect(text()).not.toContain('176,7 milhões');
  await click(m.custos_limite_detalhe_tokens());
  expect(text()).toContain('176,7 milhões');
});

it('cartão do limite no resumo leva à aba Semana', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  net.week.mockResolvedValue({ usd_brl: null, maquinas: [{ id: 'a', estado: 'ok' }], contas: [felizardo] });
  await render(CostsSummaryTab);
  const card = node.querySelector<HTMLButtonElement>(`button[aria-label^="${m.custos_menu_limite()}, Felizardo: 70%. "]`);
  expect(card).toBeTruthy();
  await act(async () => card!.click());
  expect(net.navigate).toHaveBeenCalledWith('/costs/semana');
});

it('ver desde a renovação abre o resumo nesse período e o selo da conta volta aos 7 dias', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  net.week.mockResolvedValue({ usd_brl: null, maquinas: [{ id: 'a', estado: 'ok' }], contas: [felizardo] });
  net.costs.mockImplementation((_server: Server, period: string, _force: boolean, _summary: boolean, renewal?: Renovacao) => Promise.resolve({ ...costs(period), applied: { period, ...renewal } }));
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros, _force: boolean, renewal?: Renovacao) => Promise.resolve({ ...usage(period, filters), applied: { period, ...renewal } }));
  await render(CostsWeekTab, CostsSummaryTab);
  expect(span(m.custos_gasto_renovacao())).toBeUndefined();
  await click('Felizardo');
  await click(m.custos_limite_ver_desde());
  expect(net.navigate).toHaveBeenCalledWith('/costs');
  expect(net.costs).toHaveBeenLastCalledWith(a, PERIODO_RENOVACAO, expect.any(Boolean), false, { inicio: felizardo.inicio_ts, identidade: 'one' });
  expect(hero(m.custos_gasto_renovacao())).toBeTruthy();
  expect(node.querySelector(`button[aria-label="${m.custos_periodo()}: ${m.custos_periodo_renovacao()}"]`)).toBeTruthy();
  const chip = node.querySelector<HTMLButtonElement>('button[aria-label^="Felizardo, "]');
  expect(chip?.getAttribute('aria-label')).toContain(m.custos_renovacao_voltar());
  await act(async () => chip!.click());
  expect(useUsagePreferences.getState().period).toBe('7d');
  expect(span(m.custos_gasto_renovacao())).toBeUndefined();
  expect(hero()).toBeTruthy();
});

it('período oferece "desde a renovação" de cada conta e abre o recorte dela', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  net.week.mockResolvedValue({ usd_brl: null, maquinas: [{ id: 'a', estado: 'ok' }], contas: [felizardo, { ...felizardo, id: 'two', label: 'Conta B' }] });
  net.costs.mockImplementation((_server: Server, period: string, _force: boolean, _summary: boolean, renewal?: Renovacao) => Promise.resolve({ ...costs(period), applied: { period, ...renewal } }));
  await render(CostsSummaryTab);
  await click(m.custos_periodo());
  expect(node.querySelector(`aside button[aria-label="${m.custos_periodo_renovacao()}, Felizardo"]`)).toBeTruthy();
  await click(`${m.custos_periodo_renovacao()}, Conta B`);
  expect(net.costs).toHaveBeenLastCalledWith(a, PERIODO_RENOVACAO, expect.any(Boolean), false, { inicio: felizardo.inicio_ts, identidade: 'two' });
  expect(node.querySelector('button[aria-label^="Conta B, "]')).toBeTruthy();
  await choosePeriod(m.custos_periodo_7d());
  expect(hero()).toBeTruthy();
});

it('desde a renovação, cada dia diz quanto do limite gastou, e um filtro esconde a % da conta inteira', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  const history = Array.from({ length: 10 }, (_, i): [number, number] => [felizardo.inicio_ts + i * 6 * 3600, i * 7]);
  net.week.mockResolvedValue({ usd_brl: null, maquinas: [{ id: 'a', estado: 'ok' }], contas: [{ ...felizardo, history }] });
  net.costs.mockImplementation((_server: Server, period: string, _force: boolean, _summary: boolean, renewal?: Renovacao) =>
    Promise.resolve({ ...costs(period), combos: [{ ...combo, dia: '2026-12-03' }], applied: { period, ...renewal } }));
  await render(CostsSummaryTab);
  expect(node.textContent).not.toContain(m.mobile_costs_day_limit_hint());
  await click(m.custos_periodo());
  await click(`${m.custos_periodo_renovacao()}, Felizardo`);
  expect(node.textContent).toContain(m.mobile_costs_day_limit_hint());
  await click('2026-12-03');
  expect(node.querySelector('aside')?.textContent).toContain(m.custos_dia_limite_semana({ pct: '28' }));
  await click(m.native_close());
  await click(m.custos_dim_projeto());
  await click(`${m.custos_dim_projeto()}: /project-one`);
  expect(node.textContent).not.toContain(m.mobile_costs_day_limit_hint());
});

it('filtros trocam de lista dentro da mesma folha e voltam às linhas', async () => {
  await render(CostsSummaryTab);
  await click(m.custos_dim_projeto());
  expect(node.querySelectorAll('aside')).toHaveLength(1);
  await click(`${m.custos_dim_projeto()}: /project-one`);
  await click(m.comum_voltar());
  const row = node.querySelector(`aside button[aria-label="${m.custos_dim_projeto()}"]`);
  expect(row?.getAttribute('aria-valuetext')).toBe('/project-one');
  await click(m.custos_limpar_filtros());
  expect(node.querySelector(`aside button[aria-label="${m.custos_dim_projeto()}"]`)?.getAttribute('aria-valuetext')).toBe(m.custos_todos());
});

const weekStart = (k: number) => felizardo.inicio_ts - k * WEEK_SECS;
const compared = (weeks: [pct: number | null, fresh: number, cost: number][]): CostsWeekAccount => ({ ...felizardo, comparar: { atual: { ...spentOf(150e6, 90), sessions: 12, subagents: 34 },
  semanas: weeks.map(([pct, fresh, cost], k) => ({ inicio_ts: weekStart(k + 1), ate_ts: weekStart(k + 1) + 2.5 * 86400, pct, uso: { ...spentOf(fresh, cost), sessions: 5, subagents: 6 },
    ...(pct === null ? {} : { history: [[weekStart(k + 1) + 86400, pct / 2], [weekStart(k + 1) + 2.5 * 86400, pct]] as [number, number][] }) })) } });

it('semana sem a % guardada abre em barras de tokens com os dois números, e a barra tocada vira a comparada', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  net.week.mockResolvedValue({ usd_brl: null, maquinas: [{ id: 'a', estado: 'ok' }], contas: [compared([[null, 50e6, 30], [null, 300e6, 180]])] });
  await render(CostsWeekTab);
  const card = () => panel(m.custos_semana_titulo())!.parentElement!;
  expect(card().textContent).toContain(m.mobile_costs_week_more({ n: '200', rotulo: m.custos_semana_frase_passada() }));
  expect(plain(card())).toContain(m.mobile_costs_week_now_then({ agora: '150,0 Mi', antes: '50,0 Mi' }));
  const measure = card().querySelector(`[aria-label^="${m.custos_semana_tokens_novos()}, "]`)?.getAttribute('aria-label')?.replace(/\s/g, ' ');
  expect(measure).toContain('150,0 Mi');
  expect(measure).toContain(' 50,0 Mi');
  await act(async () => card().querySelector<HTMLButtonElement>(`button[aria-label^="${m.custos_semana_ha({ n: 2 })}: "]`)!.click());
  expect(card().textContent).toContain(m.mobile_costs_week_less({ n: '50', rotulo: m.custos_semana_frase_ha({ n: 2 }) }));
  await click(m.custos_semana_unid_pct());
  expect(card().textContent).toContain(m.custos_semana_sem_pct_nota({ quando: dayMonth(felizardo.reset_ts) }));
});

it('semana com a % guardada abre nas duas linhas e diz quanto rendeu cada 1%', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  net.week.mockResolvedValue({ usd_brl: null, maquinas: [{ id: 'a', estado: 'ok' }], contas: [compared([[40, 100e6, 60]])] });
  await render(CostsWeekTab);
  const card = panel(m.custos_semana_titulo())!.parentElement!;
  expect(card.querySelector(`[role="image"][aria-label="${m.custos_semana_esta()}: 70%. ${m.custos_semana_passada()}: 40%"]`)).toBeTruthy();
  expect(card.querySelectorAll('polyline')).toHaveLength(2);
  expect(card.textContent).toContain(m.custos_semana_rendeu_titulo());
});

it('reset dado no meio da semana fica marcado na curva, na % somada e na linha da conta', async () => {
  fakeWeekClock();
  useServers.setState({ servers: [a] });
  const ts = felizardo.inicio_ts + 86400;
  net.week.mockResolvedValue({ usd_brl: null, maquinas: [{ id: 'a', estado: 'ok' }], contas: [{ ...compared([[40, 100e6, 60]]), pct: 3, history: [[ts - 3600, 99], [ts, 0]], resets: [[ts, 99, 0]] }] });
  await render(CostsWeekTab);
  const card = panel(m.custos_semana_titulo())!.parentElement!;
  expect(card.querySelector(`[role="image"][aria-label$="${m.custos_reset_em({ quando: dayAndHour(ts) })}"]`)).toBeTruthy();
  expect(card.querySelector(`[aria-label^="${m.custos_semana_unid_pct()}, "]`)?.getAttribute('aria-label')).toContain(m.custos_reset_soma({ antes: '99%', depois: '3%' }));
  const row = [...node.querySelectorAll<HTMLButtonElement>('button[aria-label]')].find((item) => item.getAttribute('aria-label')!.endsWith(m.custos_reset_em({ quando: dayMonth(ts) })))!;
  await act(async () => row.click());
  expect(node.querySelector(`[role="image"][aria-label*="${m.custos_reset_ate_ali({ pct: '99%' })}"]`)).toBeTruthy();
});

it('para onde vai o dólar e o cache conservam custos, percentuais e economia; áreas saem ordenadas', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [{ ...combo, cost: 10, cost_input: 2, cost_output: 6, cost_cache_write: 1, cost_cache_read: 1, custo_sem_cache: 20 }] }));
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_area: [{ ...skill, key: 'conversa', input: 2, output: 0 }, { ...skill, key: 'back', input: 6, output: 0 }, { ...skill, key: 'front', input: 2, output: 0 }] }));
  await render(CostsSpendTab);
  const dollar = panel(m.custos_para_onde_dolar())!;
  expect(dollar.querySelector(`[role="image"][aria-label="${m.custos_para_onde_dolar()}: US$ 10,00"]`)).toBeTruthy();
  for (const label of [`${m.custos_output_total()}: US$ 6,00, 60%`, `${m.custos_input_sem_cache()}: US$ 2,00, 20%`, `${m.custos_tipo_cache_escrito()}: US$ 1,00, 10%`, `${m.custos_tipo_cache_lido()}: US$ 1,00, 10%`]) {
    expect(dollar.querySelector(`[aria-label="${label}"]`), label).toBeTruthy();
  }
  const cache = panel(m.custos_o_que_cache())!;
  expect(cache.textContent).toContain('US$ 10,00');
  expect(cache.querySelector(`[aria-label="${m.mobile_costs_without_cache()}: US$ 20,00"]`)).toBeTruthy();
  expect(cache.querySelector(`[aria-label="${m.mobile_costs_with_cache()}: US$ 10,00"]`)).toBeTruthy();
  expect(span(m.custos_reuso_curto())?.parentElement?.textContent).toContain('31,3%');
  const areas = panel(m.uso_graf_areas())!;
  const areaLabels = [...areas.querySelectorAll('button[aria-label]')].map((row) => row.getAttribute('aria-label')!).filter((label) => /^(front|back|conversa)\. /.test(label));
  expect(areaLabels.map((label) => label.split('.')[0])).toEqual(['front', 'back', 'conversa']);
  expect(areaLabels[0]).toContain('20%');
});

it('custo por milhão divide pelos tokens processados e cache de uma hora pela escrita, como no desktop', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => {
    const priced = { ...combo, input: 100_000, output: 100_000, cache_write: 100_000, cache_read: 700_000, cache_write_1h: 50_000, regravado: 10_000, custo_regravado: 0.25, cost: 2, cost_input: 0.4, cost_output: 1, cost_cache_write: 0.5, cost_cache_read: 0.1 };
    return Promise.resolve({ ...costs(period), cache_detalhado: true, totals: { ...priced, key: 'totals' }, combos: [priced] });
  });
  await render(CostsSpendTab);
  const perMillion = [...node.querySelectorAll('span')].find((item) => item.textContent?.startsWith(`${m.custos_custo_por_milhao()}: `));
  expect(perMillion?.textContent?.replace(/\s/g, '')).toContain('US$2,00');
  expect(span(m.custos_cache_1h())?.parentElement?.textContent).toContain('50%');
  expect(span(m.custos_cache_perdido())?.parentElement?.textContent).toContain('US$ 0,25');
});

it('cache perdido medido sem tarifa mostra traço em vez de custo zero', async () => {
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), cache_detalhado: true, combos: [{ ...combo, regravado: 50, custo_regravado: 0 }] }));
  await render(CostsSpendTab);
  const line = span(m.custos_cache_perdido())?.parentElement;
  expect(line?.textContent).toContain('—');
  expect(line?.textContent).not.toContain('US$');
});

it('áreas mostram o ranking do período sem montar lista diária ou mais 171', async () => {
  useServers.setState({ servers: [a] });
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_area: [
    { ...zeroUso('back'), input: 153_583_509, cost: 91.96 },
    { ...zeroUso('front'), output: 43, cache_read: 7, cost: 2.5 },
  ], by_area_dia: Array.from({ length: 191 }, (_, index) => ({ ...zeroUso(`2026-09-17|daily-area-${index}`), input: 10, cost: 1 })) }));
  await render(CostsSpendTab);
  const areas = panel(m.uso_graf_areas())!;
  expect(areas.textContent).not.toContain('2026-09-17');
  expect(areas.textContent).not.toContain('daily-area-');
  expect(areas.querySelector(`button[aria-label="${m.uso_mostrar_mais({ n: 171 })}"]`)).toBeNull();
  expect(areas.querySelector('[aria-label^="front. US$ 2,50. 50 "]')).toBeTruthy();
  expect(areas.querySelector('[aria-label^="back. US$ 91,96. "]')).toBeTruthy();
});

it('áreas sem tarifa mantêm traço e anunciam os tokens além do nome', async () => {
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_area: [{ ...skill, key: 'front', cost: 0 }], by_area_dia: [{ ...skill, key: '2026-10-01|front', cost: 0 }] }));
  await render(CostsSpendTab);
  const areas = panel(m.uso_graf_areas())!;
  const area = areas.querySelector('[aria-label^="front."]');
  expect(area?.getAttribute('aria-label')?.startsWith(`front. —. 24 ${m.ctx_tokens()}`)).toBe(true);
  expect(areas.textContent).not.toContain('2026-10-01');
});

it('áreas preservam sucesso parcial e identificam a máquina que falhou', async () => {
  net.usage.mockImplementation((server: Server, period: string, filters: UsoFiltros) => server.id === 'b'
    ? Promise.reject(new Error('fetch failed: Fetch request has been canceled'))
    : Promise.resolve(usage(period, filters)));
  await render(CostsSpendTab);
  const areas = panel(m.uso_graf_areas())!;
  expect(areas.textContent).toContain(`Machine B: ${m.native_network_error()}`);
  expect(areas.textContent).not.toMatch(/fetch failed|Fetch request has been canceled/);
  expect(areas.textContent).toContain(m.custos_total_parcial());
  expect(areas.querySelector('button[aria-label^="front. "]')).toBeTruthy();
});

it('áreas respeitam a máquina do filtro sem consultar ou somar a outra máquina', async () => {
  await render(CostsSpendTab);
  await click(m.custos_dim_maquina()); await click(`${m.custos_dim_maquina()}: Machine A`); await click(m.native_close());
  let finish!: (report: ReturnType<typeof usage>) => void;
  net.usage.mockClear();
  net.usage.mockImplementation((server: Server, period: string, filters: UsoFiltros) => server.id === 'a' ? new Promise((resolve) => { finish = resolve; }) : Promise.resolve({ ...usage(period, filters), by_area: [{ ...skill, key: 'area-from-b' }] }));
  await refresh();
  expect(net.usage.mock.calls.map((call) => call[0].id)).toEqual(['a']);
  expect(node.textContent).toContain(m.custos_carregando_maquinas({ n: 1 }));
  await act(async () => finish({ ...usage('30d', {}), by_area: [{ ...skill, key: 'area-from-a' }] }));
  expect(node.textContent).toContain('area-from-a');
  expect(node.textContent).not.toContain('area-from-b');
});

it('projetos carregam doze e mais cinquenta por toque; toque longo tira da lista e o recolher volta a doze', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: Array.from({ length: 1_338 }, (_, index) => ({ ...combo, project: `/project-${String(index).padStart(4, '0')}`, cost: 2 })) }));
  await render(CostsWhoTab);
  const projects = panel(m.custos_por_projeto())!;
  const rows = () => [...projects.querySelectorAll('button[aria-label^="/project-"][aria-label*=". "]')];
  expect(rows()).toHaveLength(12);
  await click(m.custos_ver_projetos({ n: 1_338 }));
  expect(rows()).toHaveLength(62);
  await click(m.uso_mostrar_mais({ n: 50 }));
  expect(rows()).toHaveLength(112);
  await longPress('/project-0050');
  expect(rows().some((row) => row.getAttribute('aria-label')?.startsWith('/project-0050. '))).toBe(false);
  expect(projects.textContent).toContain(m.custos_fora_da_lista({ n: 1, valor: 'US$ 2,00' }));
  await click(m.custos_mostrar_todos());
  expect(rows().some((row) => row.getAttribute('aria-label')?.startsWith('/project-0050. '))).toBe(true);
  expect(rows()).toHaveLength(112);
  await click(m.custos_mostrar_menos());
  expect(rows()).toHaveLength(12);
  expect(projects.textContent).not.toContain('/project-0111');
});

it.each(['atualizar', 'segundo plano'] as const)('projetos não mostram dados velhos ao %s', async (transition) => {
  const listeners = new Set<(state: AppStateStatus) => void>();
  const appState = vi.spyOn(AppState, 'addEventListener').mockImplementation((_event, listener) => {
    listeners.add(listener);
    return { remove: () => { listeners.delete(listener); } };
  });
  try {
    useServers.setState({ servers: [a] });
    const rows = Array.from({ length: 120 }, (_, index) => ({ ...combo, project: `/project-${String(index).padStart(4, '0')}`, cost: 2 }));
    net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: rows }));
    await render(CostsWhoTab);
    expect(panel(m.custos_por_projeto())).toBeTruthy();
    let finish!: (report: Partial<CostReport>) => void;
    net.costs.mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    if (transition === 'atualizar') await refresh();
    else {
      await act(async () => listeners.forEach((listener) => listener('background')));
      expect(panel(m.custos_por_projeto())).toBeUndefined();
      expect(node.textContent).not.toContain('/project-0001');
      await act(async () => listeners.forEach((listener) => listener('active')));
    }
    expect(node.textContent).toContain(m.custos_carregando_maquinas({ n: 1 }));
    expect(panel(m.custos_por_projeto())).toBeUndefined();
    expect(node.textContent).not.toContain('/project-0001');
    await act(async () => finish({ ...costs('30d'), combos: rows.map((row) => ({ ...row, cost: 3 })) }));
    expect(panel(m.custos_por_projeto())!.querySelector('button[aria-label^="/project-0001. US$ 3,00"]')).toBeTruthy();
  } finally {
    appState.mockRestore();
  }
});

it('projetos não recalculam o relatório ao esconder, restaurar, expandir e recolher', async () => {
  useServers.setState({ servers: [a] });
  const rows = Array.from({ length: 120 }, (_, index) => ({ ...combo, project: `/project-${String(index).padStart(4, '0')}`, cost: 2 }));
  let comboReads = 0;
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), get combos() { comboReads++; return rows; } }));
  await render(CostsWhoTab);
  const projects = panel(m.custos_por_projeto())!;
  const visible = () => [...projects.querySelectorAll('button[aria-label^="/project-"][aria-label*=". "]')];
  const loadedReads = comboReads;
  expect(loadedReads).toBeGreaterThan(0);
  expect(visible()).toHaveLength(12);
  await longPress('/project-0000');
  expect(visible().some((row) => row.getAttribute('aria-label')?.startsWith('/project-0000. '))).toBe(false);
  expect(projects.textContent).toContain(m.custos_fora_da_lista({ n: 1, valor: 'US$ 2,00' }));
  await click(m.custos_mostrar_todos());
  expect(visible().some((row) => row.getAttribute('aria-label')?.startsWith('/project-0000. '))).toBe(true);
  await click(m.custos_ver_projetos({ n: 120 }));
  expect(visible()).toHaveLength(62);
  await click(m.uso_mostrar_mais({ n: 50 }));
  expect(visible()).toHaveLength(112);
  await click(m.custos_mostrar_menos());
  expect(visible()).toHaveLength(12);
  expect(comboReads).toBe(loadedReads);
});

it('projetos escondidos continuam fora da lista depois de atualizar', async () => {
  useServers.setState({ servers: [a] });
  const rows = Array.from({ length: 3 }, (_, index) => ({ ...combo, project: `/project-${index}`, cost: 3 - index }));
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: rows }));
  await render(CostsWhoTab);
  const row = panel(m.custos_por_projeto())!.querySelector('button[aria-label^="/project-0. "]');
  await act(async () => { row!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true })); });
  let finish!: (report: Partial<CostReport>) => void;
  net.costs.mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
  await refresh();
  expect(panel(m.custos_por_projeto())).toBeUndefined();
  await act(async () => finish({ ...costs('30d'), combos: rows }));
  const projects = panel(m.custos_por_projeto())!;
  expect(projects.querySelector('button[aria-label^="/project-0. "]')).toBeNull();
  expect(projects.querySelector('button[aria-label^="/project-1. "]')).toBeTruthy();
});

it('modelos com cache lido preservam asteriscos e mostram uma nota depois da lista', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: ['model-one', 'model-two'].map((model) => ({ ...combo, model, cache_write: 0, cache_read: 50, cost: 2 })) }));
  await render(CostsWhoTab);
  await click(m.custos_quem_modelos());
  const models = panel(m.custos_por_modelo())!;
  const notes = [...models.querySelectorAll('span')].filter((item) => item.textContent === m.custos_sem_cache_escrito_ajuda());
  expect(notes).toHaveLength(1);
  expect([...models.querySelectorAll('span')].filter((item) => item.textContent?.startsWith(`${m.custos_col_entrada()}: 150 / 100* · `))).toHaveLength(2);
  const second = models.querySelector('button[aria-label^="model-two. "]')!;
  expect(second.compareDocumentPosition(notes[0]) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(notes[0].parentElement).toBe(models);
});

it('listas de projetos, sessões e modelos conservam todos os campos', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period),
    combos: Array.from({ length: 14 }, (_, index) => ({ ...combo, project: `/project-${String(index).padStart(2, '0')}`, model: 'known', cost: 20 - index, cost_input: 2, cost_output: 3, cost_cache_write: 1, cost_cache_read: 1 })),
    rates: [{ model: 'known', provider: 'catalog', input: 1, output: 5, cache_write: 1.25, cache_read: 0.1, origin: 'snapshot', cache_estimado: true }], sem_tarifa: ['known'],
    sessoes: Array.from({ length: 31 }, (_, index) => ({ ...combo, model: 'known', session_id: `session-${index}`, project: `/session-${String(index).padStart(2, '0')}`, inicio: '2026-10-01', fim: '2026-10-02', cost: 40 - index, subagentes: 2, custo_regravado: 0.25 })),
  }));
  await render(CostsWhoTab);
  const projects = panel(m.custos_por_projeto())!;
  expect(projects.textContent).not.toContain('/project-12');
  await click(m.custos_ver_projetos({ n: 14 }));
  expect(projects.textContent).toContain('/project-13');
  await longPress('/project-13');
  expect(projects.textContent).toContain(m.custos_fora_da_lista({ n: 1, valor: 'US$ 7,00' }));
  await click(m.custos_mostrar_todos());
  expect(projects.textContent).not.toContain(m.custos_fora_da_lista({ n: 1, valor: 'US$ 7,00' }));
  await click(m.custos_quem_sessoes());
  const sessions = panel(m.custos_sessoes_caras())!;
  expect(sessions.textContent).toContain('/session-09');
  expect(sessions.textContent).not.toContain('/session-10');
  expect(sessions.textContent).not.toContain(m.custos_sessao_entrada({ tokens: '110' }));
  await tap('/session-00');
  expect(sessions.textContent).toContain(m.custos_sessao_entrada({ tokens: '110' }));
  expect(sessions.textContent).toContain(m.custos_sessao_saida({ tokens: '20' }));
  expect(sessions.textContent).toContain(m.custos_sessao_cache_perdido({ valor: 'US$ 0,25' }));
  expect(sessions.textContent).toContain(`${m.custos_subagentes()}: 2`);
  await click(m.custos_ver_sessoes({ n: 30 }));
  expect(sessions.textContent).toContain('/session-29');
  expect(sessions.textContent).not.toContain('/session-30');
  await click(m.custos_quem_modelos());
  const models = panel(m.custos_por_modelo())!;
  expect(models.textContent).toContain(`${m.custos_col_entrada()}: 2 mil / 1 mil`);
  expect(models.textContent).toContain(m.custos_preco_parcial());
  expect(models.textContent).not.toContain('snapshot');
  await click(m.custos_tarifas());
  for (const label of [m.custos_tarifa_in_out(), m.custos_origem(), m.custos_cache_estimado(), 'snapshot', `${m.custos_tipo_cache_escrito()}: US$ 1,25`, `${m.custos_tipo_cache_lido()}: US$ 0,10`]) expect(models.textContent, label).toContain(label);
});

it('modelo com tarifas diferentes entre provedores mantém aviso de preço parcial', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period),
    combos: [{ ...combo, model: 'shared-model', cost: 3 }], sem_tarifa: ['shared-model'],
    rates: [{ model: 'shared-model', provider: 'provider-one', input: 1, output: 5, cache_write: 1.25, cache_read: 0.1, origin: 'snapshot' }, { model: 'shared-model', provider: 'provider-two', input: 2, output: 10, cache_write: 2.5, cache_read: 0.2, origin: 'snapshot' }],
  }));
  await render(CostsWhoTab);
  await click(m.custos_quem_modelos());
  await click(m.custos_tarifas());
  const models = panel(m.custos_por_modelo())!;
  expect(models.querySelector('button[aria-label^="shared-model. US$ 3,00"]')).toBeTruthy();
  expect(models.textContent).toContain('provider-one'); expect(models.textContent).toContain('provider-two');
  expect(models.textContent).toContain(m.custos_preco_parcial());
});

it('máquinas mantêm o total do período mesmo após recortar projeto', async () => {
  net.costs.mockImplementation((server: Server, period: string) => Promise.resolve({ ...costs(period), totals: { ...combo, key: 'totals', cost: server.id === 'a' ? 10 : 20 }, combos: [{ ...combo, cost: 2 }, { ...combo, project: '/other', cost: 8 }] }));
  await render(CostsWhoTab);
  await click(m.custos_dim_projeto()); await click(`${m.custos_dim_projeto()}: /project-one`); await click(m.native_close());
  await click(m.custos_quem_maquinas());
  const machines = panel(m.custos_por_maquina())!;
  expect(machines.textContent).toContain(m.custos_onde_sessao());
  expect(machines.querySelector('button[aria-label^="Machine A. US$ 10,00"]')).toBeTruthy();
  expect(machines.querySelector('button[aria-label^="Machine B. US$ 20,00"]')).toBeTruthy();
});

it.each([true, false])('provedores usam nomes das contas e prefixo único sem perder chave no filtro, cruzado=%s', async (crossed) => {
  useServers.setState({ servers: [a] });
  const providers = [
    ['anthropic:11111111-1111-4111-8111-111111111111', 'Conta Azul', 'Claude Code · Conta Azul'],
    ['anthropic:22222222-2222-4222-8222-222222222222', 'Claude Code · Conta Verde', 'Claude Code · Conta Verde'],
    ['codex:33333333-3333-4333-8333-333333333333', 'Codex · Conta Ouro', 'Codex · Conta Ouro'],
    ['codex:44444444-4444-4444-8444-444444444444', 'Conta Prata', 'Codex · Conta Prata'],
    ['anthropic', 'Anthropic direto', 'Anthropic direto'],
  ];
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: crossed ? providers.map(([provider]) => ({ ...combo, provider, cost: 2 })) : [], by_provider: providers.map(([key, label]) => ({ ...combo, key, label, cost: 2 })) }));
  await render(CostsWhoTab);
  await click(m.custos_quem_provedor());
  const ranking = panel(m.custos_por_provedor())!;
  for (const [, , label] of providers) expect(ranking.querySelectorAll(`button[aria-label^="${label}. "]`), label).toHaveLength(1);
  expect(ranking.textContent).not.toContain('Claude Code · Claude Code ·');
  expect(ranking.textContent).not.toContain('Codex · Codex ·');
  expect(ranking.textContent).not.toContain('Claude Code · Anthropic direto');
  await click(m.custos_dim_provedor());
  const option = node.querySelector<HTMLButtonElement>(`aside button[aria-label="${m.custos_dim_provedor()}: Claude Code · Conta Azul"]`)!;
  expect(option.textContent).toBe('Claude Code · Conta Azul');
});

it.each([
  ['Conta Azul', 'claude · Claude Code · Conta Azul'],
  [undefined, 'claude · Claude Code · anthropic:11111111-1111-4111-8111-111111111111'],
] as const)('sessões caras usam conta legível quando disponível sem inventar rótulo: %s', async (label, expected) => {
  useServers.setState({ servers: [a] });
  const provider = 'anthropic:11111111-1111-4111-8111-111111111111';
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period),
    by_provider: [{ ...combo, key: provider, label }],
    sessoes: [{ ...combo, provider, session_id: 'one', inicio: combo.dia, fim: combo.dia, subagentes: 0, custo_regravado: 0 }],
  }));
  await render(CostsWhoTab);
  await click(m.custos_quem_sessoes());
  const sessions = panel(m.custos_sessoes_caras())!;
  expect(sessions.querySelector('button[aria-label^="/project-one. "]')?.getAttribute('aria-label')).toContain('missing · Machine A');
  await tap('/project-one');
  const line = [...sessions.querySelectorAll('span')].find((item) => item.textContent?.startsWith('claude · '))!;
  expect(line.textContent).toBe(expected);
  if (label) expect(line.textContent).not.toContain('11111111-1111-4111-8111-111111111111');
  else expect(line.textContent).not.toContain('Conta');
});

const entityCard = (name: string) => [...node.querySelectorAll('span')].find((item) => item.textContent === name && item.parentElement?.textContent?.includes(m.custos_por_dia()))?.parentElement;

it('comparação lado a lado desenha linhas e pontos diários ou semanais com métrica independente', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [
    { ...combo, cost: 3 }, { ...combo, provider: 'provider-two', dia: '2026-10-03', cost: 7 },
    { ...combo, dia: '2026-10-09', input: 200, cost: 5 }, { ...combo, provider: 'provider-two', project: '/other', cost: 99 },
  ] }));
  await render(CostsCompareTab);
  await click(m.custos_dim_provedor()); await click(`${m.custos_dim_provedor()}: provider-one`); await click(m.native_close());
  await click(m.custos_dim_projeto()); await click(`${m.custos_dim_projeto()}: /project-one`); await click(m.native_close());
  expect(node.textContent).toContain(m.custos_marque_duas());
  await click('provider-one'); await click('provider-two');
  expect(node.textContent).not.toContain(m.custos_marque_duas());
  const chart = (metric: string, mode: string) => node.querySelector(`[aria-label="${m.custos_grafico_comp_aria({ metrica: metric, modo: mode })}"]`)!;
  expect(chart(m.ctx_tokens(), m.custos_dia()).querySelectorAll('polyline')).toHaveLength(2);
  expect(chart(m.ctx_tokens(), m.custos_dia()).querySelectorAll('circle')).toHaveLength(18);
  await click(m.custos_estimativa_api());
  expect(chart(m.custos_estimativa_api(), m.custos_dia()).querySelectorAll('circle')).toHaveLength(18);
  expect(entityCard('provider-two')?.textContent).toContain('US$ 7,00');
  expect(entityCard('provider-two')?.textContent).not.toContain('US$ 106,00');
  await choosePeriod(m.custos_periodo_90d());
  expect(chart(m.custos_estimativa_api(), m.custos_semana()).querySelectorAll('circle')).toHaveLength(4);
  const weekly = chart(m.custos_estimativa_api(), m.custos_semana()).parentElement!;
  expect(weekly.textContent).toContain('28/09'); expect(weekly.textContent).toContain('05/10');
  expect(weekly.querySelector('button[aria-label^="2026-09-28:"]')).toBeTruthy();
  await act(async () => weekly.querySelector<HTMLButtonElement>(`button[aria-label="${m.custos_dia()}"]`)!.click());
  expect(node.querySelector('aside')?.textContent).toContain('2026-10-05:');
  await click(m.native_close());
  expect(node.textContent).toContain(m.custos_ponto_semana());
});

it('comparação mostra média diária de tokens inteira sem arredondar total ou custo', async () => {
  useServers.setState({ servers: [a] });
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: ['provider-one', 'provider-two'].map((provider) => ({ ...combo, provider, input: 320, output: 0, cache_write: 0, cache_read: 0, cost: 2.73 })) }));
  await render(CostsCompareTab);
  await click('provider-one'); await click('provider-two');
  const entity = entityCard('provider-one')!;
  expect(entity.textContent).toContain(`11 ${m.custos_por_dia()}`);
  expect([...entity.querySelectorAll('span')].some((item) => item.textContent === '320')).toBe(true);
  expect(entity.textContent).toContain('US$ 2,73');
  await click(m.custos_estimativa_api());
  expect(entityCard('provider-one')!.textContent).toContain(`US$ 0,09 ${m.custos_por_dia()}`);
});

it('comparação sem detalhamento conserva cartões sem inventar série', async () => {
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [], by_provider: [{ ...combo, key: 'provider-one' }, { ...combo, key: 'provider-two' }] }));
  await render(CostsCompareTab);
  await click('provider-one'); await click('provider-two');
  expect(node.textContent).toContain(m.custos_sem_detalhamento());
  expect(entityCard('provider-two')).toBeTruthy();
  expect(node.querySelector('polyline')).toBeNull(); expect(node.querySelector('circle')).toBeNull();
});

it.each([false, true])('comparação usa os trinta dias do período nas médias de tokens e dinheiro, legado=%s', async (legacy) => {
  useServers.setState({ servers: [a] });
  const rows = ['provider-one', 'provider-two'].map((provider) => ({ ...combo, provider, input: 300, output: 0, cache_write: 0, cache_read: 0, cost: 30 }));
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: legacy ? [] : rows, by_provider: rows.map((row) => ({ ...row, key: row.provider })) }));
  await render(CostsCompareTab);
  await click('provider-one'); await click('provider-two');
  expect(entityCard('provider-one')!.textContent).toContain(`10 ${m.custos_por_dia()}`);
  await click(m.custos_estimativa_api());
  expect(entityCard('provider-one')!.textContent).toContain(`US$ 1,00 ${m.custos_por_dia()}`);
  if (legacy) expect(node.textContent).toContain(m.custos_sem_detalhamento());
});

it('comparação pública ignora o provedor selecionado e conserva o projeto; áreas atualizam frescas', async () => {
  net.costs.mockImplementation((_server: Server, period: string) => Promise.resolve({ ...costs(period), combos: [{ ...combo, cost: 3 }, { ...combo, provider: 'provider-two', cost: 7 }, { ...combo, provider: 'provider-two', project: '/other', cost: 99 }] }));
  await render(CostsCompareTab);
  await click(m.custos_dim_provedor()); await click(`${m.custos_dim_provedor()}: provider-one`); await click(m.native_close());
  await click(m.custos_dim_projeto()); await click(`${m.custos_dim_projeto()}: /project-one`); await click(m.native_close());
  await click('provider-one'); await click('provider-two');
  expect(entityCard('provider-two')?.textContent?.replace(/\s/g, '')).toContain('US$14,00');
  await refresh();
  expect(net.usage).toHaveBeenLastCalledWith(b, '30d', { projeto: ['/project-one'], modelo: [] }, true);
});

const limitWeek = (contas: CostsWeekAccount[]) => net.week.mockResolvedValue({ contas, maquinas: [{ id: 'a', estado: 'ok' }], usd_brl: null });
const openLimit = async () => { await render(CostsCompareTab); await click(m.custos_contas_modo()); };

it('limite das contas aponta quem rendeu menos e, abaixo de 10% de diferença, diz que renderam parecido', async () => {
  useServers.setState({ servers: [a] });
  limitWeek([
    limitAccount('one', 'Conta A', 'claude', [[50, 100, 1], [40, 80, 1], [25, 100, 1]]),
    limitAccount('two', 'Conta B', 'claude', [[50, 50, 1], [40, 76, 1], [25, 50, 1]]),
  ]);
  await openLimit();
  expect(node.querySelector(`button[role="checkbox"][aria-label="Conta A"]`)?.getAttribute('aria-checked')).toBe('true');
  expect(node.querySelector(`button[role="checkbox"][aria-label="Conta B"]`)?.getAttribute('aria-checked')).toBe('true');
  expect(node.textContent).toContain(m.custos_contas_parecido({ pct: '5%' }));
  expect(node.textContent).toContain(m.custos_contas_sub());
  await click(m.custos_contas_semana_atual());
  expect(node.textContent).toContain(m.custos_contas_menos_agora({ nome: 'Conta B', pct: '50%' }));
  expect(node.textContent).not.toContain(m.custos_contas_parecido({ pct: '5%' }));
  await click(m.custos_contas_semana_ha({ n: 2 }));
  expect(node.textContent).toContain(m.custos_contas_menos({ nome: 'Conta B', pct: '50%' }));
});

it('limite das contas com provedores diferentes compara só em dólar e pede duas contas marcadas', async () => {
  useServers.setState({ servers: [a] });
  limitWeek([limitAccount('one', 'Conta A', 'claude', [[50, 100, 4]]), limitAccount('two', 'Conta C', 'codex', [[50, 1_000, 2]])]);
  await openLimit();
  const tokens = node.querySelector<HTMLButtonElement>(`[role="tablist"][aria-label="${m.custos_metrica_diaria()}"] button[aria-label="${m.ctx_tokens()}"]`);
  expect(tokens?.disabled).toBe(true);
  expect(node.textContent).toContain(m.custos_contas_sub_misto());
  expect(node.textContent).toContain('US$ 4,00');
  expect(node.textContent).toContain('US$ 2,00');
  expect(node.textContent).toContain(m.custos_contas_menos_agora({ nome: 'Conta C', pct: '50%' }));
  expect(node.textContent).not.toContain(m.custos_contas_marque());
  await click('Conta C');
  expect(node.textContent).toContain(m.custos_contas_marque());
  expect(node.textContent).not.toContain(m.custos_contas_sub_misto());
});

it('limite das contas em servidor antigo avisa que falta atualizar', async () => {
  useServers.setState({ servers: [a] });
  limitWeek([limitAccount('one', 'Conta A', 'claude'), limitAccount('two', 'Conta B', 'claude')]);
  await openLimit();
  expect(node.textContent).toContain(m.custos_contas_antigo());
  expect(node.querySelector('[role="checkbox"]')).toBeNull();
});
