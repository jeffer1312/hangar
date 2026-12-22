// @vitest-environment happy-dom
import React, { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureLocale, localeAtual, mergeReports, zeroUso, type ComboRow, type CostReport, type Server, type UsoFiltros } from '@hangar/core';
const net = vi.hoisted(() => ({ costs: vi.fn(), usage: vi.fn(), week: vi.fn(), push: vi.fn(), back: vi.fn(), screen: vi.fn(), canGoBack: false, focused: true }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), fetchCostsForServer: net.costs, fetchUsoForServer: net.usage, fetchCostsWeekForServer: net.week }));
vi.mock('react-native-unistyles', async (original) => {
  const module = await original<typeof import('react-native-unistyles')>();
  return { ...module, useUnistyles: () => { const value = module.useUnistyles(); return { ...value, theme: new Proxy(value.theme, {}) }; } };
});
const router = { push: net.push, back: net.back, canGoBack: () => net.canGoBack };
vi.mock('expo-router', () => ({
  useRouter: () => router,
  useIsFocused: () => net.focused,
  Stack: { Screen: ({ options }: { options: { title: string; headerLeft?: () => ReactNode; headerRight?: () => ReactNode } }) => {
    net.screen(options);
    return React.createElement(React.Fragment, null, options.headerLeft?.(), options.headerRight?.());
  } },
}));
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true, useHeaderHeight: () => 72 }));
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
    Pressable: ({ onPress, ...props }: React.ComponentProps<typeof module.Pressable>) => React.createElement(module.Pressable, { ...props, onPress: () => onPress?.({ nativeEvent: { locationX: 0 } } as never) }),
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
let root: Root;
let node: HTMLDivElement;
const click = async (label: string) => {
  const find = () => [...node.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === label || b.getAttribute('aria-label')?.startsWith(`${label}: `) || b.textContent === label || /^\d{4}-\d{2}-\d{2}$/.test(label) && b.textContent?.startsWith(`${label}: `));
  if (!find() && !node.querySelector('aside')) {
    if ([m.custos_dim_provedor(), m.custos_dim_fonte(), m.custos_dim_projeto(), m.custos_dim_modelo(), m.custos_dim_maquina(), m.custos_servidores_relatorio(), m.custos_limpar_filtros(), m.custos_so_subagente(), m.custos_so_conversa()].some((value) => value === label)) await click(m.custos_filtros());
    else if (/^\d{4}-\d{2}-\d{2}$/.test(label)) await click(m.custos_dia());
  }
  const button = find();
  expect(button, label).toBeTruthy();
  await act(async () => button!.click());
};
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

it('preserva opções do cabeçalho de estatísticas ao redesenhar relatório sem alteração', async () => {
  await act(async () => root.render(React.createElement(StatsScreen)));
  const initial = net.screen.mock.calls.at(-1)![0];
  await act(async () => root.render(React.createElement(StatsScreen)));
  expect(net.screen.mock.calls.at(-1)![0]).toBe(initial);
});

it.each([false, true])('relatórios configuram cabeçalho nativo e voltar alternativo somente sem histórico: %s', async (canGoBack) => {
  net.canGoBack = canGoBack;
  for (const [Screen, title, sibling] of [
    [StatsScreen, m.uso_painel_titulo(), m.uso_ir_custos()],
  ] as const) {
    await act(async () => root.render(React.createElement(Screen)));
    expect(net.screen).toHaveBeenLastCalledWith(expect.objectContaining({ title, headerShown: true, headerTransparent: true }));
    const options = net.screen.mock.calls.at(-1)![0];
    expect(typeof options.headerBackground).toBe('function');
    if (canGoBack) {
      expect(options.headerLeft).toBeUndefined();
      expect(node.querySelector(`button[aria-label="${m.comum_voltar()}"]`)).toBeNull();
    } else {
      expect(typeof options.headerLeft).toBe('function');
      const before = net.back.mock.calls.length;
      await click(m.comum_voltar());
      expect(net.back).toHaveBeenCalledTimes(before + 1);
    }
    await click(sibling);
  }
});

it('folhas fechadas não montam e desmontam ao fechar em estatísticas', async () => {
  await act(async () => root.render(React.createElement(StatsScreen)));
  const sheets = () => node.querySelectorAll('[data-sheet-mounted]');
  expect(sheets()).toHaveLength(0);
  await click(m.custos_servidores_relatorio());
  expect(sheets()).toHaveLength(1);
  expect(node.querySelector('aside')?.textContent).toContain('Machine A');
  await click(m.native_close());
  expect(sheets()).toHaveLength(0);
  await click('heavy');
  expect(sheets()).toHaveLength(1);
  expect(node.querySelector('aside')?.textContent).toContain('02/10');
  expect(node.querySelector('aside button[aria-label^="2026-10-02:"]')).toBeTruthy();
  await click(m.native_close());
  expect(sheets()).toHaveLength(0);
});

