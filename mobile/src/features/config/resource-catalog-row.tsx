import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { ResourceCatalogItem } from '@hangar/core';
import { useSettingsColors } from './colors';
import * as m from '../../paraglide/messages';

export function catalogSummary(item: ResourceCatalogItem) {
  const key = ('resource_summary_' + item.name.replaceAll('-', '_')) as keyof typeof m;
  const labels: Partial<Record<string, () => string>> = m as unknown as Record<string, () => string>;
  return Object.hasOwn(labels, key) ? labels[key]!() : item.description;
}

export function ResourceCatalogRow({ item, expanded }: { item: ResourceCatalogItem; expanded: boolean }) {
  const c = useSettingsColors();
  return <View style={[styles.row, { borderColor: c.border }]}>
    <Text style={[styles.name, { color: c.text }]}>{item.name}</Text>
    <Text style={[styles.description, { color: c.muted }]} numberOfLines={expanded ? undefined : 2}>{catalogSummary(item)}</Text>
    <Text style={[styles.cost, { color: c.text }]}>{m.native_catalog_listed()} ≈ {item.catalog}
      {'   ·   '}{item.load === null ? m.native_catalog_variable() : m.native_catalog_used() + ' +' + item.load}</Text>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  row: { borderTopWidth: 1, paddingVertical: theme.base.space[3], gap: theme.base.space[1] },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  description: { fontSize: theme.base.text.sm },
  cost: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
}));
