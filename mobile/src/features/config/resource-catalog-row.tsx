import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { ResourceCatalogItem } from '@hangar/core';
import { useSettingsColors } from './colors';
import * as m from '@hangar/core/src/paraglide/messages';

export function catalogSummary(item: ResourceCatalogItem) {
  const key = ('resource_summary_' + item.name.replaceAll('-', '_')) as keyof typeof m;
  const labels: Partial<Record<string, () => string>> = m as unknown as Record<string, () => string>;
  return Object.hasOwn(labels, key) ? labels[key]!() : item.description;
}

function inactiveLabel(reason: string) {
  switch (reason) {
    case 'orchestration_disabled': return m.native_catalog_orchestration_disabled();
    case 'whatsapp_not_installed': return m.native_catalog_whatsapp_not_installed();
    case 'connect_not_linked': return m.native_catalog_connect_not_linked();
    case 'no_peers_configured': return m.native_catalog_no_peers_configured();
    default: return m.native_catalog_inactive();
  }
}

export function ResourceCatalogRow({ item, expanded }: { item: ResourceCatalogItem; expanded: boolean }) {
  const c = useSettingsColors();
  const inactive = item.inactive_reason;
  const color = inactive ? c.muted : c.text;
  return <View style={[styles.row, { borderColor: c.border }]}>
    <View style={styles.heading}>
      <Text style={[styles.name, { color }]}>{item.name}</Text>
      {inactive && <View style={[styles.status, { backgroundColor: c.inset }]}>
        <Text style={[styles.statusText, { color: c.muted }]}>{inactiveLabel(inactive)}</Text>
      </View>}
    </View>
    <Text style={[styles.description, { color: c.muted }]} numberOfLines={expanded ? undefined : 2}>{catalogSummary(item)}</Text>
    <Text style={[styles.cost, { color }]}>{m.native_catalog_listed()} ≈ {item.catalog}
      {'   ·   '}{item.load === null ? m.native_catalog_variable() : m.native_catalog_used() + ' +' + item.load}</Text>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  row: { borderTopWidth: 1, paddingVertical: theme.base.space[3], gap: theme.base.space[1] },
  heading: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  status: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1], borderRadius: theme.base.radius.sm },
  statusText: { fontSize: theme.base.text.xs },
  description: { fontSize: theme.base.text.sm },
  cost: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
}));