it('estatísticas mostram seis respostas na ordem desktop e excluem grupos internos e valores zero', async () => {
  useServers.setState({ servers: [a] });
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters),
    by_skill: [{ ...skill, key: '@repo:internal', plugin: '@repo', ocupados_eq_tokens_est: 2_000 }, { ...skill, key: 'real:heavy', plugin: 'real', ocupados_eq_tokens_est: 800, chamadas: 2 }, { ...skill, key: 'real:loaded', plugin: 'real', ocupados_eq_tokens_est: 100, chamadas: 30 }],
    by_agente: [{ ...skill, key: '@nativo:internal-agent', plugin: '@nativo', cost: 20 }, { ...skill, key: 'real:review', plugin: 'real', cost: 4, chamadas: 3 }],
  }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  const labels = [m.uso_resp_plugin_skills(), m.uso_resp_skill_contexto(), m.uso_resp_skill_usada(), m.uso_resp_plugin_agentes(), m.uso_resp_agente_caro(), m.uso_resp_ferramenta()];
  const cards = labels.map((label) => [...node.querySelectorAll('span')].find((span) => span.textContent === label)!.parentElement!);
  expect(cards.map((card) => card.querySelectorAll('span')[1].textContent)).toEqual(['real', 'internal', 'loaded', 'real', 'internal-agent', 'Read']);
  expect(cards[0].textContent).toContain(m.uso_resp_plugin_skills_sub({ n: '900', pct: '31' }));
  expect(cards[2].textContent).toContain(m.uso_resp_grupo_vezes({ grupo: 'real', n: '30' }));
  expect(cards[3].textContent).toContain(m.uso_resp_agente_custo_sub({ custo: 'US$ 4,00', n: '3' }));
  let index = -1; for (const label of labels) { const next = node.textContent!.indexOf(label); expect(next).toBeGreaterThan(index); index = next; }
  expect(cards[0].parentElement?.parentElement?.style.flexWrap).toBe('wrap');
  expect(node.textContent).not.toContain(m.mobile_usage_most_loaded_plugin());
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...filters, applied: { period }, totals: zeroUso('totals'), by_skill: [zeroUso('empty')], by_agente: [zeroUso('empty')], by_tool: [zeroUso('empty')] }));
  await click(m.custos_atualizar());
  for (const label of labels) expect([...node.querySelectorAll('span')].find((span) => span.textContent === label)?.parentElement?.textContent).toBe(`${label}—`);
});

it('estatísticas principais mantêm skills duplas, ferramentas e agentes visíveis durante busca e expansão', async () => {
  useServers.setState({ servers: [a] });
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters),
    by_skill: [{ ...skill, key: 'first:heavy', plugin: 'first', ocupados_eq_tokens_est: 800, chamadas: 2 }, { ...skill, key: 'first:light', plugin: 'first', ocupados_eq_tokens_est: 20, chamadas: 12 }, { ...skill, key: 'second:hidden-skill', plugin: 'second', ocupados_eq_tokens_est: 50 }],
    by_tool: [{ ...skill, key: 'Bash', chamadas: 100 }, ...Array.from({ length: 12 }, (_, index) => ({ ...skill, key: `tool-${index}`, chamadas: 20 - index })), { ...skill, key: 'Skill', chamadas: 999 }, { ...skill, key: 'Agent', chamadas: 999 }],
    by_bash: Array.from({ length: 6 }, (_, index) => ({ ...skill, key: `command-${index}`, chamadas: 10 - index })),
    by_agente: [{ ...skill, key: 'agents:review', plugin: 'agents', cost: 4, input: 101, output: 22, cache_write: 33, cache_read: 44, cost_input: 1, cost_output: 2, cost_cache_write: 0.6, cost_cache_read: 0.4 }],
  }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  const section = (label: string) => [...node.querySelectorAll('span')].find((span) => span.textContent === label)!.parentElement!;
  const skills = () => section(m.uso_sec_por_plugin());
  expect(skills().querySelector('button[aria-label^="heavy:"]')).toBeTruthy();
  expect(skills().querySelector('button[aria-label^="hidden-skill:"]')).toBeNull();
  const heavy = skills().querySelector('button[aria-label^="heavy:"]')!;
  expect(heavy.textContent).toContain(`${m.uso_col_peso()}≈ 800`); expect(heavy.textContent).toContain(`${m.uso_col_cargas()}2`);
  await click('second'); expect(skills().querySelector('button[aria-label^="hidden-skill:"]')).toBeTruthy();
  await click(m.uso_ordenar_por({ col: m.uso_col_vezes() }));
  expect([...skills().querySelectorAll('button')].filter((button) => /^(heavy|light):/.test(button.getAttribute('aria-label') ?? '')).map((button) => button.getAttribute('aria-label')?.split(':')[0])).toEqual(['light', 'heavy']);
  const tools = section(m.uso_rank_ferramentas());
  expect(tools.querySelectorAll('button')).toHaveLength(12); expect(tools.textContent).toContain(m.uso_mais_na_tabela({ n: 1 }));
  expect(tools.textContent).toContain('command-4'); expect(tools.textContent).not.toContain('command-5');
  expect(tools.querySelector('button[aria-label^="Skill:"]')).toBeNull(); expect(tools.querySelector('button[aria-label^="Agent:"]')).toBeNull();
  const agents = section(m.uso_sub_titulo());
  expect(agents.textContent).toContain(m.uso_cache_legado_nota());
  for (const text of ['agents', 'review', '101 · US$ 1,00', '22 · US$ 2,00', '33 · US$ 0,60', '44 · US$ 0,40', `${m.uso_col_sessoes()}: 2`]) expect(agents.textContent).toContain(text);
  const search = node.querySelector<HTMLInputElement>('input')!;
  await act(async () => { search.value = 'hidden-skill'; search.dispatchEvent(new Event('input', { bubbles: true })); });
  expect(skills().textContent).not.toContain('heavy'); expect(skills().textContent).toContain('hidden-skill');
  expect(section(m.uso_rank_ferramentas()).textContent).toContain('Bash'); expect(section(m.uso_sub_titulo()).textContent).toContain('review');
  expect(section(m.uso_resp_skill_contexto()).textContent).toContain('heavy');
  for (const label of [m.uso_aba_skills(), m.uso_aba_tools(), m.uso_aba_agentes()]) expect(node.querySelector(`button[aria-label="${label}"]`)).toBeNull();
});

