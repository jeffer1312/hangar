import { Pressable, Text } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon, type IconName } from '../../ui/Icon';

export function SolidButton({ label, icon, onPress, disabled = false, primary = false, grow = false }: {
  label: string; icon?: IconName; onPress: () => void; disabled?: boolean; primary?: boolean; grow?: boolean;
}) {
  const { theme } = useUnistyles();
  const ink = primary ? theme.ink.onAccent : theme.tokens.text.primary;
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} disabled={disabled} onPress={onPress}
    style={({ pressed }) => [styles.button, grow && styles.grow, primary && styles.primary, pressed && styles.pressed, disabled && styles.disabled]}>
    {icon ? <Icon name={icon} size={16} color={ink} /> : null}
    <Text numberOfLines={1} style={[styles.text, { color: ink }]}>{label}</Text>
  </Pressable>;
}

export function LinkButton({ label, onPress, disabled = false }: { label: string; onPress: () => void; disabled?: boolean }) {
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} disabled={disabled} onPress={onPress} style={[styles.link, disabled && styles.disabled]}>
    <Text style={styles.linkText}>{label}</Text>
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  link: { minHeight: 44, minWidth: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  linkText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.accent.base },
  button: { minHeight: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.md, borderCurve: 'continuous', backgroundColor: theme.tokens.fillSubtle },
  primary: { backgroundColor: theme.tokens.accent.press },
  grow: { flex: 1, minWidth: 0 },
  pressed: { opacity: 0.8 },
  disabled: { opacity: 0.5 },
  text: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
