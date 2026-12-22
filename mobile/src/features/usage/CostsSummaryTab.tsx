import { useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import { custoDesconhecido, fillDayGaps, weekDayPct, weekPace, type DimBucket } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { CostsPage } from './CostsPage';
import { tokenTypes, typeNames, useCosts, type TokenType } from './CostsModel';
import { ForecastLine, GlanceTile, IconChip, Panel, Pill, ReportSheet, RiseNumber, Ring, Segmented, SheetScroll, SheetTitle } from './CostsVisuals';
import { Action, axisNumber, Bar, Columns, compactNumber, Copy, number, percent, useChartColors } from './ReportUI';
import { outlierDays, rawTokens, sumCombos } from './costs-model';
import { dayAndTime, relativeDay, roughHour, useTone, weekAccountName } from './WeekLimit';

export function CostsSummaryTab() {
  const model = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const [day, setDay] = useState<string | null>(null);
  const { total, raw, inputTokens, money, unknownCost, emptySelection, view, noCache, savingsKnown, activeFilter, forecast } = model;
  const dayBucket = day ? view.days.find((item) => item.key === day) ?? { ...sumCombos([]), key: day } : undefined;
  const dayPct = useDayPct();
  const cacheShare = total.input + total.cache_write + total.cache_read;
  const savedPct = savingsKnown && noCache! > 0 ? Math.max(0, 100 - total.cost / noCache! * 100) : null;
  return <><CostsPage title={m.custos_menu_resumo()} scrollRef={model.summaryScroll}>
    {model.missingPrices.length > 0 && <Copy muted>{`${m.custos_estimativa_incompleta({ n: model.missingPrices.length })} ${model.missingPrices.join(', ')}`}</Copy>}
    {!view.cross && <Copy muted>{m.custos_recorte_parcial()}</Copy>}
    <Hero />
    <LimitCard />
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[2] }}>
      <GlanceTile index={0} icon="Layers" color={sc.accent} label={m.custos_tokens_processados()} value={emptySelection ? '—' : compactNumber(raw)}
        caption={m.custos_tokens_processados_pe({ relidos: compactNumber(total.cache_read), pct: percent(total.cache_read, raw) })} exact={!emptySelection && <Copy>{number(raw)}</Copy>} />
      <GlanceTile index={1} icon="Recycle" color={theme.tokens.status.success} label={m.custos_cache_na_entrada()} value={emptySelection ? '—' : percent(total.cache_read, cacheShare)}
        accessory={!emptySelection && <Ring size={30} fraction={cacheShare > 0 ? total.cache_read / cacheShare : 0} color={theme.tokens.status.success} value="" label={m.custos_cache_na_entrada()} />}
        caption={total.cache_write > 0 ? m.custos_cada_gravado_lido({ x: number(total.cache_read / total.cache_write, 1) }) : ''} exact={<Copy>{`${number(total.cache_read)} / ${number(cacheShare)}`}</Copy>} />
      <GlanceTile index={2} icon="PiggyBank" color={theme.tokens.status.success} label={m.custos_economia_cache()} value={savingsKnown ? money(Math.max(0, noCache! - total.cost)) : '—'} valueColor={savingsKnown ? theme.tokens.status.success : undefined}
        accessory={savedPct !== null && <Pill text={`−${number(savedPct)}%`} color={theme.tokens.status.success} />}
        caption={!view.cross && activeFilter ? m.custos_so_total_periodo() : savedPct !== null ? m.custos_abaixo_preco_cheio({ n: number(savedPct) }) : m.custos_mesmos_tokens()} exact={savingsKnown && <Copy>{`${m.custos_se_nada_cache()}: ${money(noCache!)}`}</Copy>} />
      <GlanceTile index={3} icon="Zap" color={theme.tokens.chart[1]} label={m.custos_entrada_saida()} value={emptySelection ? '—' : `${compactNumber(inputTokens)} / ${compactNumber(total.output)}`}
        caption={unknownCost(total) ? '—' : `${money(total.cost_input + total.cost_cache_write)} / ${money(total.cost_output)}`} exact={!emptySelection && <Copy>{`${m.custos_entrada_saida_pe()}: ${number(inputTokens)} / ${number(total.output)}`}</Copy>} />
    </View>
    {forecast && <Panel title={m.custos_previsao_mes()} icon="ChartLine" tone={sc.accent}>
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'baseline', justifyContent: 'space-between', gap: SPACE[2] }}>
        <RiseNumber text={money(forecast.projected)} style={{ color: sc.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }} />
        {forecast.lastMonth !== null && <Copy muted>{m.custos_mes_passado_valor({ valor: money(forecast.lastMonth) })}</Copy>}
      </View>
      <ForecastLine cumulative={forecast.cumulative} daysInMonth={forecast.daysInMonth} projected={forecast.projected} lastMonth={forecast.lastMonth} label={`${m.custos_previsao_mes()}: ${money(forecast.projected)}`} />
    </Panel>}
    {raw === 0 && <Copy>{activeFilter ? m.custos_sem_dados_recorte() : m.custos_sem_dados_periodo()}</Copy>}
    <Daily dayPct={dayPct} onDay={setDay} />
    </CostsPage>
    {/* Fora da página: uma recarga desmonta o relatório, e a folha não pode sair da árvore aberta. */}
    <ReportSheet open={day !== null} onDismiss={() => setDay(null)}>{day !== null && dayBucket && model.load.accepted && <View style={{ paddingHorizontal: SPACE[4], paddingBottom: SPACE[5], gap: SPACE[3] }}>
      <SheetTitle>{day}</SheetTitle>
      <Copy>{`${compactNumber(rawTokens(dayBucket))} (${number(rawTokens(dayBucket))}) · ${model.cost(dayBucket)}`}</Copy>
      {dayPct.has(day) && <Copy>{m.custos_dia_limite_semana({ pct: number(dayPct.get(day)!) })}</Copy>}
      <Copy>{model.sessionsText(dayBucket, view.rows.filter((row) => row.dia === day))}</Copy>
      <Copy muted>{m.custos_dia_reuso({ pct: percent(dayBucket.cache_read, dayBucket.input + dayBucket.cache_write + dayBucket.cache_read) })}</Copy>
      <SheetScroll><TypeBars bucket={dayBucket} /></SheetScroll>
      <Action label={m.native_close()} icon="X" onPress={() => setDay(null)} />
    </View>}</ReportSheet>
  </>;
}