it('estatísticas avançadas reúnem colunas diárias, composição por sessão e oito tabelas ordenáveis de vinte itens', async () => {
  useServers.setState({ servers: [a] });
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters),
    totals: { ...skill, sessions: 2 },
    by_skill: Array.from({ length: 25 }, (_, index) => ({ ...skill, key: `plugin:item-${String(index).padStart(2, '0')}`, ocupados_eq_tokens_est: index + 1, chamadas: 25 - index, respostas: 100 + index })),
    by_contexto: [{ ...skill, key: 'instructions', ctx_tokens_est: 60 }, { ...skill, key: 'hooks', ctx_tokens_est: 40 }],
    by_day: [{ ...skill, key: '2026-10-01', chamadas: 2 }, { ...skill, key: '2026-10-03', chamadas: 8 }],
  }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  expect(node.textContent).not.toContain(m.uso_graf_chamadas_dia());
  await click(m.uso_avancado());
  const heading = (label: string) => [...node.querySelectorAll('span')].find((span) => span.textContent === label)!.parentElement!;
  const daily = heading(m.uso_graf_chamadas_dia());
  expect(daily.querySelectorAll('rect')).toHaveLength(2);
  expect([...daily.querySelectorAll('rect')].map((rect) => rect.getAttribute('height'))).toEqual(['45', '180']);
  const composition = node.querySelector(`[aria-label^="${m.uso_graf_ctx()}:"]`)!;
  expect([...composition.children].map((part) => (part as HTMLElement).style.width)).toEqual(['60%', '0%', '40%', '0%', '0%']);
  expect(heading(m.uso_graf_ctx()).textContent).toContain(`≈ 50 ${m.uso_por_sessao()}`);
  expect(heading(m.uso_graf_ctx()).textContent).toContain('≈ 30 · 60%');
  for (const label of [m.uso_aba_skills(), m.uso_aba_agentes(), m.uso_aba_plugins(), m.uso_aba_tools(), m.uso_aba_bash(), m.uso_aba_mcp(), m.uso_aba_contexto(), m.uso_aba_imagens()]) expect(node.querySelector(`button[aria-label="${label}"]`)).toBeTruthy();
  const table = () => node.querySelector(`div[aria-label="${m.uso_aba_skills()}"]`)!;
  expect(table().querySelectorAll('button[aria-label^="plugin:item-"]')).toHaveLength(20);
  expect(table().textContent).toContain(`${m.uso_col_respostas()}: 124`);
  expect(table().textContent).toContain(`${m.uso_col_tamanho()}: ≈ 20`);
  expect(table().textContent).not.toContain(m.uso_sec_por_plugin());
  const sort = async (column: string) => { const button = table().querySelector<HTMLButtonElement>(`button[aria-label="${m.uso_ordenar_por({ col: column })}"]`)!; expect(button).toBeTruthy(); await act(async () => button.click()); };
  const first = () => table().querySelector('button[aria-label^="plugin:item-"]')!.getAttribute('aria-label');
  await sort(m.uso_col_cargas()); expect(first()).toMatch(/^plugin:item-00:/);
  await sort(m.uso_col_cargas()); expect(first()).toMatch(/^plugin:item-24:/);
  await sort(m.uso_col_respostas()); expect(first()).toMatch(/^plugin:item-24:/);
  const more = table().querySelector<HTMLButtonElement>(`button[aria-label="${m.uso_mostrar_mais({ n: 5 })}"]`)!;
  await act(async () => more.click()); expect(table().querySelectorAll('button[aria-label^="plugin:item-"]')).toHaveLength(25);
  const less = table().querySelector<HTMLButtonElement>(`button[aria-label="${m.uso_mostrar_menos()}"]`)!;
  await act(async () => less.click()); expect(table().querySelectorAll('button[aria-label^="plugin:item-"]')).toHaveLength(20);
  await click(m.uso_aba_agentes());
  expect(node.querySelector(`div[aria-label="${m.uso_aba_agentes()}"]`)?.textContent).toContain(`${m.uso_col_tok_chamada()}: 60`);
  await click(m.uso_avancado()); expect(node.querySelector('svg')).toBeNull(); expect(node.querySelector(`div[aria-label="${m.uso_aba_agentes()}"]`)).toBeNull();
});

