import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import { initials } from './drawerMenu';

// Peças da gaveta sem dados nem stores: a animação da novidade usa as mesmas.

/** Linha de destino da gaveta; `current` é o lugar onde a pessoa está. */
export function DrawerItem({ icon, label, onPress, sub, right, badge, current }: {
  icon: IconName; label: string; onPress?: () => void; sub?: string; right?: string; badge?: string; current?: boolean;
}) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={[label, right, sub, badge].filter(Boolean).join(', ')}
      accessibilityState={current ? { selected: true } : undefined}
      style={({ pressed }) => [styles.item, current && { backgroundColor: theme.tokens.accent.dim }, pressed && styles.pressed]}>
      <Icon name={icon} size={22} color={current ? theme.tokens.accent.base : theme.tokens.text.primary} />
      <View style={styles.itemText}>
        <Text style={[styles.itemLabel, current && styles.itemCurrent]} numberOfLines={1}>{label}</Text>
        {sub ? <Text style={styles.sub} numberOfLines={1}>{sub}</Text> : null}
      </View>
      {right ? <Text style={styles.right} maxFontSizeMultiplier={1.3}>{right}</Text> : null}
      {badge ? <View style={[styles.badge, { backgroundColor: theme.tokens.accent.base }]}>
        <Text style={[styles.badgeText, { color: theme.tokens.text.inverse }]} maxFontSizeMultiplier={1.3}>{badge}</Text>
      </View> : null}
    </Pressable>
  );
}

/** Rodapé com quem entrou no Hangar Connect; sem login, o convite para entrar. */
export function ConnectFooter({ name, email, onPress }: { name: string | null; email: string | null; onPress?: () => void }) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} accessibilityRole="button"
      accessibilityLabel={name ? [m.connect_title(), name, email].filter(Boolean).join(', ') : `${m.connect_title()}, ${m.drawer_connect_sign_in()}`}
      style={({ pressed }) => [styles.account, pressed && styles.pressed]}>
      <View style={[styles.avatar, { borderColor: name ? theme.tokens.accent.base : theme.tokens.border.subtle }]}>
        <View style={[styles.avatarFill, { backgroundColor: name ? theme.tokens.accent.dim : 'transparent' }]}>
          {name && initials(name) ? <Text style={styles.avatarText} maxFontSizeMultiplier={1.2}>{initials(name)}</Text> : <Icon name="CircleUser" size={22} color={theme.tokens.text.primary} />}
        </View>
      </View>
      <View style={styles.itemText}>
        <Text style={styles.accountName} numberOfLines={1}>{name ?? m.connect_title()}</Text>
        <Text style={styles.sub} numberOfLines={1}>{name ? email ?? m.connect_title() : m.drawer_connect_sign_in()}</Text>
      </View>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  item: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4], paddingHorizontal: theme.base.space[5], paddingVertical: theme.base.space[1], borderRadius: theme.base.radius.full },
  pressed: { backgroundColor: superficie(theme, 0.6) },
  itemText: { flex: 1, minWidth: 0 },
  itemLabel: { fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  itemCurrent: { fontWeight: theme.base.weight.semibold },
  sub: { ...theme.type.caption, color: theme.tokens.text.muted },
  badge: { minWidth: 22, minHeight: 22, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[1.5], alignItems: 'center', justifyContent: 'center' },
  badgeText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] },
  right: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted, fontVariant: ['tabular-nums'] },
  account: { flex: 1, minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderRadius: theme.base.radius.lg, paddingHorizontal: theme.base.space[1] },
  avatar: { width: 44, height: 44, borderRadius: theme.base.radius.full, borderWidth: 2, padding: theme.base.space[0.5] },
  avatarFill: { flex: 1, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  avatarText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary },
  accountName: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
}));

/** A linha dos recentes, na gaveta, usa o mesmo visual. */
export const partStyles = styles;