function Hero() {
  const model = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const { total, money, unknownCost, delta, periodLabel, periodDays, renewal, emptySelection, freeOnly, view, activeFilter, subCost, selected, own } = model;
  const split = model.people(total);
  const up = delta !== null && delta > 0;
  return <View style={{ padding: SPACE[4], gap: SPACE[2], backgroundColor: sc.inset, borderRadius: theme.base.radius.lg }}>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: SPACE[2] }}>
      <Text style={{ color: sc.muted, fontSize: theme.base.text.xs }}>{renewal ? m.custos_gasto_renovacao() : m.custos_custo_periodo()}</Text>
      {renewal && <Pressable accessibilityRole="button" accessibilityLabel={`${renewal.label}, ${m.mobile_costs_since({ quando: dayAndTime(renewal.inicio) })}. ${m.custos_renovacao_voltar()}`}
        onPress={() => { haptic.selection(); model.choosePeriod('7d'); }}
        style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5], paddingHorizontal: SPACE[2], borderRadius: RADIUS.full }}>
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5], paddingHorizontal: SPACE[2], paddingVertical: SPACE[1], borderRadius: RADIUS.full, backgroundColor: sc.accentDim }}>
          <Text numberOfLines={1} style={{ color: sc.text, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold }}>{renewal.label}</Text>
          <Icon name="X" size={12} color={sc.muted} />
        </View>
      </Pressable>}
    </View>
    {renewal && <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{m.mobile_costs_since({ quando: dayAndTime(renewal.inicio) })}</Text>}
    <RiseNumber text={unknownCost(total) ? '—' : money(total.cost)} style={{ color: sc.text, fontSize: theme.base.text.xxl * 1.25, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'], letterSpacing: -0.5 }} />
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[1.5] }}>
      {delta !== null && (Math.abs(delta) < 1 ? <Pill text={m.custos_delta_igual()} color={sc.muted} />
        : <Pill icon={up ? 'TrendingUp' : 'TrendingDown'} text={m.custos_delta_vs({ n: number(Math.abs(delta)), rot: periodLabel })} color={up ? theme.tokens.status.error : theme.tokens.status.success} />)}
      {!unknownCost(total) && <Pill text={`${money(total.cost / periodDays)} ${m.custos_por_dia()}`} color={sc.accent} />}
    </View>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[3], paddingTop: SPACE[1] }}>
      {split.subagents === null ? <Kpi icon="MessagesSquare" color={sc.accent} text={model.sessionsText(total)} />
        : <>
          {(model.filter.sub !== true) && <Kpi icon="MessagesSquare" color={sc.accent} count={split.sessions} text={split.sessions === 1 ? m.sessao_singular() : m.lista_sessoes_plural()} />}
          {split.subagents > 0 && <Kpi icon="Workflow" color={theme.tokens.chart[3]} count={split.subagents} text={split.subagents === 1 ? m.custos_subagente() : m.custos_subagentes()} />}
        </>}
    </View>
    {unknownCost(total) && !emptySelection && <Copy muted>{m.custos_sem_tarifa_volume()}</Copy>}
    {freeOnly && <Copy muted>{m.custos_modelo_gratis_nada()}</Copy>}
    {view.cross && activeFilter && !view.rows.length && <Copy muted>{m.custos_recorte_vazio()}</Copy>}
    {subCost > 0 && total.cost > 0 && <Copy muted>{m.custos_veio_subagente({ pct: percent(subCost, total.cost) })}</Copy>}
    {selected.length < own.length && <Copy muted>{m.custos_somando_maquinas({ n: selected.length, m: own.length })}</Copy>}
  </View>;
}