it.each(['by_skill', 'by_agente'] as const)('detalhe de item agrupado usa o registro da chave de foco, não a soma, em %s', async (tab) => {
  useServers.setState({ servers: [a] });
  const chosen = { ...skill, key: 'plugin:heavy', input: 800, output: 0, cost: 8 };
  const alias = { ...skill, key: 'heavy', chamadas: 1, input: 200, output: 0, cost: 2, ocupados_eq_tokens_est: 200 };
  let finish!: (report: ReturnType<typeof usage>) => void;
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => filters.foco
    ? new Promise((resolve) => { finish = resolve; })
    : Promise.resolve({ ...usage(period, filters), [tab]: [chosen, alias] }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  const section = [...node.querySelectorAll('span')].find((span) => span.textContent === (tab === 'by_skill' ? m.uso_sec_por_plugin() : m.uso_sub_titulo()))!.parentElement!;
  const grouped = section.querySelector<HTMLButtonElement>('button[aria-label^="heavy:"]')!;
  expect(grouped.textContent).toContain(tab === 'by_skill' ? '≈ 1.000' : `${m.custos_input_sem_cache()}: 1.000`);
  await act(async () => grouped.click());
  const detail = () => node.querySelector('aside')!;
  expect(net.usage).toHaveBeenLastCalledWith(a, '30d', { foco: 'plugin:heavy' }, false);
  expect(detail().textContent).toContain(`${m.uso_col_chamadas()}: 4`);
  expect(detail().textContent).toContain(tab === 'by_skill' ? `${m.uso_col_ocupados_eq()}: ≈ 800` : `${m.custos_input_sem_cache()}: 800`);
  await act(async () => finish({ ...usage('30d', { foco: chosen.key }), [tab]: [chosen], by_day: [{ ...chosen, key: '2026-10-02' }] }));
  expect(detail().textContent).toContain(`${m.uso_col_chamadas()}: 4`);
  expect(detail().querySelector('[aria-label^="2026-10-02:"]')?.getAttribute('aria-label')).toContain('800');
});

it('atualizar detalhe renova resumo e série sem recarregar o relatório principal', async () => {
  useServers.setState({ servers: [a] });
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click('heavy');
  const detail = () => node.querySelector('aside')!;
  expect(detail().textContent).toContain(`${m.uso_col_chamadas()}: 4`);
  expect(detail().textContent).toContain(`${m.uso_col_ocupados_eq()}: ≈ 800`);
  const mainCalls = () => net.usage.mock.calls.filter((call) => !call[2].foco && !call[2].plugin?.length).length;
  const before = mainCalls();
  let finish!: (report: ReturnType<typeof usage>) => void;
  net.usage.mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
  const refresh = detail().querySelector<HTMLButtonElement>(`button[aria-label="${m.custos_atualizar()}"]`)!;
  await act(async () => refresh.click());
  expect(detail().textContent).toContain(`${m.uso_col_chamadas()}: 4`);
  expect(detail().textContent).toContain(m.custos_carregando_maquinas({ n: 1 }));
  const updated = { ...skill, chamadas: 5, ocupados_eq_tokens_est: 1_000 };
  await act(async () => finish({ ...usage('30d', { foco: skill.key }), by_skill: [updated], by_day: [{ ...updated, key: '2026-10-02' }, { ...updated, key: '2026-10-03', ocupados_eq_tokens_est: 200 }] }));
  expect(detail().textContent).toContain(`${m.uso_col_chamadas()}: 5`);
  expect(detail().textContent).toContain(`${m.uso_col_ocupados_eq()}: ≈ 1.000`);
  expect([...detail().querySelectorAll('rect')].map((rect) => rect.getAttribute('height'))).toEqual(['180', '36']);
  expect(net.usage).toHaveBeenLastCalledWith(a, '30d', { foco: skill.key }, true);
  expect(mainCalls()).toBe(before);
});

it.each(['diário', 'detalhe'] as const)('tocar ponto ou coluna mostra data e valores exatos sem leitor de tela em %s', async (chartType) => {
  useServers.setState({ servers: [a] });
    net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_day: [{ ...skill, key: '2026-10-01', chamadas: 3, ocupados_eq_tokens_est: 150 }, { ...skill, key: '2026-10-02', chamadas: 9, ocupados_eq_tokens_est: 800 }] }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  if (chartType === 'diário') await click(m.uso_avancado()); else await click('heavy');
  const label = chartType === 'diário' ? m.uso_graf_chamadas_dia() : m.uso_detalhe_por_dia();
  const expected = `2026-10-01: ${chartType === 'diário' ? '3' : '150'}; ${chartType === 'diário' ? m.uso_col_chamadas() : m.uso_col_peso()}: ${chartType === 'diário' ? '3' : '150'}`;
  const chart = node.querySelector(`[aria-label="${label}"]`)!;
  expect(chart.textContent).not.toContain(expected);
  const point = chart.querySelector<HTMLButtonElement>('button[aria-label^="2026-10-01:"]');
  expect(point).toBeTruthy();
  expect(point!.getAttribute('aria-label')).toBe(expected);
  await act(async () => point!.click());
  expect(chart.textContent).toContain(expected);
  if (chartType === 'diário') expect(node.querySelector('aside')).toBeNull();
});

