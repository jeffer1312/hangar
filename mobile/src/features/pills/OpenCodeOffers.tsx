import { useMemo, useRef, useState, type ReactElement } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import { LegendList } from '@legendapp/list/react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { knownFilter, OFFER_ALL, OFFER_FREE, offerEntries, offerFilters, offerPay, offerRouteName, offerRoutes, type ModelOffer, type OfferedRow, type OfferEntry } from '@hangar/core';
import { intlLocale } from '@hangar/core/src/i18n';
import * as m from '@hangar/core/src/paraglide/messages';
import { Empty } from '../../chat/SessionSettingsParts';
import { useModelFavorites } from '../../stores/modelFavorites';
import { useOpenCodePicker } from '../../stores/openCodePicker';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { FavoriteStar, rowStyles } from './PickerRowParts';

type Row = OfferedRow & { offer: ModelOffer; disabled?: boolean };

const usd = (value: number) => value.toLocaleString(intlLocale(), { maximumFractionDigits: 3 });

function payText(offer: ModelOffer): string | null {
  const pay = offerPay(offer);
  return pay === 'free' ? m.model_picker_free() : pay === 'go' ? m.model_picker_go_plan()
    : pay === 'usd' ? `US$ ${usd(offer.price![0])} / ${usd(offer.price![1])}` : null;
}

function Pay({ offer, strong = false }: { offer: ModelOffer; strong?: boolean }) {
  const { theme } = useUnistyles();
  const pay = offerPay(offer);
  if (!pay) return null;
  const color = pay === 'free' ? theme.tokens.status.success : pay === 'go' || strong ? theme.tokens.accent.base : theme.tokens.text.secondary;
  return <Text style={[styles.pay, { color }]} numberOfLines={1}>{payText(offer)}</Text>;
}

/** Os modelos do OpenCode, uma linha por modelo, em famílias. `head` e `tail` são linhas de fora dele: o "Padrão" e os
 *  modelos dos outros agentes na busca. */
