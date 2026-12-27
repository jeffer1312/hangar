import { Pressable, Text } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors } from '../config/colors';

/** O botão claro de largura inteira das pastas de projetos. */
export function FilledButton({ label, icon, disabled, onPress }: { label: string; icon?: IconName; disabled: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityState={{ disabled }}
      style={({ pressed }) => [styles.button, { backgroundColor: c.text, opacity: disabled ? 0.5 : pressed ? 0.85 : 1 }]}>
      {icon ? <Icon name={icon} size={20} color={theme.tokens.bg.base} /> : null}
      <Text style={[styles.text, { color: theme.tokens.bg.base }]} numberOfLines={1}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  button: { minHeight: 50, borderRadius: theme.base.radius.md, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[4] },
  text: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.medium },
}));