it('detalhes principais guardam identidade e valores do item com série em colunas sem refazer o relatório', async () => {
  useServers.setState({ servers: [a] });
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters),
    by_skill: [{ ...skill, pedidas: 1, ocupados_tokens_est: 400, respostas: 8 }],
    by_agente: [{ ...skill, key: 'agents:review', plugin: 'agents', pedidas: 2, input: 100, output: 20, cache_write: 30, cache_read: 40, cost: 4, cost_input: 1, cost_output: 2, cost_cache_write: 0.6, cost_cache_read: 0.4 }],
    by_day: [{ ...skill, key: '2026-10-02', ocupados_eq_tokens_est: 100, ctx_tokens_est: 8, input: 6, output: 2 }, { ...skill, key: '2026-10-03', ocupados_eq_tokens_est: 400, ctx_tokens_est: 16, input: 18, output: 2 }],
  }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click(m.uso_avancado()); await click(m.uso_aba_plugins());
  const mainCalls = () => net.usage.mock.calls.filter((call) => !call[2].foco && !call[2].plugin).length;
  const before = mainCalls();
  await click('heavy');
  expect(net.usage).toHaveBeenLastCalledWith(a, '30d', { foco: 'plugin:heavy' }, false);
  const detail = () => node.querySelector('aside')!;
  expect(detail().textContent).toContain(`${m.uso_col_origem_skill()}: 1 / 3`);
  expect(detail().textContent).toContain(`${m.uso_col_ocupados_eq()}: ≈ 800`);
  expect(detail().textContent).toContain(`${m.uso_col_ocupados()}: ≈ 400`);
  expect(detail().textContent).toContain(`${m.uso_col_respostas()}: 8`);
  expect(detail().textContent).toContain(`${m.uso_detalhe_ctx_chamada()}: ≈ 5`);
  expect(detail().textContent).toContain(`${m.uso_detalhe_media_sessao()}: ≈ 10`);
  expect([...detail().querySelectorAll('rect')].map((rect) => rect.getAttribute('height'))).toEqual(['45', '180']);
  await click(m.native_close());
  await click(m.uso_aba_imagens()); await click('Read');
  expect(net.usage).toHaveBeenLastCalledWith(a, '30d', { foco: 'Read' }, false);
  expect(detail().textContent).toContain(`${m.uso_col_ctx()}: ≈ 20`);
  expect(detail().textContent).not.toContain(m.uso_col_ocupados_eq());
  expect([...detail().querySelectorAll('rect')].map((rect) => rect.getAttribute('height'))).toEqual(['90', '180']);
  await click(m.native_close());
  await click(m.uso_aba_plugins()); await click('review');
  expect(net.usage).toHaveBeenLastCalledWith(a, '30d', { foco: 'agents:review' }, false);
  for (const value of [`${m.uso_col_origem_agente()}: 2 / 2`, '100 · US$ 1,00', '20 · US$ 2,00', '30 · US$ 0,60', '40 · US$ 0,40', `${m.uso_col_tok_sem_cache_chamada()}: 30`]) expect(detail().textContent).toContain(value);
  expect([...detail().querySelectorAll('rect')].map((rect) => rect.getAttribute('height'))).toEqual(['72', '180']);
  expect(mainCalls()).toBe(before);
  await click(m.native_close()); expect(node.querySelector('aside')).toBeNull();
});

it('estatísticas conservam filtros, detalhe usa foco sem refazer tabela e abas não ficam escondidas montadas', async () => {
  await act(async () => root.render(React.createElement(StatsScreen)));
  expect(node.textContent).toContain(m.uso_resp_skill_contexto());
  expect(node.textContent).toContain('≈ 1.600');
  await click(m.uso_conta());
  await click(`${m.uso_conta()}: account`);
  await click(m.native_close());
  expect(net.usage).toHaveBeenLastCalledWith(b, '30d', { conta: ['account'] }, false);
  const before = net.usage.mock.calls.filter((call) => !call[2].foco).length;
  await click('heavy');
  expect(net.usage).toHaveBeenLastCalledWith(b, '30d', { conta: ['account'], foco: 'plugin:heavy' }, false);
  expect(net.usage.mock.calls.filter((call) => !call[2].foco)).toHaveLength(before);
  expect(node.querySelector('aside')?.textContent).toContain('02/10');
  expect(node.querySelector('aside button[aria-label^="2026-10-02:"]')).toBeTruthy();
  await click(m.native_close());
  await click(m.uso_avancado()); await click(m.uso_aba_agentes());
  expect(node.querySelector(`div[aria-label="${m.uso_aba_agentes()}"]`)?.textContent).toContain('480');
  expect(node.textContent).toContain(m.uso_sec_por_plugin());
  await click(m.uso_ir_custos());
  expect(net.back).toHaveBeenCalledTimes(1);
});

it('imagens exibem rótulos humanos na lista e no detalhe mantendo o foco técnico na API', async () => {
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters),
    by_imagem: [{ ...skill, key: 'lida:Read' }, { ...skill, key: 'enviada' }, { ...skill, key: 'lida:mcp:captura' }],
    by_tool: [{ ...skill, key: 'Read', label: 'ferramenta preservada' }],
    by_plugin: [{ ...skill, key: '@repo', label: 'plugin preservado' }],
  }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click(m.uso_avancado()); await click(m.uso_aba_imagens());
  expect(node.textContent).toContain('lidas por Read');
  expect(node.textContent).toContain('enviadas por você');
  expect(node.textContent).toContain('lidas por mcp:captura');
  expect(node.innerHTML).not.toContain('lida:');
  const before = net.usage.mock.calls.filter((call) => !call[2].foco).length;
  await click('lidas por Read');
  expect(net.usage).toHaveBeenCalledWith(a, '30d', { foco: 'lida:Read' }, false);
  expect(net.usage).toHaveBeenLastCalledWith(b, '30d', { foco: 'lida:Read' }, false);
  expect(net.usage.mock.calls.filter((call) => !call[2].foco)).toHaveLength(before);
  expect(node.querySelector('aside')?.textContent).toContain('foco: lidas por Read');
  expect(node.querySelector('aside')?.textContent).not.toContain('lida:Read');
  await click(m.native_close());
  await click('enviadas por você');
  expect(net.usage).toHaveBeenLastCalledWith(b, '30d', { foco: 'enviada' }, false);
  expect(node.querySelector('aside')?.textContent).toContain('foco: enviadas por você');
  await click(m.native_close());
  for (const [tab, label] of [[m.uso_aba_tools(), 'ferramenta preservada'], [m.uso_aba_plugins(), 'plugin preservado'], [m.uso_aba_agentes(), 'reviewer'], [m.uso_aba_contexto(), 'instructions']] as const) {
    await click(tab);
    expect(node.textContent).toContain(label);
  }
});

