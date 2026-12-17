import type { ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { useSettingsColors } from './colors';
import { SettingsGlyph } from './SettingsSeal';
import { SETTINGS_PAGES, settingsListColor, type SettingsPageId } from './settingsPages';

export function SettingsGroupButton({ title, expanded, count, onPress, dot }: {
  title: string; expanded: boolean; count: number; onPress: () => void; dot?: { color: string; label: string };
}) {
  const c = useSettingsColors();
  return (
    <Pressable accessibilityRole="button" accessibilityState={{ expanded }} onPress={onPress}
      accessibilityLabel={dot ? `${title}, ${dot.label}` : title}
      style={({ pressed }) => [styles.toggle, pressed && { backgroundColor: c.hover }]}>
      <Icon name={expanded ? 'ChevronDown' : 'ChevronRight'} size={16} color={c.muted} />
      <Text style={[styles.toggleText, { color: c.text }]}>{title}</Text>
      {dot ? <View style={[styles.dot, { backgroundColor: dot.color }]} /> : null}
      <Text style={[styles.count, { color: c.muted }]}>{count}</Text>
    </Pressable>
  );
}

export function SettingsMenuGroup({ title, right }: { title: string; right?: ReactNode }) {
  const c = useSettingsColors();
  return (
    <View style={styles.group}>
      <Text style={[styles.groupText, { color: c.faint }]} accessibilityRole="header">{title}</Text>
      {right}
    </View>
  );
}

/**
 * Item da navegação: o símbolo da página na cor da área e o nome, sem caixa; o toque é o realce. `dot` é o ponto de estado
 * na própria linha (cor e o que ele diz ao leitor de tela).
 */
export function SettingsMenuItem({ page, label, badge, dot, onPress }: {
  page?: SettingsPageId; label: string; badge?: string; dot?: { color: string; label: string }; onPress: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return (
    <Pressable
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={[label, dot?.label, badge].filter(Boolean).join(', ')}
      style={({ pressed }) => [styles.item, pressed && { backgroundColor: c.hover }]}
    >
      {page ? <SettingsGlyph glyph={SETTINGS_PAGES[page].glyph} size={20} color={settingsListColor(SETTINGS_PAGES[page].area, c.dark)} /> : null}
      <Text style={[styles.itemText, { color: c.muted }]}>{label}</Text>
      {dot ? <View style={[styles.dot, { backgroundColor: dot.color }]} /> : null}
      {badge ? <Text style={[styles.badge, { color: theme.tokens.text.inverse, backgroundColor: c.accentText }]}>{badge}</Text> : null}
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  toggle: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], padding: theme.base.space[2], borderRadius: theme.base.radius.sm },
  count: { fontSize: theme.base.text.xs },
  toggleText: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  group: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1.5] },
  groupText: { flex: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  item: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1.5], borderRadius: theme.base.radius.sm },
  itemText: { flex: 1, fontSize: theme.base.text.sm },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  badge: { ...theme.type.badge, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full, overflow: 'hidden' },
}));
