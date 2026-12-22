import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from './colors';

export interface PageAction {
  label: string;
  icon?: IconName;
  onPress: () => void;
  disabled?: boolean;
  /** Ação que apaga algo sem volta: pílula cheia na cor de erro. */
  danger?: boolean;
}

/** Topo do corpo da página: a linha que explica e as pílulas de ação. `title` só onde a barra não mostra o mesmo nome. */
export function PageHeader({ title, subtitle, actions }: { title?: string; subtitle?: string; actions?: PageAction[] }) {
  const c = useSettingsColors();
  return (
    <View style={styles.top}>
      {title || subtitle ? <View style={styles.texts}>
        {title ? <Text style={[styles.title, { color: c.text }]} accessibilityRole="header">{title}</Text> : null}
        {subtitle ? <Text style={[styles.subtitle, { color: c.muted }]}>{subtitle}</Text> : null}
      </View> : null}
      {actions?.length ? (
        <View style={styles.pills}>
          {actions.map((a) => <Pill key={a.label} {...a} />)}
        </View>
      ) : null}
    </View>
  );
}

export function Pill({ label, icon, onPress, disabled = false, danger = false }: PageAction) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const tone = danger ? theme.ink.onAccent : c.text;
  return (
    <Pressable
      onPress={onPress}
      disabled={disabled}
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled }}
      hitSlop={6}
      style={({ pressed }) => [styles.pill, danger ? { borderColor: theme.tokens.status.error, backgroundColor: pressed ? withAlpha(theme.tokens.status.error, 0.8) : theme.tokens.status.error } : { borderColor: c.borderStrong }, { opacity: disabled ? 0.5 : 1 }, !danger && pressed && { backgroundColor: c.hover }]}
    >
      {icon ? <Icon name={icon} size={14} color={tone} /> : null}
      <Text style={[styles.pillText, { color: tone }]} numberOfLines={1}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  top: { gap: theme.base.space[3], paddingHorizontal: theme.base.space[1] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  texts: { gap: theme.base.space[1.5] },
  subtitle: { fontSize: theme.base.text.sm, lineHeight: 20 },
  pills: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  pill: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    height: 32,
    paddingHorizontal: theme.base.space[3],
    borderWidth: 1,
    borderRadius: theme.base.radius.full,
  },
  pillText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
}));
