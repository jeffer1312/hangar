import { Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { custoDesconhecido } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { CostsPage } from './CostsPage';
import { typeNames, useCosts, type TokenType } from './CostsModel';
import { Donut, GrowFill, Panel, Pill, RankRow } from './CostsVisuals';
import { Copy, compactNumber, number, Paged, percent, ReportStatus } from './ReportUI';
import { rawTokens } from './costs-model';
import { Expand } from './WeekLimit';

export function CostsSpendTab() {
  const { missingPrices } = useCosts();
  return <CostsPage title={m.custos_menu_onde()}>
    {missingPrices.length > 0 && <Copy muted>{`${m.custos_estimativa_incompleta({ n: missingPrices.length })} ${missingPrices.join(', ')}`}</Copy>}
    <Dollar />
    <Cache />
    <Areas />
  </CostsPage>;
}

/** Para onde vai o dólar: rosca com o total no meio e a parte de cada tipo de token. */
function Dollar() {
  const { total, money, unknownCost, emptySelection, labelPrice, periodLabel, raw, newTokens } = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const types = typeNames();
  const color: Record<TokenType, string> = { cache_read: theme.tokens.chart[0], cache_write: theme.tokens.chart[1], output: theme.tokens.chart[2], input: sc.muted };
  const parts = (['cache_read', 'cache_write', 'output', 'input'] as const).map((type) => ({ key: type, value: total[`cost_${type}`], color: color[type] }))
    .sort((a, b) => b.value - a.value);
  const unknown = unknownCost(total);
  const typeCost = (type: TokenType) => emptySelection || custoDesconhecido(total) && total[type] > 0 ? '—' : money(total[`cost_${type}`]);
  return <Panel title={m.custos_para_onde_dolar()} icon="CircleDollarSign" tone={sc.accent}>
    <Copy muted>{m.custos_tipo_token_conta()}</Copy>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: SPACE[4] }}>
      <Donut parts={unknown ? [] : parts} label={`${m.custos_para_onde_dolar()}: ${unknown ? '—' : money(total.cost)}`} center={<View style={{ alignItems: 'center' }}>
        <Text numberOfLines={1} style={{ color: sc.muted, fontSize: theme.base.text.xxxs }}>{periodLabel}</Text>
        <Text numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.6} style={{ color: sc.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{unknown ? '—' : money(total.cost)}</Text>
      </View>} />
      <View style={{ flex: 1, minWidth: 150, gap: SPACE[2] }}>
        {parts.map((part) => <View key={part.key} accessible accessibilityLabel={`${types[part.key]}: ${typeCost(part.key)}, ${percent(part.value, total.cost)}`} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
          <View style={{ width: 10, height: 10, borderRadius: RADIUS.xs, backgroundColor: part.color }} />
          <View style={{ flex: 1 }}>
            <Text numberOfLines={1} style={{ color: sc.text, fontSize: theme.base.text.xs }}>{types[part.key]}</Text>
            <Text style={{ color: sc.muted, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{`${typeCost(part.key)} · ${compactNumber(total[part.key])}`}</Text>
          </View>
          <Text style={{ color: sc.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{unknown ? '—' : percent(part.value, total.cost)}</Text>
        </View>)}
      </View>
    </View>
    <Copy muted>{`${m.custos_custo_por_milhao()}: ${raw && !unknown ? money(total.cost / raw * 1e6) : '—'} · ${m.custos_por_milhao_novos({ valor: newTokens && !unknown ? money(total.cost / newTokens * 1e6) : '—' })}`}</Copy>
    {!!labelPrice(total) && <Copy muted>{labelPrice(total)}</Copy>}
  </Panel>;
}

/** O que o cache economizou: o valor em verde e as duas barras, sem cache e com cache, na mesma escala. */
function Cache() {
  const { view, report, noCache, money, cost, unknownCost, activeFilter, emptySelection } = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const cacheTotal = view.cross ? view.total : report.totals;
  const without = view.cross ? noCache : report.custo_sem_cache;
  const known = without !== null && without > 0 && !custoDesconhecido(cacheTotal);
  const saved = known ? Math.max(0, without - cacheTotal.cost) : 0;
  const input = cacheTotal.input + cacheTotal.cache_write + cacheTotal.cache_read;
  const good = theme.tokens.status.success;
  const bar = (label: string, value: number, color: string, text: string) => <View accessible accessibilityLabel={`${label}: ${text}`} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
    <Text style={{ width: 84, color: sc.muted, fontSize: theme.base.text.xxs }}>{label}</Text>
    <View style={{ flex: 1, height: 10, borderRadius: RADIUS.xs, backgroundColor: sc.hover, overflow: 'hidden' }}><GrowFill percent={known ? value / without! * 100 : 0} color={color} height={10} /></View>
    <Text style={{ minWidth: 76, textAlign: 'right', color: sc.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{text}</Text>
  </View>;
  const line = (label: string, value: string, tone?: string) => <View key={label} style={{ flexDirection: 'row', justifyContent: 'space-between', gap: SPACE[2] }}><Copy muted>{label}</Copy><Text style={{ color: tone ?? sc.text, fontSize: theme.base.text.sm, fontVariant: ['tabular-nums'] }}>{value}</Text></View>;
  return <Panel title={m.custos_o_que_cache()} icon="PiggyBank" tone={good} accessory={known && <Pill text={`−${number(saved / without! * 100)}%`} color={good} />}>
    <Text numberOfLines={1} adjustsFontSizeToFit style={{ color: known ? good : sc.muted, fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{known ? money(saved) : '—'}</Text>
    {!view.cross && activeFilter && <Copy muted>{m.custos_ressalva_cache()}</Copy>}
    <View style={{ gap: SPACE[2] }}>
      {bar(m.mobile_costs_without_cache(), known ? without! : 0, sc.faint, known ? money(without!) : '—')}
      {bar(m.mobile_costs_with_cache(), cacheTotal.cost, good, cost(cacheTotal))}
    </View>
    <Copy muted>{m.custos_mesmos_tokens()}</Copy>
    <View style={{ gap: SPACE[1.5] }}>
      {line(m.custos_reuso_curto(), percent(cacheTotal.cache_read, input), good)}
      {line(m.custos_cache_perdido(), report.cache_detalhado && !unknownCost(cacheTotal) ? money(cacheTotal.custo_regravado ?? 0) : '—', theme.tokens.status.error)}
      {line(m.custos_cache_1h(), report.cache_detalhado && !emptySelection ? percent(cacheTotal.cache_write_1h ?? 0, cacheTotal.cache_write) : '—')}
    </View>
    {report.cache_detalhado ? <Expand title={m.mobile_costs_how_to_read()}><View style={{ gap: SPACE[2] }}>
      <Copy muted>{m.custos_cache_1h_pe({ h1: compactNumber(cacheTotal.cache_write_1h ?? 0), total: compactNumber(cacheTotal.cache_write) })}</Copy>
      <Copy muted>{m.custos_cache_perdido_ajuda()}</Copy>
    </View></Expand> : <Copy muted>{m.custos_cache_sem_dado()}</Copy>}
  </Panel>;
}

function Areas() {
  const { areaLoad, areaServers, orderedAreas, areaTokens, cost, activeFilter } = useCosts();
  const { theme } = useUnistyles();
  const sc = useSettingsColors();
  const colors = theme.tokens.chart;
  const max = Math.max(1, ...orderedAreas.map(rawTokens));
  return <Panel title={m.uso_graf_areas()} icon="LayoutGrid" tone={sc.accent}>
    <ReportStatus {...areaLoad} selected={areaServers.length} />
    {areaLoad.accepted && <Paged items={orderedAreas} render={(item, index) => {
      const name = item.label ?? item.key;
      return <RankRow index={index} mark={name.slice(0, 1).toLocaleUpperCase()} color={colors[index % 4]} name={name} value={cost(item)}
        meta={`${compactNumber(rawTokens(item))} ${m.ctx_tokens()} · ${percent(rawTokens(item), areaTokens)}`} fraction={rawTokens(item) / max} />;
    }} />}
    {activeFilter && <Copy muted>{m.mobile_costs_area_scope()}</Copy>}
    <Expand title={m.mobile_costs_how_to_read()}><View style={{ gap: SPACE[2] }}><Copy muted>{m.uso_graf_areas_nota()}</Copy>{!activeFilter && <Copy muted>{m.mobile_costs_area_scope()}</Copy>}</View></Expand>
  </Panel>;
}
