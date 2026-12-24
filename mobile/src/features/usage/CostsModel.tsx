import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import type { ScrollView } from 'react-native';
import { useIsFocused, useRouter } from 'expo-router';
import { Aquecendo, PERIODO_RENOVACAO, cashFormatter, custoSemCacheDe, equivalenteDe, fetchCostsWeekForServer, intlLocale, isFree, mergeReports, mergeUso, motivoDoServidor, tarifasPorModelo, type CostsWeek, type CostsWeekAccount, type DimBucket, type Renovacao } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { DEMO_BASE_URL } from '../../net/demo';
import { number, useReportSelection, useUsagePreferences } from './ReportUI';
import { compactMoney, costView, dimensionBuckets, dimensions, dollars, filterCombos, groupCombos, monthForecast, rawTokens, setCostFilter, sumCombos, type CostFilter, type Dimension } from './costs-model';
import { useReports } from './useReports';
import { machineState, weekAccountName } from './WeekLimit';

type WeekLoad = { status: 'loading' } | { status: 'warming' } | { status: 'error'; message: string } | { status: 'ok'; data: CostsWeek; server: string };
type Priced = Pick<DimBucket, 'input' | 'output' | 'cache_write' | 'cache_read' | 'cost'>;

export const dimensionNames = () => ({ provider: m.custos_dim_provedor(), source: m.custos_dim_fonte(), project: m.custos_dim_projeto(), model: m.custos_dim_modelo(), servidor: m.custos_dim_maquina() });
export const typeNames = () => ({ input: m.custos_input_sem_cache(), output: m.custos_output_total(), cache_write: m.custos_tipo_cache_escrito(), cache_read: m.custos_tipo_cache_lido() });
export const tokenTypes = ['input', 'output', 'cache_write', 'cache_read'] as const;
export type TokenType = typeof tokenTypes[number];
// Selo da aba Semana: a conta que passou disto já pede atenção.
export const WEEK_ALERT_PCT = 90;

