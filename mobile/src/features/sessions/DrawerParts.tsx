import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '../../paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import { initials } from './drawerMenu';

// Peças da gaveta sem dados nem stores: a animação da novidade usa as mesmas.

/** Linha de destino da gaveta; `current` é o lugar onde a pessoa está. */
export function DrawerItem({ icon, label, onPress, sub, right, current }: {
  icon: IconName; label: string; onPress?: () => void; sub?: string; right?: string; current?: boolean;
}) {
  const { theme } = useUnistyles();
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={sub ? `${label}, ${sub}` : label}
      accessibilityState={current ? { selected: true } : undefined}
      style={({ pressed }) => [styles.item, current && { backgroundColor: theme.tokens.accent.dim }, pressed && styles.pressed]}>
      <Icon name={icon} size={22} color={current ? theme.tokens.accent.base : theme.tokens.text.primary} />
      <View style={styles.itemText}>
        <Text style={[styles.itemLabel, current && styles.itemCurrent]} numberOfLines={1}>{label}</Text>
        {sub ? <Text style={styles.sub} numberOfLines={1}>{sub}</Text> : null}
      </View>
      {right ? <Text style={styles.right}>{right}</Text> : null}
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
          {name ? <Text style={styles.avatarText} maxFontSizeMultiplier={1.2}>{initials(name)}</Text> : <Icon name="CircleUser" size={22} color={theme.tokens.text.primary} />}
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
  right: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted, fontVariant: ['tabular-nums'] },
  account: { flex: 1, minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderRadius: theme.base.radius.lg, paddingHorizontal: theme.base.space[1] },
  avatar: { width: 44, height: 44, borderRadius: theme.base.radius.full, borderWidth: 2, padding: theme.base.space[0.5] },
  avatarFill: { flex: 1, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  avatarText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary },
  accountName: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
}));