function Kpi({ icon, color, count, text }: { icon: 'MessagesSquare' | 'Workflow'; color: string; count?: number; text: string }) {
  const sc = useSettingsColors();
  const { theme } = useUnistyles();
  return <View accessible style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
    <IconChip name={icon} color={color} size={24} />
    <Text style={{ color: sc.muted, fontSize: theme.base.text.xs }}>
      {count !== undefined && <Text style={{ color: sc.text, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{`${number(count)} `}</Text>}
      {text}
    </Text>
  </View>;
}

/** O limite da conta vista (a da renovação aberta ou a mais perto de acabar), em anel; o toque leva à aba Semana. */
function LimitCard() {
  const router = useRouter();
  const { week, renewal } = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const account = week.accounts.find((item) => renewal && item.id === renewal.identidade) ?? [...week.accounts].sort((a, b) => b.pct - a.pct)[0];
  const tone = useTone(account?.pct ?? 0);
  if (!account) return null;
  const now = Date.now() / 1000;
  const pace = weekPace(account, now);
  // Dia e hora saem do mesmo instante; o arredondamento à hora cheia nunca passa da renovação.
  const rounded = pace.full === null ? 0 : Math.round(pace.full / 3600) * 3600;
  const fullAt = pace.full !== null && rounded >= account.reset_ts ? pace.full : rounded;
  const headline = account.pct >= 100 ? `${m.custos_limite_acabou_titulo()} ${m.custos_limite_acabou()}`
    : pace.full !== null ? m.mobile_costs_limit_ends({ quando: m.custos_limite_quando({ dia: relativeDay(fullAt, now), hora: roughHour(fullAt) }) })
      : pace.final !== null ? `${m.custos_limite_chega()} ${number(pace.final)}%` : m.custos_limite_ritmo_cedo();
  const color = account.pct >= 100 ? theme.tokens.status.error : pace.full !== null ? theme.tokens.status.warning : sc.text;
  return <Pressable accessibilityRole="button" accessibilityLabel={`${m.custos_menu_limite()}, ${weekAccountName(account)}: ${number(account.pct)}%. ${headline}`}
    onPress={() => { haptic.selection(); router.navigate('/costs/semana' as never); }}
    style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[4], padding: SPACE[4], borderRadius: theme.base.radius.lg, backgroundColor: sc.inset }}>
    <Ring size={76} fraction={account.pct / 100} color={tone} value={`${number(account.pct)}%`} label="" />
    <View style={{ flex: 1, gap: SPACE[0.5] }}>
      <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{`${m.custos_menu_limite()} · ${weekAccountName(account)}`}</Text>
      <Text style={{ color, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold }}>{headline}</Text>
      <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{m.custos_limite_renova_em({ quando: dayAndTime(account.reset_ts) })}</Text>
    </View>
    <Icon name="ChevronRight" size={16} color={sc.muted} />
  </Pressable>;
}

