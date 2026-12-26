import { useMemo, useState } from 'react';
import { Pressable, Text, TextInput, View, type StyleProp, type ViewStyle } from 'react-native';
import { LegendList } from '@legendapp/list/react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { offeredRows, offerRoutes, openCodeModelEntries, type OpenCodeModelEntry, type OpenCodeModelRow } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useModelFavorites } from '../../stores/modelFavorites';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { OfferRoutes, OpenCodeOffers } from './OpenCodeOffers';

/** `style` dá a altura: a lista é virtual e pode ter centenas de modelos. `items` precisa ser estável entre os desenhos. */
export function OpenCodeModelList({ items, onPick, style }: {
  items: OpenCodeModelRow[];
  /** `settled`: não falta escolher por qual provedor usar o modelo. */
  onPick: (id: string, settled: boolean) => void; style: StyleProp<ViewStyle>;
}) {
  const { theme } = useUnistyles();
  const [query, setQuery] = useState('');
  const { ids: favorites, toggle } = useModelFavorites();
  const offered = useMemo(() => offeredRows(items), [items]);
  const entries = useMemo(() => openCodeModelEntries(offered ? items.filter((row) => !row.id) : items, favorites, query, m.native_picker_favorites()), [items, offered, favorites, query]);
  const chosen = offered?.find((row) => row.selected);
  const renderEntry = ({ item: entry }: { item: OpenCodeModelEntry }) => {
    if (entry.kind === 'title') return <Text style={styles.title} accessibilityRole="header" numberOfLines={1}>{entry.title}</Text>;
    const { row, favorite, inFavorites } = entry;
    return <View style={[styles.row, row.selected && styles.selected]}>
      <Pressable onPress={() => onPick(row.id, true)} accessibilityRole="radio"
        accessibilityLabel={[row.label, row.provider, row.free ? m.model_picker_free() : null].filter(Boolean).join(', ')}
        accessibilityState={{ selected: !!row.selected, checked: !!row.selected }}
        style={({ pressed }) => [styles.pick, pressed && styles.pressed]}>
        <Text style={styles.name} numberOfLines={1}>{row.label}</Text>
        {row.free ? <Text style={styles.free}>{m.model_picker_free()}</Text> : null}
        {row.selected ? <Icon name="Check" size={16} color={theme.tokens.accent.base} /> : null}
        {inFavorites ? <Text style={styles.provider} numberOfLines={1}>{row.provider}</Text> : null}
      </Pressable>
      {row.provider ? <Pressable onPress={() => { haptic.selection(); toggle(row.id); }} style={styles.star} accessibilityRole="button"
        accessibilityLabel={`${favorite ? m.native_picker_unfavorite() : m.native_picker_favorite()}: ${row.label}`}>
        <Icon name="Star" size={18} filled={favorite} color={favorite ? theme.tokens.status.warning : theme.tokens.text.muted} />
      </Pressable> : null}
    </View>;
  };
  return <View style={style}>
    <View style={styles.search}>
      <Icon name="Search" size={14} color={theme.tokens.text.muted} />
      <TextInput value={query} onChangeText={setQuery} placeholder={m.model_picker_search()}
        accessibilityLabel={m.model_picker_search()} placeholderTextColor={theme.tokens.text.muted}
        autoCorrect={false} autoCapitalize="none" returnKeyType="search" style={styles.searchInput} />
    </View>
    {offered ? <>
      <OpenCodeOffers rows={offered} query={query} filtered isOn={(row) => !!row.selected} onPick={(row) => onPick(row.id, !!row.selected || offerRoutes(offered, row.id).length < 2)} head={entries} renderExtra={(entry) => renderEntry({ item: entry })} />
      {chosen ? <OfferRoutes rows={offered} id={chosen.id} confirms onPick={(row) => onPick(row.id, true)} /> : null}
    </> : entries.length ? <LegendList style={styles.list} data={entries} keyExtractor={(entry) => entry.key} renderItem={renderEntry}
      getItemType={(entry) => entry.kind} estimatedItemSize={48} recycleItems={false} nestedScrollEnabled keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" />
      : <Text style={styles.empty}>{query.trim() ? m.native_ctl_no_results() : m.comum_nenhum_modelo()}</Text>}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  search: { height: 44, marginBottom: theme.base.space[1], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.fillSubtle },
  searchInput: { flex: 1, padding: 0, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  list: { flex: 1, minHeight: 0 },
  title: { paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1], fontSize: theme.base.text.xxs,
    fontWeight: theme.base.weight.semibold, color: theme.tokens.text.muted },
  row: { minHeight: 48, flexDirection: 'row', alignItems: 'center', borderRadius: theme.base.radius.sm },
  selected: { backgroundColor: theme.tokens.accent.dim },
  pick: { flex: 1, minWidth: 0, minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingLeft: theme.base.space[2] },
  pressed: { opacity: 0.6 },
  name: { flexShrink: 1, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  free: { paddingHorizontal: theme.base.space[1.5], borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default,
    fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  provider: { flexShrink: 1, maxWidth: '40%', marginLeft: 'auto', fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  star: { width: 44, minHeight: 48, alignItems: 'center', justifyContent: 'center' },
  empty: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[4], fontSize: theme.base.text.xxs, textAlign: 'center', color: theme.tokens.text.muted },
}));