export function OpenCodeOffers<R extends Row, X extends { key: string }>({ rows, query, filtered, isOn, marked, named = false, busyId, locked = false, onPick, head, tail, renderExtra }: {
  rows: R[]; query: string;
  /** Mostra os filtros e obedece ao escolhido; sem isso a lista é a de todos. */
  filtered: boolean;
  isOn: (row: R) => boolean;
  /** A escolha à vista, também a de fora dele: a lista só redesenha as linhas quando ela muda. */
  marked?: string | null;
  /** A lista mistura agentes: a linha diz de qual é e por qual provedor. */
  named?: boolean;
  busyId?: string | null; locked?: boolean; onPick: (row: R) => void;
  head?: X[]; tail?: X[]; renderExtra: (entry: X) => ReactElement;
}) {
  const { theme } = useUnistyles();
  const { ids: favorites, toggle } = useModelFavorites();
  const { filter: saved, recents: used, setFilter } = useOpenCodePicker();
  const [family, setFamily] = useState<string | null>(null);
  const [older, setOlder] = useState(false);
  const current = rows.find(isOn)?.id ?? '';
  // Os recentes são os de quando a lista abriu: escolher um modelo não pode mudar as linhas embaixo do dedo.
  const opened = useRef<string[] | null>(null);
  opened.current ??= [current, ...used].filter(Boolean);
  const recents = opened.current;
  const filter = filtered ? knownFilter(rows, saved) : OFFER_ALL;
  const filters = useMemo(() => offerFilters(rows), [rows]);
  const entries = useMemo(() => offerEntries(rows, { filter, query, favorites, recents, family, older, elsewhere: filter === OFFER_ALL ? 0 : tail?.length, mixed: !filtered }), [rows, filter, query, favorites, recents, family, older, tail, filtered]);
  const data = useMemo((): (OfferEntry<R> | { kind: 'extra'; key: string; entry: X })[] => {
    const extra = (list: X[] | undefined) => (list ?? []).map((entry) => ({ kind: 'extra' as const, key: `extra:${entry.key}`, entry }));
    return [...extra(head), ...entries, ...(filter === OFFER_ALL ? extra(tail) : [])];
  }, [head, entries, tail, filter]);
  const choose = (id: string) => { haptic.selection(); setFamily(null); setOlder(false); setFilter(id); };

  const renderItem = ({ item }: { item: (typeof data)[number] }) => {
    if (item.kind === 'extra') return renderExtra(item.entry);
    if (item.kind === 'title') return <Text style={styles.title} accessibilityRole="header">
      {item.title === 'favorites' ? m.native_picker_favorites() : item.title === 'recents' ? m.model_picker_recent() : m.model_picker_families()}
    </Text>;
    const corners = [rowStyles.row, item.first && rowStyles.first, item.last && rowStyles.last];
    const hairline = item.first ? null : <View style={rowStyles.hairline} />;
    if (item.kind === 'search-all') return <View style={styles.none}>
      <Empty text={m.model_picker_none_here()} />
      <Pressable onPress={() => choose(OFFER_ALL)} accessibilityRole="button" style={({ pressed }) => [styles.link, pressed && rowStyles.pressed]}>
        <Text style={styles.linkText}>{m.model_picker_search_all({ n: item.count })}</Text>
      </Pressable>
    </View>;
    if (item.kind === 'older') return <View style={corners}>{hairline}
      <Pressable onPress={() => setOlder(true)} accessibilityRole="button" style={({ pressed }) => [rowStyles.pick, styles.nested, pressed && rowStyles.pressed]}>
        <Text style={styles.sample}>{m.model_picker_older({ n: item.count })}</Text>
      </Pressable>
    </View>;
    if (item.kind === 'family') {
      const name = item.family || m.model_picker_other();
      return <View style={corners}>{hairline}
        <Pressable onPress={() => { haptic.selection(); setOlder(false); setFamily(item.open ? null : item.family); }} accessibilityRole="button"
          accessibilityLabel={`${name}, ${item.count}`} accessibilityState={{ expanded: item.open }} style={({ pressed }) => [rowStyles.pick, styles.family, pressed && rowStyles.pressed]}>
          <Icon name={item.open ? 'ChevronDown' : 'ChevronRight'} size={16} color={theme.tokens.text.muted} />
          <View style={rowStyles.name}>
            <Text style={rowStyles.label} numberOfLines={1}>{name}</Text>
            {item.open ? null : <Text style={styles.sample} numberOfLines={1}>{item.sample}</Text>}
          </View>
          <Text style={styles.sample}>{item.count}</Text>
        </Pressable>
      </View>;
    }
    const inUse = item.routes.find(isOn);
    const row = inUse ?? item.routes[0];
    const starred = item.all.filter((route) => favorites.has(route.id));
    const off = locked || !!row.disabled;
    return <View style={[...corners, !!inUse && rowStyles.selected]}>{inUse ? null : hairline}
      <Pressable onPress={() => onPick(row)} disabled={off} accessibilityRole="radio"
        accessibilityLabel={[item.label, row.offer.provider_name, payText(row.offer)].filter(Boolean).join(', ')}
        accessibilityState={{ selected: !!inUse, checked: !!inUse, disabled: off, busy: busyId === row.id }}
        style={({ pressed }) => [rowStyles.pick, item.nested && styles.nested, pressed && rowStyles.pressed, row.disabled && rowStyles.off]}>
        {named ? <ProviderGlyph provider="opencode" size={16} inline /> : null}
        <View style={rowStyles.name}>
          <Text style={[rowStyles.label, inUse && rowStyles.labelOn]} numberOfLines={2}>{item.label}</Text>
          {named ? <Text style={styles.sample} numberOfLines={1}>{row.offer.provider_name}</Text> : null}
        </View>
        <Pay offer={row.offer} />
        {busyId === row.id ? <ActivityIndicator size="small" color={theme.tokens.accent.base} />
          : inUse ? <Icon name="Check" size={18} color={theme.tokens.accent.base} /> : null}
      </Pressable>
      <FavoriteStar on={!!starred.length} label={item.label} onPress={() => (starred.length ? starred : [row]).forEach((route) => toggle(route.id))} />
    </View>;
  };

  return <View style={styles.root}>
    {filtered ? <ScrollView horizontal style={styles.filters} contentContainerStyle={styles.filtersContent} showsHorizontalScrollIndicator={false} keyboardShouldPersistTaps="handled"
      accessibilityLabel={m.model_picker_filters()}>
      {filters.map(({ id, name, count }) => {
        const on = id === filter;
        const label = id === OFFER_ALL ? m.model_picker_all() : id === OFFER_FREE ? m.model_picker_free() : name;
        return <Pressable key={id} onPress={() => { if (!on) choose(id); }} hitSlop={HIT} accessibilityRole="button" accessibilityLabel={`${label}, ${count}`} accessibilityState={{ selected: on }}
          style={({ pressed }) => [styles.filter, on && styles.filterOn, pressed && rowStyles.pressed]}>
          <Text style={[styles.filterText, on && styles.filterTextOn]}>{label}</Text>
          <Text style={[styles.filterCount, on && styles.filterTextOn]}>{count}</Text>
        </Pressable>;
      })}
    </ScrollView> : null}
    {data.length ? <LegendList style={styles.list} contentContainerStyle={styles.listContent} data={data} keyExtractor={(item) => item.key} renderItem={renderItem}
      getItemType={(item) => item.kind} extraData={`${marked ?? current}|${named}|${busyId ?? ''}|${locked}`} estimatedItemSize={54} recycleItems={false} nestedScrollEnabled keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" />
      : <Empty text={m.native_ctl_no_results()} />}
  </View>;
}