/** Estado das cinco abas de Custos: período, recorte, moeda e os relatórios valem para todas. */
function useCostsState() {
  const router = useRouter();
  const focused = useIsFocused();
  const { period: chosenPeriod, own, selected } = useReportSelection();
  // O período "desde a renovação" é desta tela: as Estatísticas seguem com o período escolhido.
  const [renewal, setRenewal] = useState<(Renovacao & { label: string }) | null>(null);
  const renewalQuery = renewal && { inicio: renewal.inicio, identidade: renewal.identidade };
  const period = renewal ? PERIODO_RENOVACAO : chosenPeriod;
  const summaryScroll = useRef<ScrollView | null>(null);
  const openRenewal = (account: CostsWeekAccount) => setRenewal({ inicio: account.inicio_ts, identidade: account.id, label: weekAccountName(account) });
  const showRenewal = useCallback((account: CostsWeekAccount) => {
    openRenewal(account);
    router.navigate('/costs' as never);
    summaryScroll.current?.scrollTo({ y: 0, animated: true });
  }, [router]);
  const [filter, setFilter] = useState<CostFilter>({});
  const [brl, setBrl] = useState(false);
  const [methodOpen, setMethodOpen] = useState(false);
  const load = useReports('costs', selected, period, {}, focused, false, renewalQuery);
  const activeId = useServers((s) => s.activeId);
  // A demonstração não tem leitura de cota: o limite vem de um servidor de verdade.
  const real = own.filter((server) => server.baseUrl !== DEMO_BASE_URL);
  const weekServer = real.find((server) => server.id === activeId) ?? real[0];
  const report = mergeReports(load.parts, period).report;
  const areaServers = selected.filter((server) => !filter.servidor?.length || filter.servidor.includes(server.id));
  const areaLoad = useReports('usage', areaServers, period, { projeto: filter.project ?? [], modelo: filter.model ?? [] }, focused, false, renewalQuery);
  const areas = mergeUso(areaLoad.parts, period).report;
  const areaOrder = ['front', 'back', 'banco', 'infra', 'docs', 'outros', 'conversa'];
  const orderedAreas = [...areas.by_area].filter((item) => rawTokens(item) > 0).sort((a, b) => {
    const position = (key: string) => areaOrder.includes(key) ? areaOrder.indexOf(key) : areaOrder.indexOf('outros');
    return position(a.key) - position(b.key) || a.key.localeCompare(b.key);
  });
  const areaTokens = orderedAreas.reduce((sum, item) => sum + rawTokens(item), 0);
  const view = costView(report, filter);
  const activeFilter = dimensions.some((d) => filter[d]?.length) || filter.sub !== undefined;
  const filterCount = dimensions.filter((d) => filter[d]?.length).length + (filter.sub !== undefined ? 1 : 0) + (selected.length < own.length ? 1 : 0);
  const emptySelection = view.cross && activeFilter && !view.rows.length;
  const missingPrices = report.sem_tarifa.filter((model) => !isFree(model) && (!view.cross || view.rows.some((row) => row.model === model)));
  const rates = tarifasPorModelo(report.rates);
  const validRate = report.usd_brl !== null && Number.isFinite(report.usd_brl) && report.usd_brl > 0;
  const usdBrl = brl && validRate ? report.usd_brl : null;
  const money = (value: number) => usdBrl !== null ? new Intl.NumberFormat(intlLocale(), { style: 'currency', currency: 'BRL', minimumFractionDigits: 2, maximumFractionDigits: 2 }).format(value * usdBrl) : dollars(value);
  const moneyShort = (value: number) => compactMoney(usdBrl !== null ? value * usdBrl : value, intlLocale());
  const moneyAxis = (value: number) => `${usdBrl !== null ? 'R$' : 'US$'} ${moneyShort(value)}`;
  // Grátis pelo nome ou pela tarifa zero que o servidor conhece.
  const free = (model = '') => isFree(model) || (!report.sem_tarifa.includes(model) && rates.get(model)?.input === 0 && rates.get(model)?.output === 0);
  const freeOnly = view.cross && view.rows.length > 0 && view.total.cost === 0 && view.rows.every((row) => free(row.model));
  const unknownCost = (bucket: Priced, model?: string) => (bucket === view.total && emptySelection) || (rawTokens(bucket) > 0 && bucket.cost === 0) && !free(model) && !((bucket === view.total || view.days.some((item) => item === bucket)) && freeOnly);
  const cost = (bucket: Priced, model?: string) => unknownCost(bucket, model) ? '—' : money(bucket.cost);
  const labelPrice = (bucket: DimBucket, model?: string) => bucket === view.total && emptySelection ? '' : free(model) && bucket.cost === 0 || bucket === view.total && freeOnly ? m.custos_gratis() : unknownCost(bucket, model) ? m.custos_sem_tarifa() : '';
  const total = view.total;
  const raw = rawTokens(total);
  const newTokens = total.input + total.output + total.cache_write;
  const inputTokens = total.input + total.cache_write;
  const noCache = view.cross ? custoSemCacheDe(view.rows, rates) : activeFilter ? null : report.custo_sem_cache;
  const equivalent = view.cross ? equivalenteDe(view.rows, rates) : activeFilter ? null : report.equivalente_cobrado;
  const periodDays = ({ '1d': 1, '7d': 7, '30d': 30, '90d': 90 } as Record<string, number>)[period] ?? Math.max(1, report.by_day.length);
  const periodNames: Record<string, string> = Object.fromEntries([['1d', m.custos_periodo_1d()], ['7d', m.custos_periodo_7d()], ['30d', m.custos_periodo_30d()], ['90d', m.custos_periodo_90d()], ['all', m.custos_periodo_tudo()], [PERIODO_RENOVACAO, m.custos_periodo_renovacao()]]);
  const periodLabel = periodNames[period] ?? period;
  const savingsKnown = noCache !== null && (noCache > 0 || freeOnly) && !unknownCost(total);
  const subCost = filter.sub === undefined ? sumCombos(view.rows.filter((row) => row.subagente)).cost : 0;
  // Sessões e subagentes separados só com combos; sem eles, o servidor manda a soma das duas.
  const people = (bucket: DimBucket, rows = view.rows) => {
    if (!view.cross) return { sessions: bucket.sessions, subagents: null as number | null };
    if (filter.sub === true) return { sessions: 0, subagents: bucket.sessions };
    const children = sumCombos(rows.filter((row) => row.subagente)).sessions;
    return { sessions: bucket.sessions - children, subagents: children };
  };
  const sessionsText = (bucket: DimBucket, rows = view.rows) => {
    const word = (value: number, one: string, many: string) => `${number(value)} ${value === 1 ? one : many}`;
    if (!view.cross) return word(bucket.sessions, m.custos_sessao_ou_subagente(), m.custos_sessoes_e_subagentes());
    const split = people(bucket, rows);
    if (filter.sub === true) return word(split.subagents ?? 0, m.custos_subagente(), m.custos_subagentes());
    return `${word(split.sessions, m.sessao_singular(), m.lista_sessoes_plural())}${split.subagents ? ` · ${word(split.subagents, m.custos_subagente(), m.custos_subagentes())}` : ''}`;
  };
  const delta = !activeFilter && report.anterior && report.anterior.cost > 0 ? (report.totals.cost - report.anterior.cost) / report.anterior.cost * 100 : null;
  const now = new Date();
  const todayKey = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`;
  // A previsão precisa do mês até hoje e dos 7 dias da média no período carregado; sem combos, os dias não seguem o recorte.
  const forecast = !renewal && !unknownCost(total) && (view.cross || !activeFilter) && (period === 'all' || (periodDays >= 7 && now.getDate() <= periodDays)) ? monthForecast(view.days.map((d) => ({ key: d.key, cost: d.cost })), todayKey, period === '90d' || period === 'all') : null;
  const namesOfServers = new Map(own.map((s) => [s.id, s.label]));
  const labelOf = (dim: Dimension, key: string) => {
    if (dim === 'servidor') return namesOfServers.get(key) ?? key;
    if (dim !== 'provider') return key;
    const name = report.by_provider.find((bucket) => bucket.key === key)?.label ?? key;
    const cli = key.startsWith('anthropic:') ? m.custos_claude_code() : key.startsWith('codex:') ? 'Codex' : '';
    return cli && !name.startsWith(`${cli} · `) ? `${cli} · ${name}` : name;
  };

  useEffect(() => {
    if (!load.accepted || load.loading || load.parts.some((part) => part.error)) return;
    const restricted: CostFilter = view.cross ? { sub: filter.sub } : {};
    for (const dim of dimensions) {
      const values = filter[dim]?.filter((key) => view.cross ? report.combos.some((row) => row[dim] === key) : dimensionBuckets(report, dim).some((bucket) => bucket.key === key));
      if (values?.length) {
        restricted[dim] = view.cross ? values : values.slice(0, 1);
        if (!view.cross) break;
      }
    }
    if (JSON.stringify(restricted) !== JSON.stringify(filter)) setFilter(restricted);
  }, [load.accepted, load.loading, load.parts, view.cross, filter]);

  const optionBuckets = (dim: Dimension) => {
    const rest = { ...filter }; delete rest[dim];
    const buckets = view.cross ? groupCombos(filterCombos(report.combos, rest), dim) : dimensionBuckets(report, dim);
    return buckets.map((item) => ({ key: item.key, label: labelOf(dim, item.key) }));
  };
  const clearFilters = () => {
    setFilter({});
    useUsagePreferences.setState({ off: [] });
  };
  const toggleFilter = (dim: Dimension, key: string) => setFilter(setCostFilter(filter, dim, filter[dim]?.includes(key) ? filter[dim]!.filter((value) => value !== key) : view.cross ? [...(filter[dim] ?? []), key] : [key], view.cross));

  // O limite semanal vem da máquina ativa, que soma as outras do peers.json dela.
  const [weekLoad, setWeekLoad] = useState<WeekLoad>({ status: 'loading' });
  const [weekAttempt, setWeekAttempt] = useState(0);
  useEffect(() => {
    if (!weekServer || !focused) return;
    let alive = true;
    // Recarga do mesmo servidor mantém o que já está na tela; outro servidor não mostra as contas do anterior.
    setWeekLoad((prev) => prev.status === 'ok' && prev.server === weekServer.id ? prev : { status: 'loading' });
    fetchCostsWeekForServer(weekServer).then(
      (data) => { if (alive) setWeekLoad({ status: 'ok', data, server: weekServer.id }); },
      (error: unknown) => { if (alive) setWeekLoad(error instanceof Aquecendo ? { status: 'warming' } : { status: 'error', message: motivoDoServidor(error) ?? m.native_network_error() }); },
    );
    return () => { alive = false; };
  }, [weekServer, focused, weekAttempt]);
  const weekAccounts = weekLoad.status === 'ok' ? weekLoad.data.contas : [];
  // Uma opção por conta: cada uma renova num dia. A aberta fica na lista mesmo com o limite ainda carregando.
  const renewalKey = (id: string) => `${PERIODO_RENOVACAO}:${id}`;
  const renewals = weekAccounts.map((account) => ({ id: account.id, label: weekAccountName(account) }));
  if (renewal && !renewals.some((item) => item.id === renewal.identidade)) renewals.push({ id: renewal.identidade, label: renewal.label });
  const periodKey = renewal ? renewalKey(renewal.identidade) : period;
  const periodOptions: { key: string; label: string; detail?: string }[] = [
    ...['1d', '7d', '30d', '90d', 'all'].map((key) => ({ key, label: periodNames[key] })),
    ...renewals.map((item) => ({ key: renewalKey(item.id), label: periodNames[PERIODO_RENOVACAO], detail: item.label })),
  ];
  const choosePeriod = (key: string) => {
    const account = weekAccounts.find((item) => renewalKey(item.id) === key);
    if (account) { openRenewal(account); return; }
    setRenewal(null);
    useUsagePreferences.setState({ period: key });
  };
  const okMachines = weekLoad.status === 'ok' ? weekLoad.data.maquinas.filter((item) => item.estado === 'ok').length : 0;
  const week = {
    server: weekServer,
    load: weekLoad,
    accounts: weekAccounts,
    alerts: weekAccounts.filter((account) => account.pct >= WEEK_ALERT_PCT).length,
    cash: cashFormatter(usdBrl),
    machines: okMachines > 1 ? m.custos_limite_maquinas({ n: okMachines }) : m.custos_limite_maquina_uma(),
    left: weekLoad.status === 'ok' ? weekLoad.data.maquinas.filter((item) => item.estado !== 'ok').map((item) => `${item.id} (${item.contas_fora?.length
      ? m.custos_limite_estado_contas({ contas: item.contas_fora.join(', ') }) : machineState(item.estado)})`) : [],
    leftAccounts: weekLoad.status === 'ok' ? (weekLoad.data.contas_fora ?? []).map((item) => item.label) : [],
    away: weekLoad.status === 'ok' ? weekLoad.data.comparar_fora ?? [] : [],
    retry: () => setWeekAttempt((n) => n + 1),
  };
  const refresh = () => { load.refresh(); areaLoad.refresh(); week.retry(); };

  return {
    own, selected, period, periodKey, periodLabel, periodOptions, periodDays, choosePeriod, renewal, showRenewal, summaryScroll,
    filter, setFilter, toggleFilter, clearFilters, activeFilter, filterCount, optionBuckets, labelOf,
    brl, setBrl, validRate, usdBrl, money, moneyShort, moneyAxis, cost, labelPrice, unknownCost,
    load, areaLoad, areaServers, orderedAreas, areaTokens, report, view, total, raw, newTokens, inputTokens,
    noCache, equivalent, savingsKnown, emptySelection, freeOnly, missingPrices, rates, subCost, people, sessionsText, delta, forecast,
    week, refresh, methodOpen, setMethodOpen,
  };
}

export type CostsModel = ReturnType<typeof useCostsState>;

const CostsContext = createContext<CostsModel | null>(null);

export function CostsProvider({ children }: { children: ReactNode }) {
  const model = useCostsState();
  return <CostsContext.Provider value={model}>{children}</CostsContext.Provider>;
}

export function useCosts(): CostsModel {
  const model = useContext(CostsContext);
  if (!model) throw new Error('useCosts outside CostsProvider');
  return model;
}
