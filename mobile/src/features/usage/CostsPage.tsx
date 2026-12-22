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
import { Picker, ReportSheet, Segmented, SheetScroll, SheetTitle } from './CostsVisuals';
import { Action, ChoiceList, Copy, ReportStatus, useUsagePreferences } from './ReportUI';
import { dimensions, setCostFilter, type Dimension } from './costs-model';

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
        <Picker label={m.custos_periodo()} value={model.periodKey} options={model.periodOptions} onChange={model.choosePeriod} />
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
      <ReportSheet open={filtersOpen} onDismiss={() => setFiltersOpen(false)}><Filters onClose={() => setFiltersOpen(false)} /></ReportSheet>
      {cut.length > 0 && <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
        <View style={{ flex: 1 }}><Copy muted>{`${m.custos_recorte_inicio()}${cut.join(' · ')}`}</Copy></View>
        <Action label={m.custos_tirar_recorte()} icon="X" iconOnly onPress={model.clearFilters} />
      </View>}
      {report && <ReportStatus {...model.load} selected={selected.length} />}
      {(!report || model.load.accepted) && children}
    </View>
  </Pagina>;
}

type FilterPage = 'machines' | Dimension;

/** Os filtros numa folha só: a linha tocada troca o conteúdo pela lista dela, com volta, sem abrir folha sobre folha. */
function Filters({ onClose }: { onClose: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { own, selected, filter, setFilter, view, optionBuckets, labelOf, clearFilters, filterCount } = useCosts();
  const [page, setPage] = useState<FilterPage | null>(null);
  const names = dimensionNames();
  const nameOf = (key: FilterPage) => key === 'machines' ? m.custos_servidores_relatorio() : names[key];
  const chosen = (key: FilterPage) => key === 'machines'
    ? selected.length < own.length ? selected.map((server) => server.label).join(', ') || '0' : ''
    : filter[key]?.map((value) => labelOf(key, value)).join(', ') ?? '';
  const row = (key: FilterPage) => {
    const value = chosen(key);
    return <Pressable key={key} accessibilityRole="button" accessibilityLabel={nameOf(key)} accessibilityValue={{ text: value || m.custos_todos() }} onPress={() => { haptic.selection(); setPage(key); }}
      style={({ pressed }) => ({ minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: SPACE[3], borderTopWidth: 1, borderColor: c.border, backgroundColor: pressed ? c.hover : 'transparent' })}>
      <Text style={{ flexShrink: 0, maxWidth: '60%', color: c.text, fontSize: theme.base.text.sm }}>{nameOf(key)}</Text>
      <Text numberOfLines={1} style={{ flex: 1, textAlign: 'right', color: value ? c.accentText : c.muted, fontSize: theme.base.text.xs, fontWeight: value ? theme.base.weight.semibold : theme.base.weight.normal }}>{value || m.custos_todos()}</Text>
      <Icon name="ChevronRight" size={16} color={c.muted} />
    </Pressable>;
  };
  return <View style={{ paddingHorizontal: SPACE[4], paddingBottom: SPACE[5], gap: SPACE[2] }}>
    {page === null ? <>
      <SheetTitle>{m.mobile_costs_filters()}</SheetTitle>
      <SheetScroll>{row('machines')}{dimensions.map(row)}</SheetScroll>
      {view.cross && <Segmented label={m.mobile_costs_filters()} value={filter.sub === undefined ? 'all' : filter.sub ? 'sub' : 'talk'} onChange={(key) => setFilter({ ...filter, sub: key === 'all' ? undefined : key === 'sub' })}
        options={[{ key: 'all', label: m.custos_tudo() }, { key: 'talk', label: m.custos_so_conversa() }, { key: 'sub', label: m.custos_so_subagente() }]} />}
    </> : <>
      <View style={{ flexDirection: 'row', alignItems: 'center', marginLeft: -SPACE[3] }}>
        <Action label={m.comum_voltar()} icon="ChevronLeft" iconOnly onPress={() => setPage(null)} /><SheetTitle>{nameOf(page)}</SheetTitle>
      </View>
      {page === 'machines'
        ? <ChoiceList key={page} label={nameOf(page)} options={own.map((server) => ({ key: server.id, label: server.label }))} values={selected.map((server) => server.id)}
          onChange={(keys) => useUsagePreferences.setState({ off: own.filter((server) => !keys.includes(server.id)).map((server) => server.id) })} />
        : <ChoiceList key={page} label={nameOf(page)} options={optionBuckets(page)} values={filter[page] ?? []} max={view.cross ? undefined : 1} onChange={(values) => setFilter(setCostFilter(filter, page, values, view.cross))} />}
    </>}
    <View style={{ flexDirection: 'row', justifyContent: 'space-between', gap: SPACE[2] }}>
      {filterCount > 0 ? <Action label={m.custos_limpar_filtros()} onPress={clearFilters} /> : <View />}
      <Action label={m.native_close()} icon="X" onPress={onClose} />
    </View>
  </View>;
}
