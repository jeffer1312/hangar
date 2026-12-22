import { useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { custoDesconhecido, type DimBucket } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { CostsPage } from './CostsPage';
import { dimensionNames, useCosts } from './CostsModel';
import { GrowFill, Pill, Segmented } from './CostsVisuals';
import { axisNumber, Choice, Columns, compactNumber, Copy, number, percent } from './ReportUI';
import { LimitCompare } from './CostsLimitCompare';
import { TourAnchor } from '../tour/TourAnchor';
import { comparison, dimensionBuckets, dimensions, filterCombos, groupCombos, rawTokens, type Dimension } from './costs-model';

const MAX = 4;
const INLINE = 6;

const initials = (label: string) => label.split(/[\s/_·-]+/).filter(Boolean).slice(0, 2).map((word) => word[0]!.toLocaleUpperCase()).join('') || '?';

export function CostsCompareTab() {
  const model = useCosts();
  const { report, filter, view, money, moneyAxis, cost, labelOf, periodDays, period, setMethodOpen } = model;
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const [dim, setDim] = useState<Dimension>('provider');
  const [keys, setKeys] = useState<string[]>([]);
  const [metric, setMetric] = useState<'tokens' | 'cost'>('tokens');
  const [mode, setMode] = useState<'side' | 'limit'>('side');
  const names = dimensionNames();
  const colors = theme.tokens.chart;
  const value = (bucket: DimBucket) => metric === 'tokens' ? rawTokens(bucket) : bucket.cost;
  const show = (bucket: DimBucket, other = false) => (metric === 'tokens') !== other ? compactNumber(rawTokens(bucket)) : cost(bucket, dim === 'model' ? bucket.key : undefined);
  const rest = { ...filter }; delete rest[dim];
  const candidates = [...(view.cross ? groupCombos(filterCombos(report.combos, rest), dim) : dimensionBuckets(report, dim))].sort((a, b) => value(b) - value(a) || a.key.localeCompare(b.key));
  const entities = comparison(report, filter, dim, keys);
  const comparable = entities.reduce((sum, entity) => sum + value(entity.total), 0);
  const top = Math.max(1e-9, ...entities.map((entity) => value(entity.total)));
  const ranked = [...entities].sort((a, b) => value(b.total) - value(a.total));
  const times = ranked.length >= 2 && value(ranked[1].total) > 0 ? value(ranked[0].total) / value(ranked[1].total) : null;
  const toggle = (key: string) => setKeys(keys.includes(key) ? keys.filter((item) => item !== key) : [...keys, key].slice(0, MAX));
  const weekly = period === '90d' || period === 'all';
  const dateKey = (key: string) => {
    if (!weekly) return key;
    const date = new Date(`${key}T12:00:00Z`);
    date.setUTCDate(date.getUTCDate() - (date.getUTCDay() + 6) % 7);
    return date.toISOString().slice(0, 10);
  };
  const maps = entities.map((entity) => {
    const groups = new Map<string, DimBucket[]>();
    for (const day of entity.days) { const key = dateKey(day.key); groups.set(key, [...(groups.get(key) ?? []), day]); }
    return new Map([...groups].map(([key, buckets]) => [key, metric === 'cost' && buckets.some(custoDesconhecido) ? null : buckets.reduce((sum, bucket) => sum + value(bucket), 0)]));
  });
  const days = [...new Set(maps.flatMap((map) => [...map.keys()]))].sort();
  const points = [];
  if (days.length) for (let time = Date.parse(days[0]); time <= Date.parse(days.at(-1)!); time += (weekly ? 7 : 1) * 86_400_000) {
    const key = new Date(time).toISOString().slice(0, 10);
    points.push({ key, values: maps.map((map) => map.has(key) ? map.get(key)! : 0) });
  }
  const metricLabel = metric === 'tokens' ? m.ctx_tokens() : m.custos_estimativa_api();
  const colorOf = (key: string) => colors[Math.max(0, keys.indexOf(key)) % colors.length];
  return <CostsPage title={m.custos_menu_comparar()}>
    <View style={{ padding: SPACE[4], gap: SPACE[3], backgroundColor: sc.inset, borderRadius: theme.base.radius.lg }}>
      <TourAnchor id="costs-limit-compare">
        <Segmented label={m.custos_menu_comparar()} value={mode} onChange={(key) => setMode(key as 'side' | 'limit')}
          options={[{ key: 'side', label: m.custos_contas_modo_lado() }, { key: 'limit', label: m.custos_contas_modo() }]} />
      </TourAnchor>
      {mode === 'limit' ? <LimitCompare /> : <>
      <Copy muted>{m.custos_comparar_hint({ n: MAX })}</Copy>
      <ScrollView horizontal showsHorizontalScrollIndicator={false}>
        <Segmented label={m.custos_comparar_por()} value={dim} onChange={(key) => { setDim(key as Dimension); setKeys([]); }} options={dimensions.map((item) => ({ key: item, label: names[item] }))} />
      </ScrollView>
      <Segmented label={m.custos_metrica_diaria()} value={metric} onChange={(key) => setMetric(key as 'tokens' | 'cost')} options={[{ key: 'tokens', label: m.ctx_tokens() }, { key: 'cost', label: m.custos_estimativa_api() }]} />
      {!view.cross && <Copy muted>{m.custos_sem_detalhamento()}</Copy>}
      {entities.length >= 2 && <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[2] }}>
        {entities.map((entity) => {
          const color = colorOf(entity.key);
          const label = labelOf(dim, entity.key);
          return <View key={entity.key} accessible style={{ flexGrow: 1, flexBasis: '45%', minWidth: 140, gap: SPACE[1], padding: SPACE[3], borderRadius: theme.base.radius.lg, borderWidth: 1, borderColor: withAlpha(color, 0.35), backgroundColor: withAlpha(color, 0.06) }}>
            <View style={{ width: 28, height: 28, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.16) }}>
              <Text style={{ color, fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.bold }}>{initials(label)}</Text>
            </View>
            <Text numberOfLines={1} adjustsFontSizeToFit style={{ color: sc.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{show(entity.total)}</Text>
            <Text numberOfLines={1} style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{label}</Text>
            <View style={{ height: 5, borderRadius: RADIUS.xs, backgroundColor: sc.hover, overflow: 'hidden' }}><GrowFill percent={value(entity.total) / top * 100} color={color} height={5} /></View>
            <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{show(entity.total, true)}</Text>
            <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{metric === 'cost' && custoDesconhecido(entity.total) ? '—' : m.custos_do_comparado({ pct: percent(value(entity.total), comparable) })}</Text>
            <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs }}>{`${metric === 'tokens' ? compactNumber(rawTokens(entity.total) / periodDays) : custoDesconhecido(entity.total) ? '—' : money(entity.total.cost / periodDays)} ${m.custos_por_dia()} · ${m.uso_col_sessoes()}: ${number(entity.total.sessions)}`}</Text>
          </View>;
        })}
      </View>}
      {times !== null && <Pill text={m.mobile_costs_compare_times({ nome: labelOf(dim, ranked[0].key), n: number(times, 1) })} color={colorOf(ranked[0].key)} />}
      {keys.length < 2 && <Copy>{m.custos_marque_duas()}</Copy>}
      <View accessibilityLabel={m.custos_entidades_comparadas()} style={{ gap: SPACE[0.5] }}>
        {candidates.slice(0, INLINE).map((bucket) => {
          const on = keys.includes(bucket.key);
          const blocked = !on && keys.length >= MAX;
          return <Pressable key={bucket.key} accessibilityRole="checkbox" accessibilityLabel={`${labelOf(dim, bucket.key)}: ${show(bucket)}`} accessibilityState={{ checked: on, disabled: blocked }} disabled={blocked}
            onPress={() => { haptic.selection(); toggle(bucket.key); }}
            style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[3], paddingHorizontal: SPACE[2], borderRadius: RADIUS.md, opacity: blocked ? 0.45 : 1 }}>
            <Icon name={on ? 'CheckSquare' : 'Square'} size={18} color={on ? colorOf(bucket.key) : sc.muted} />
            <Text numberOfLines={1} style={{ flex: 1, color: sc.text, fontSize: theme.base.text.sm }}>{labelOf(dim, bucket.key)}</Text>
            <Text style={{ color: sc.muted, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] }}>{show(bucket)}</Text>
          </Pressable>;
        })}
        {candidates.length > INLINE && <Choice label={m.custos_entidades_comparadas()} options={candidates.map((bucket) => ({ key: bucket.key, label: labelOf(dim, bucket.key) }))} values={keys} max={MAX} onChange={(values) => setKeys(values.slice(0, MAX))} />}
      </View>
      {entities.length >= 2 && view.cross && <>
        <Copy muted>{weekly ? m.custos_ponto_semana() : m.custos_ponto_dia()}</Copy>
        <Columns fit lines label={m.custos_grafico_comp_aria({ metrica: metricLabel, modo: weekly ? m.custos_semana() : m.custos_dia() })} days={points}
          series={entities.map((entity) => ({ key: entity.key, label: labelOf(dim, entity.key), color: colorOf(entity.key) }))} format={metric === 'tokens' ? number : money} axisFormat={metric === 'tokens' ? axisNumber : moneyAxis} />
      </>}
      </>}
    </View>
    <Pressable accessibilityRole="button" accessibilityLabel={m.custos_como_calculamos()} onPress={() => { haptic.selection(); setMethodOpen(true); }}
      style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[2], padding: SPACE[4], borderRadius: theme.base.radius.lg, backgroundColor: sc.inset }}>
      <Icon name="Info" size={18} color={sc.accent} />
      <Text style={{ flex: 1, color: sc.text, fontSize: theme.base.text.sm }}>{m.custos_como_calculamos()}</Text>
      <Icon name="ChevronRight" size={16} color={sc.muted} />
    </Pressable>
  </CostsPage>;
}