export function TypeBars({ bucket }: { bucket: DimBucket }) {
  const { total, emptySelection, money } = useCosts();
  const types = typeNames();
  const typeCost = (type: TokenType) => bucket === total && emptySelection || custoDesconhecido(bucket) && bucket[type] > 0 ? '—' : money(bucket[`cost_${type}`]);
  return <View style={{ gap: SPACE[2] }}>{tokenTypes.map((type) => <Bar key={type} label={types[type]} value={bucket[`cost_${type}`]} max={bucket.cost} detail={`${compactNumber(bucket[type])} · ${typeCost(type)} · ${m.custos_col_pct_conta()}: ${custoDesconhecido(bucket) && bucket[type] > 0 ? '—' : percent(bucket[`cost_${type}`], bucket.cost)}`} />)}</View>;
}

/** A % do limite gasta em cada dia da conta vista; vazia num recorte ou sem todas as máquinas, porque ela é da conta inteira. */
function useDayPct(): Map<string, number> {
  const { week, renewal, activeFilter, selected, own, load } = useCosts();
  const whole = !activeFilter && selected.length === own.length && load.parts.every((part) => part.report && !part.pending && !part.error);
  // Conta que renovou com a tela aberta já fala de outra semana; o reset do Codex varia alguns segundos entre leituras.
  const account = renewal && whole ? week.accounts.find((item) => item.id === renewal.identidade && Math.abs(item.inicio_ts - renewal.inicio) < 3600) : undefined;
  return account ? weekDayPct(account, Date.now() / 1000) : new Map();
}

