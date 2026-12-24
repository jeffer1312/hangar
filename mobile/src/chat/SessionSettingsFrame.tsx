import type { ReactNode } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { Icon, type IconName } from '../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';

export type SessionSettingsTab = 'model' | 'session' | 'usage';

export function SessionSettingsFrame({ height, title, subtitle, tab, onTab, locked = false, onBack, onClose, children }: {
  height: number;
  title?: string;
  subtitle?: string;
  tab?: SessionSettingsTab;
  onTab?: (tab: SessionSettingsTab) => void;
  /** Pedido em andamento: trocar de aba perderia a resposta dele. */
  locked?: boolean;
  onBack?: () => void;
  onClose: () => void;
  children: ReactNode;
}) {
  return <View testID="session-settings-sheet" style={[styles.frame, { height }]}>
    <View style={styles.header}>
      {tab ? <View style={styles.tabs}>
        {([
          ['model', m.composer_modelo()], ['session', m.native_usage_card_session()], ['usage', m.live_voice_action_usage_label()],
        ] as const).map(([key, label]) => <Pressable key={key} onPress={() => onTab?.(key)} disabled={locked} accessibilityRole="tab"
          accessibilityLabel={label} accessibilityState={{ selected: tab === key, disabled: locked }} hitSlop={{ top: 4, bottom: 4 }} style={[styles.tab, tab === key && styles.tabSelected]}>
          <Text style={[styles.tabText, tab === key && styles.tabTextSelected]}>{label}</Text>
        </Pressable>)}
      </View> : <>
      {onBack ? <Pressable accessibilityRole="button" accessibilityLabel={m.comum_voltar()} onPress={onBack} style={({ pressed }) => [styles.headerAction, pressed && styles.pressed]}>
        <Icon name="ChevronLeft" size={20} />
      </Pressable> : null}
      <View style={styles.grow}>
        <Text style={styles.title} accessibilityRole="header">{title}</Text>
        {subtitle ? <Text style={styles.subtitle}>{subtitle}</Text> : null}
      </View>
      </>}
      <Pressable accessibilityRole="button" accessibilityLabel={m.native_close()} onPress={onClose} style={({ pressed }) => [styles.headerAction, pressed && styles.pressed]}>
        <Icon name="X" size={20} />
      </Pressable>
    </View>
    <View style={styles.body}>{children}</View>
  </View>;
}

export function SessionSettingsContent({ title, children }: { title?: string; children: ReactNode }) {
  return <ScrollView contentContainerStyle={styles.content} nestedScrollEnabled keyboardShouldPersistTaps="handled">
    {title ? <Text style={styles.sectionTitle} accessibilityRole="header">{title}</Text> : null}
    {children}
  </ScrollView>;
}

export function SessionSettingsLink({ label, value, disabled, icon, onPress }: {
  label: string; value?: string; disabled?: boolean; icon?: IconName; onPress: () => void;
}) {
  return <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={label}
    accessibilityValue={value ? { text: value } : undefined} accessibilityState={{ disabled: !!disabled }}
    style={({ pressed }) => [styles.row, pressed && styles.pressed]}>
    {icon ? <Icon name={icon} size={18} /> : null}
    <Text style={[styles.rowLabel, !value && styles.secondary]}>{label}</Text>
    {value ? <Text style={styles.value}>{value}</Text> : null}
    <Icon name="ChevronRight" size={16} />
  </Pressable>;
}

const styles = StyleSheet.create(theme => ({
  frame: { minHeight: 0, flexShrink: 1 },
  header: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingLeft: theme.base.space[4], paddingRight: theme.base.space[2], paddingBottom: theme.base.space[2] },
  grow: { flex: 1, minWidth: 0 },
  title: { fontSize: theme.base.text.xl, lineHeight: 28, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  subtitle: { marginTop: theme.base.space[0.5], fontSize: theme.base.text.xxs, lineHeight: 16, color: theme.tokens.text.secondary },
  headerAction: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  tabs: { flex: 1, flexDirection: 'row', padding: theme.base.space[0.5], borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.fillSubtle },
  tab: { flex: 1, minHeight: 36, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.sm },
  tabSelected: { backgroundColor: theme.tokens.border.strong },
  tabText: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  tabTextSelected: { color: theme.tokens.text.primary, fontWeight: theme.base.weight.semibold },
  body: { flex: 1, minHeight: 0 },
  content: { padding: theme.base.space[4], gap: theme.base.space[1] },
  sectionTitle: { marginTop: theme.base.space[1], marginBottom: theme.base.space[2], fontSize: theme.base.text.xxs, lineHeight: 18, color: theme.tokens.text.secondary },
  row: { minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], justifyContent: 'space-between' },
  rowLabel: { flex: 1, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  secondary: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  value: { maxWidth: '55%', fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  pressed: { opacity: 0.65 },
}));