/** Por onde usar o modelo escolhido; some quando só um provedor o oferece. */
export function OfferRoutes<R extends Row>({ rows, id, locked = false, confirms = false, onPick }: { rows: R[]; id: string; locked?: boolean;
  /** Tocar no provedor já marcado também escolhe: confirma e fecha a lista. */
  confirms?: boolean; onPick: (row: R) => void }) {
  const routes = offerRoutes(rows, id);
  if (routes.length < 2) return null;
  return <View style={styles.routes} accessibilityRole="radiogroup" accessibilityLabel={m.model_picker_via()}>
    <Text style={styles.routesTitle}>{m.model_picker_via()}</Text>
    <ScrollView horizontal contentContainerStyle={styles.routesContent} showsHorizontalScrollIndicator={false} keyboardShouldPersistTaps="handled">
      {routes.map((row) => {
        const on = row.id === id;
        const name = offerRouteName(row, routes);
        return <Pressable key={row.id} disabled={locked || row.disabled} onPress={() => { if (!on || confirms) { haptic.selection(); onPick(row as R); } }} accessibilityRole="radio"
          accessibilityLabel={[name, payText(row.offer)].filter(Boolean).join(', ')} accessibilityState={{ selected: on, checked: on, disabled: locked || !!row.disabled }}
          style={({ pressed }) => [styles.route, on && styles.routeOn, (pressed || locked) && rowStyles.pressed]}>
          <Text style={[styles.filterText, on && rowStyles.labelOn]} numberOfLines={1}>{name}</Text>
          <Pay offer={row.offer} strong={on} />
        </Pressable>;
      })}
    </ScrollView>
    {routes.some((row) => offerPay(row.offer) === 'usd') ? <Text style={styles.sample}>{m.model_picker_price_note()}</Text> : null}
  </View>;
}

const HIT = { top: 6, bottom: 6 };

const styles = StyleSheet.create((theme) => ({
  root: { flex: 1, minHeight: 0 },
  filters: { flexGrow: 0, marginBottom: theme.base.space[2] },
  filtersContent: { gap: theme.base.space[1.5], paddingRight: theme.base.space[4] },
  filter: { height: 32, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  filterOn: { backgroundColor: theme.tokens.accent.press },
  filterText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  filterTextOn: { color: theme.ink.onAccent },
  filterCount: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  list: { flex: 1, minHeight: 0 },
  listContent: { paddingBottom: theme.base.space[4] },
  title: { paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1.5], fontSize: theme.base.text.xxs,
    fontWeight: theme.base.weight.semibold, color: theme.tokens.text.secondary },
  family: { paddingLeft: theme.base.space[3], paddingRight: theme.base.space[4] },
  nested: { paddingLeft: theme.base.space[8] },
  sample: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  pay: { flexShrink: 0, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  none: { alignItems: 'center', gap: theme.base.space[1] },
  link: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[4] },
  linkText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.accent.base },
  routes: { gap: theme.base.space[1.5] },
  routesTitle: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.secondary },
  routesContent: { gap: theme.base.space[2] },
  route: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.lg, borderWidth: 1.5, borderColor: 'transparent', backgroundColor: theme.tokens.fillSubtle },
  routeOn: { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.dim },
}));
