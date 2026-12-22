import { useState, type ReactNode, type RefObject } from 'react';
import { Pressable, RefreshControl, Text, View, type ScrollView } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../config/Pagina';
import { useSettingsColors, withAlpha } from '../config/colors';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { RADIUS, SPACE } from '../../theme/scale';
import { dimensionNames, useCosts } from './CostsModel';
import { Picker, Segmented } from './CostsVisuals';
import { Action, Card, Choice, Copy, Grid, ReportStatus, useUsagePreferences } from './ReportUI';
import { dimensions, setCostFilter } from './costs-model';

/** Casca de cada aba: título grande, os controles comuns (período, moeda, filtro) e o estado do relatório. */
export function CostsPage({ title, children, scrollRef, report = true }: { title: string; children: ReactNode; scrollRef?: RefObject<ScrollView | null>; report?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const model = useCosts();
  const [filtersOpen, setFiltersOpen] = useState(false);
  const names = dimensionNames();
  const { filter, own, selected, labelOf } = model;
  const cut = [...dimensions.filter((dim) => filter[dim]?.length).map((dim) => `${names[dim]}: ${filter[dim]!.map((key) => labelOf(dim, key)).join(', ')}`),
    ...(filter.sub !== undefined ? [filter.sub ? m.custos_so_subagente() : m.custos_so_conversa()] : []),
    ...(selected.length < own.length ? [m.custos_somando_maquinas({ n: selected.length, m: own.length })] : [])];
  return <Pagina scrollRef={scrollRef} refreshControl={<RefreshControl refreshing={false} onRefresh={model.refresh} tintColor={c.muted} />}>
    <View style={{ gap: SPACE[3] }}>
      <Text accessibilityRole="header" style={{ color: c.text, fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, letterSpacing: -0.4 }}>{title}</Text>
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: SPACE[2] }}>
        <Picker label={m.custos_periodo()} value={model.period} options={model.periodOptions} onChange={model.choosePeriod} />
        <Segmented label={m.custos_moeda()} value={model.brl && model.validRate ? 'brl' : 'usd'} onChange={(value) => model.setBrl(value === 'brl')} options={[{ key: 'usd', label: 'US$' }, { key: 'brl', label: 'R$', disabled: !model.validRate }]} />
        <Pressable accessibilityRole="button" accessibilityLabel={model.filterCount ? `${m.custos_filtros()}: ${model.filterCount}` : m.custos_filtros()} accessibilityState={{ expanded: filtersOpen }}
          onPress={() => { haptic.selection(); setFiltersOpen(!filtersOpen); }}
          style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5], paddingHorizontal: SPACE[3], borderRadius: RADIUS.full, borderWidth: 1,
            borderColor: filtersOpen ? withAlpha(c.accent, 0.5) : c.border, backgroundColor: filtersOpen ? c.accentDim : c.inset }}>
          <Icon name="ListFilter" size={15} color={c.muted} />
          <Text style={{ color: c.text, fontSize: theme.base.text.xs }}>{m.custos_filtrar()}</Text>
          {model.filterCount > 0 && <View style={{ minWidth: 18, paddingHorizontal: SPACE[1], borderRadius: RADIUS.full, alignItems: 'center', backgroundColor: c.accent }}>
            <Text style={{ color: theme.tokens.text.inverse, fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.bold }}>{model.filterCount}</Text>
          </View>}
        </Pressable>
      </View>
      {filtersOpen && <Filters />}
      {cut.length > 0 && <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
        <View style={{ flex: 1 }}><Copy muted>{`${m.custos_recorte_inicio()}${cut.join(' · ')}`}</Copy></View>
        <Action label={m.custos_tirar_recorte()} icon="X" iconOnly onPress={model.clearFilters} />
      </View>}
      {report && <ReportStatus {...model.load} selected={selected.length} />}
      {(!report || model.load.accepted) && children}
    </View>
  </Pagina>;
}

function Filters() {
  const { own, selected, filter, setFilter, view, optionBuckets, clearFilters } = useCosts();
  const names = dimensionNames();
  return <Card>
    <Choice label={m.custos_servidores_relatorio()} options={own.map((server) => ({ key: server.id, label: server.label }))} values={selected.map((server) => server.id)} onChange={(keys) => useUsagePreferences.setState({ off: own.filter((server) => !keys.includes(server.id)).map((server) => server.id) })} />
    <Grid>{dimensions.map((dim) => <View key={dim}><Choice label={names[dim]} options={optionBuckets(dim)} values={filter[dim] ?? []} max={view.cross ? undefined : 1} onChange={(values) => setFilter(setCostFilter(filter, dim, values, view.cross))} /></View>)}</Grid>
    {view.cross && <View style={{ flexDirection: 'row', flexWrap: 'wrap' }}>{([[undefined, m.custos_tudo()], [false, m.custos_so_conversa()], [true, m.custos_so_subagente()]] as const).map(([value, label]) => <Action key={String(value)} label={label} selected={filter.sub === value} onPress={() => setFilter({ ...filter, sub: value })} />)}</View>}
    <Action label={m.custos_limpar_filtros()} onPress={clearFilters} />
  </Card>;
}