it.each(['pt', 'en'] as const)('busca de imagens inclui rótulos exibidos e preserva chaves e metadados em %s', async (locale) => {
  configureLocale({ getLocale: () => locale });
  overwriteGetLocale(() => locale);
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters),
    by_imagem: [{ ...skill, key: 'lida:Read', label: 'read-metadata', plugin: 'read-plugin' }, { ...skill, key: 'enviada', label: 'sent-metadata', plugin: 'sent-plugin' }],
  }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click(m.uso_avancado()); await click(m.uso_aba_imagens());
  const readLabel = m.uso_img_lida({ tool: 'Read' });
  const sentLabel = m.uso_img_enviada();
  const search = node.querySelector<HTMLInputElement>(`input[aria-label="${m.uso_busca()}"]`);
  expect(search).toBeTruthy();
  for (const [query, expected, hidden] of [
    [readLabel, readLabel, sentLabel], [sentLabel, sentLabel, readLabel],
    ['lida:Read', readLabel, sentLabel], ['enviada', sentLabel, readLabel],
    ['read-metadata', readLabel, sentLabel], ['sent-metadata', sentLabel, readLabel],
    ['read-plugin', readLabel, sentLabel], ['sent-plugin', sentLabel, readLabel],
  ]) {
    await act(async () => { search!.value = query; search!.dispatchEvent(new Event('input', { bubbles: true })); });
    expect(node.querySelectorAll(`button[aria-label^="${expected}: "]`)).toHaveLength(1);
    expect(node.querySelector(`button[aria-label^="${hidden}: "]`)).toBeNull();
  }
});

it.each([
  ['pt', 0, 'US$ 0,00'],
  ['pt', 91.9602, 'US$ 91,96'],
  ['pt', 1_234_567.8912, 'US$ 1.234.567,89'],
  ['en', 0, 'US$ 0.00'],
  ['en', 91.9602, 'US$ 91.96'],
  ['en', 1_234_567.8912, 'US$ 1,234,567.89'],
] as const)('moedas das estatísticas mantêm duas casas em %s para %s', async (locale, value, usd) => {
  configureLocale({ getLocale: () => locale });
  overwriteGetLocale(() => locale);
  useServers.setState({ servers: [a] });
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_agente: [{ ...skill, key: 'reviewer', cost: value }], by_day: [{ ...skill, key: '2026-10-02', cost: value }] }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  const agentCard = [...node.querySelectorAll('span')].find((span) => span.textContent === m.uso_resp_agente_caro())!.parentElement!;
  if (value > 0) expect.soft(agentCard.textContent?.replace(/\s/g, ' ')).toContain(usd);
  else expect.soft(agentCard.textContent).toBe(`${m.uso_resp_agente_caro()}—`);
  await click('reviewer');
  expect(node.querySelector('aside')?.textContent?.replace(/\s/g, ' ')).toContain(`${m.uso_col_custo_real()}: ${usd}`);
});

it('resumo distingue presença de cargas sem cartão extra e agente mostra tokens reais por chamada', async () => {
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_skill: [{ ...skill, key: 'frequent:loaded', plugin: 'frequent', chamadas: 30, ocupados_eq_tokens_est: 10 }, { ...skill, key: 'heavy-plugin:heavy', plugin: 'heavy-plugin', chamadas: 1, ocupados_eq_tokens_est: 900 }] }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  const card = (label: string) => [...node.querySelectorAll('span')].find((span) => span.textContent === label)!.parentElement!;
  expect(card(m.uso_resp_plugin_skills()).textContent).toContain('heavy-plugin');
  expect(card(m.uso_resp_skill_usada()).textContent).toContain('loaded');
  expect(card(m.uso_resp_skill_usada()).textContent).toContain(m.uso_resp_grupo_vezes({ grupo: 'frequent', n: '60' }));
  expect(node.textContent).not.toContain(m.mobile_usage_most_loaded_plugin());
  await click(m.uso_avancado()); await click(m.uso_aba_agentes());
  expect(node.textContent).toContain(`${m.uso_col_tok_chamada()}: 60`);
});

it('avançado mostra chamadas diárias e contexto sem enviar data como foco de item', async () => {
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click(m.uso_avancado());
  expect(node.textContent).toContain('01/10');
  expect(node.querySelector('button[aria-label^="2026-10-01:"]')).toBeTruthy();
  expect(node.textContent).toContain(m.uso_ctx_cat_instrucoes());
  expect(node.querySelector('button[aria-label="2026-10-01"]')).toBeNull();
  expect(net.usage.mock.calls.every((call) => !call[2].foco)).toBe(true);
});