function Daily({ dayPct, onDay }: { dayPct: ReadonlyMap<string, number>; onDay: (day: string) => void }) {
  const { view, money, moneyAxis, labelOf } = useCosts();
  const colors = useChartColors();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const [metric, setMetric] = useState<'cost' | 'tokens'>('tokens');
  const [hiddenLayers, setHiddenLayers] = useState<string[]>(['cache_read']);
  // Sem escolha, tokens empilham por tipo e custo por CLI.
  const [groupBy, setGroupBy] = useState<'tipo' | 'source' | 'model' | 'servidor' | null>(null);
  const types = typeNames();
  const group = view.cross ? groupBy ?? (metric === 'cost' ? 'source' : 'tipo') : 'tipo';
  const byType = group === 'tipo';
  const OTHERS = '\u0000outros';
  const weight = (bucket: DimBucket) => metric === 'tokens' ? rawTokens(bucket) : bucket.cost;
  const top = byType ? [] : [...view.groups[group]].sort((a, b) => weight(b) - weight(a)).slice(0, 4).map((bucket) => bucket.key);
  const rest = !byType && view.groups[group].length > top.length;
  const layers = byType ? tokenTypes.map((key, index) => ({ key, label: types[key], color: colors[index] }))
    : [...top.map((key, index) => ({ key, label: group === 'source' ? view.groups.source.find((b) => b.key === key)?.label ?? key : labelOf(group, key), color: colors[index % colors.length] })),
      ...(rest ? [{ key: OTHERS, label: m.custos_outros(), color: colors[5] }] : [])];
  const visible = layers.filter((item) => !hiddenLayers.includes(item.key));
  const days = fillDayGaps(view.days).reverse().map((item) => {
    const bucket = view.days.find((b) => b.key === item.key) ?? { ...sumCombos([]), key: item.key };
    const pct = dayPct.get(item.key);
    return { key: item.key, ...(pct === undefined ? {} : { note: `${number(pct)}%`, detail: m.custos_dia_limite_semana({ pct: number(pct) }) }), values: visible.map((layer) => {
      if (byType) {
        const type = layer.key as TokenType;
        return metric === 'tokens' ? bucket[type] : custoDesconhecido(bucket) && bucket[type] > 0 ? null : bucket[`cost_${type}`];
      }
      const part = sumCombos(view.rows.filter((row) => row.dia === item.key && (layer.key === OTHERS ? !top.includes(row[group]) : row[group] === layer.key)));
      if (metric === 'tokens') return rawTokens(part);
      return custoDesconhecido(part) ? null : part.cost;
    }) };
  });
  // Pelo total do dia, não pelas camadas ligadas; dia com custo sem tarifa fica fora da média.
  const dayTotal = (key: string): number | null => {
    const bucket = view.days.find((b) => b.key === key);
    if (!bucket) return 0;
    return metric === 'tokens' ? rawTokens(bucket) : custoDesconhecido(bucket) ? null : bucket.cost;
  };
  const marks = outlierDays(days.flatMap((d) => { const value = dayTotal(d.key); return value === null ? [] : [{ key: d.key, value }]; }));
  const changeMetric = (value: 'cost' | 'tokens') => { setMetric(value); setHiddenLayers(value === 'tokens' && byType ? ['cache_read'] : []); };
  const changeGroup = (value: string) => { setGroupBy(value as NonNullable<typeof groupBy>); setHiddenLayers(metric === 'tokens' && value === 'tipo' ? ['cache_read'] : []); };
  return <Panel title={m.custos_uso_por_dia()} icon="ChartColumn" tone={sc.accent}>
    <Segmented label={m.custos_metrica_diaria()} value={metric} onChange={(v) => changeMetric(v as 'cost' | 'tokens')} options={[{ key: 'tokens', label: m.ctx_tokens() }, { key: 'cost', label: m.custos_estimativa_api() }]} />
    {view.cross && <ScrollView horizontal showsHorizontalScrollIndicator={false}><Segmented label={m.custos_agrupar_por()} value={group} onChange={changeGroup} options={[{ key: 'tipo', label: m.custos_grupo_tipo() }, { key: 'source', label: m.custos_grupo_cli() }, { key: 'model', label: m.custos_grupo_modelo() }, { key: 'servidor', label: m.custos_grupo_maquina() }]} /></ScrollView>}
    <Copy muted>{dayPct.size ? `${m.mobile_costs_daily_hint()} ${m.mobile_costs_day_limit_hint()}` : m.mobile_costs_daily_hint()}</Copy>
    <Columns fit marks={marks} label={m.custos_grafico_diario({ metrica: metric === 'tokens' ? m.ctx_tokens() : m.custos_estimativa_api() })} days={days} series={visible} format={metric === 'tokens' ? number : money} axisFormat={metric === 'tokens' ? axisNumber : moneyAxis} onPress={onDay} />
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[2] }}>{layers.map((layer) => <LayerChip key={layer.key} label={layer.label} color={layer.color} on={!hiddenLayers.includes(layer.key)} onPress={() => setHiddenLayers((previous) => {
      const next = previous.includes(layer.key) ? previous.filter((key) => key !== layer.key) : [...previous, layer.key];
      return layers.every((item) => next.includes(item.key)) ? [] : next;
    })} />)}</View>
    {marks.length > 0 && <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}><View style={{ width: 9, height: 9, borderRadius: RADIUS.full, backgroundColor: theme.tokens.status.error }} /><Copy muted>{m.custos_legenda_fora_curva()}</Copy></View>}
  </Panel>;
}

/** Legenda e interruptor da camada num botão só: a bolinha é a cor dela no gráfico, vazia quando desligada. */
function LayerChip({ label, color, on, onPress }: { label: string; color: string; on: boolean; onPress: () => void }) {
  const sc = useSettingsColors();
  const { theme } = useUnistyles();
  return <Pressable accessibilityRole="checkbox" accessibilityLabel={label} accessibilityState={{ checked: on }} onPress={() => { haptic.selection(); onPress(); }}
    style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingHorizontal: SPACE[3], borderRadius: RADIUS.full, borderWidth: 1, borderColor: on ? withAlpha(color, 0.5) : sc.border, backgroundColor: on ? withAlpha(color, 0.12) : 'transparent' }}>
    <View style={{ width: 10, height: 10, borderRadius: RADIUS.full, borderWidth: 2, borderColor: color, backgroundColor: on ? color : 'transparent' }} />
    <Text style={{ flexShrink: 1, color: on ? sc.text : sc.muted, fontSize: theme.base.text.xs }}>{label}</Text>
  </Pressable>;
}