it('rede de uso preserva sucesso parcial e identifica a máquina em estatísticas', async () => {
  net.usage.mockImplementation((server: Server, period: string, filters: UsoFiltros) => server.id === 'b'
    ? Promise.reject(new Error('fetch failed: Fetch request has been canceled'))
    : Promise.resolve(usage(period, filters)));
  await act(async () => root.render(React.createElement(StatsScreen)));
  expect(node.textContent).toContain(`Machine B: ${m.native_network_error()}`);
  expect(node.textContent).not.toMatch(/fetch failed|Fetch request has been canceled/);
  expect(node.textContent).toContain(m.custos_total_parcial());
  expect(node.textContent).toContain('heavy');
});

it('detalhe de uso separa vazio, parcial e erro e opções sobrevivem ao recorte vazio', async () => {
  net.usage.mockImplementation((server: Server, period: string, filters: UsoFiltros) => filters.foco
    ? server.id === 'b' ? Promise.reject(new Error('fetch failed: Fetch request has been canceled')) : Promise.resolve({ ...usage(period, filters), by_day: [] })
    : Promise.resolve(usage(period, filters)));
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click('heavy');
  expect(node.querySelector('aside')?.textContent).toContain(m.uso_detalhe_sem_serie());
  expect(node.querySelector('aside')?.textContent).toContain(m.custos_total_parcial());
  expect(node.querySelector('aside')?.textContent).toContain(`Machine B: ${m.native_network_error()}`);
  expect(node.querySelector('aside')?.textContent).not.toMatch(/fetch failed|Fetch request has been canceled/);
  net.usage.mockRejectedValue(new Error('fetch failed: Fetch request has been canceled'));
  const refresh = node.querySelector('aside button[aria-label="' + m.custos_atualizar() + '"]') as HTMLButtonElement;
  await act(async () => refresh.click());
  expect(node.querySelector('aside')?.textContent).toContain(`Machine A: ${m.native_network_error()}`);
  expect(node.querySelector('aside')?.textContent).toContain(`Machine B: ${m.native_network_error()}`);
  expect(node.querySelector('aside')?.textContent).not.toMatch(/fetch failed|Fetch request has been canceled/);
  expect(node.querySelector('aside')?.textContent).toContain(m.home_usage_load_failed());
  expect(node.querySelector('aside')?.textContent).not.toContain(m.uso_detalhe_por_dia());
  await click(m.native_close());
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...filters, applied: { period }, totals: zeroUso('totals') }));
  await click(m.uso_conta());
  await click(`${m.uso_conta()}: account`);
  await click(m.native_close());
  await click(m.uso_conta());
  expect(node.querySelector('aside')?.textContent).toContain('account');
});

it('detalhe diário de plugin usa chamadas quando a API não fornece presença e skill continua usando presença', async () => {
  useServers.setState({ servers: [a] });
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters),
    by_plugin: [{ ...skill, key: 'usage-plugin', ocupados_eq_tokens_est: 900 }],
    by_day: [{ ...skill, key: '2026-10-01', chamadas: 2, ocupados_eq_tokens_est: filters.foco ? 200 : 0 }, { ...skill, key: '2026-10-02', chamadas: 8, ocupados_eq_tokens_est: filters.foco ? 400 : 0 }],
  }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click(m.uso_avancado()); await click(m.uso_aba_plugins()); await click('usage-plugin');
  const detail = () => node.querySelector('aside')!;
  expect([...detail().querySelectorAll('rect')].map((rect) => rect.getAttribute('height'))).toEqual(['45', '180']);
  expect(detail().textContent).toContain(`${m.uso_detalhe_por_dia()} (${m.uso_col_chamadas()})`);
  expect(detail().querySelector('[aria-label^="2026-10-01:"]')?.getAttribute('aria-label')).toContain(`${m.uso_col_chamadas()}: 2`);
  expect(detail().textContent).toContain(`${m.uso_col_ocupados_eq()}: ≈ 900`);
  await click(m.native_close()); await click('heavy');
  expect(detail().textContent).toContain(`${m.uso_detalhe_por_dia()} (${m.uso_col_peso()})`);
  expect([...detail().querySelectorAll('rect')].map((rect) => rect.getAttribute('height'))).toEqual(['90', '180']);
});

it('plugin abre série pelo filtro de plugin sem transformar nome do grupo em foco de item', async () => {
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_plugin: [{ ...skill, key: 'usage-plugin', plugin: 'usage-plugin' }] }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click(m.uso_avancado()); await click(m.uso_aba_plugins());
  await click('usage-plugin');
  expect(net.usage).toHaveBeenLastCalledWith(b, '30d', { plugin: ['usage-plugin'] }, false);
  expect(node.querySelector('aside')?.textContent).toContain('01/10');
  expect(node.querySelector('aside button[aria-label^="2026-10-01:"]')).toBeTruthy();
});

it.each(['skill', 'plugin', 'tool', 'context', 'image', 'agent'] as const)('detalhe mostra custo somente para agente inclusive zero: %s', async (kind) => {
  useServers.setState({ servers: [a] });
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_agente: [{ ...skill, key: 'reviewer', cost: 0 }], by_imagem: [{ ...skill, key: 'enviada' }] }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  if (kind === 'plugin' || kind === 'context' || kind === 'image') {
    await click(m.uso_avancado());
    await click(kind === 'plugin' ? m.uso_aba_plugins() : kind === 'context' ? m.uso_aba_contexto() : m.uso_aba_imagens());
  }
  const label = { skill: 'heavy', plugin: 'plugin', tool: 'Read', context: 'instructions', image: m.uso_img_enviada(), agent: 'reviewer' }[kind];
  if (kind === 'plugin') {
    const list = node.querySelector(`div[aria-label="${m.uso_aba_plugins()}"]`)!;
    await act(async () => list.querySelector<HTMLButtonElement>('button[aria-label^="plugin:"]')!.click());
  } else await click(label);
  const detail = node.querySelector('aside')!;
  expect(detail.textContent).toContain(`${m.uso_foco()}: ${label}`);
  expect(detail.textContent).toContain(`${m.uso_col_chamadas()}: 4`);
  if (kind === 'agent') expect(detail.textContent).toContain(`${m.uso_col_custo_real()}: US$ 0,00`);
  else {
    expect(detail.textContent).not.toContain(m.uso_col_custo_real());
    expect(detail.textContent).not.toContain('US$');
  }
});

it('detalhe de plugin conserva chamadas e contexto sem mostrar custo ou inventar tokens reais', async () => {
  net.usage.mockImplementation((_server: Server, period: string, filters: UsoFiltros) => Promise.resolve({ ...usage(period, filters), by_plugin: [{ ...skill, key: 'detail-plugin' }], by_day: [{ ...skill, key: '2026-10-01', input: 0, output: 0 }] }));
  await act(async () => root.render(React.createElement(StatsScreen)));
  await click(m.uso_avancado()); await click(m.uso_aba_plugins()); await click('detail-plugin');
  const detail = node.querySelector('aside');
  expect(detail?.textContent).not.toContain(m.uso_detalhe_tokens());
  expect(detail?.textContent).toContain(`${m.uso_col_chamadas()}: 8`);
  expect(detail?.textContent).toContain(`${m.uso_col_ctx()}: ≈ 40`);
  expect(detail?.textContent).not.toContain(m.uso_col_custo_real());
  expect(detail?.textContent).not.toContain('US$');
});

it.each([[false, true, true], [true, true, true], [false, true, false], [false, false, true]] as const)('presença ausente preserva dados e usa chamadas na malha; somente antiga: %s, skill: %s, plugin: %s', async (onlyOld, skillMissing, pluginMissing) => {
  useServers.setState({ servers: onlyOld ? [b] : [a, b] });
  net.usage.mockImplementation((server: Server, period: string, filters: UsoFiltros) => {
    const report = usage(period, filters);
    const legacy = { ...skill, key: 'legacy-plugin:legacy', plugin: 'legacy-plugin', chamadas: 12, ctx_tokens_est: 60, ocupados_eq_tokens_est: undefined };
    return Promise.resolve(server.id === 'b' ? { ...report, by_skill: [{ ...legacy, ocupados_eq_tokens_est: skillMissing ? undefined : 800 }], by_plugin: [{ ...legacy, key: 'legacy-plugin', ocupados_eq_tokens_est: pluginMissing ? undefined : 800 }] } : report);
  });
  await act(async () => root.render(React.createElement(StatsScreen)));
  expect(node.textContent).toContain(m.mobile_usage_presence_unavailable({ machines: 'Machine B' }));
  const card = (label: string) => [...node.querySelectorAll('span')].find((span) => span.textContent === label)?.parentElement;
  expect(card(m.uso_resp_skill_contexto())?.textContent).toBe(`${m.uso_resp_skill_contexto()}—`);
  expect(card(m.uso_resp_plugin_skills())?.textContent).toBe(`${m.uso_resp_plugin_skills()}—`);
  expect(card(m.uso_resp_skill_usada())?.textContent).toContain('legacy');
  expect(card(m.uso_resp_skill_usada())?.textContent).toContain(m.uso_resp_grupo_vezes({ grupo: 'legacy-plugin', n: '12' }));
  const weightButton = node.querySelector<HTMLButtonElement>(`button[aria-label="${m.uso_ordenar_por({ col: m.uso_col_peso() })}"]`);
  expect(weightButton?.disabled).toBe(true);
  const skillRows = [...node.querySelectorAll('button')].filter((button) => ['legacy:', 'heavy:'].some((prefix) => button.getAttribute('aria-label')?.startsWith(prefix)));
  expect(skillRows[0]?.getAttribute('aria-label')).toBe('legacy: — · 12');
  await click(m.uso_avancado()); await click(m.uso_aba_plugins());
  const pluginRows = [...node.querySelectorAll('button')].filter((button) => ['legacy-plugin:', 'plugin:'].some((prefix) => button.getAttribute('aria-label')?.startsWith(prefix)));
  expect(pluginRows[0]?.getAttribute('aria-label')).toBe('legacy-plugin: —');
  expect(pluginRows[0]?.parentElement?.textContent).toContain(`${m.uso_col_cargas()}: 12`);
  expect(pluginRows[0]?.parentElement?.textContent).toContain('≈ 5');
  await click(m.uso_aba_agentes());
  expect(node.textContent).toContain(`${m.uso_col_tok_chamada()}: 60`);
  expect(node.textContent?.replace(/\s/g, '')).toContain(onlyOld ? 'US$2,00' : 'US$4,00');
});
