import { Pressable, Text } from 'react-native';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useSettingsColors, withAlpha } from '../config/colors';
import { Reveal, useAccentRamp } from './Stage';

export type ButtonLook = 'off' | 'accent' | 'busy' | 'plain' | 'done';

/** O botão cheio do mock: o fundo troca de tom por baixo do rótulo. `named`: o rótulo leva um nome de tamanho livre, que fica numa linha só e troca sumindo. */
export function MainButton({ label, look, onPress, compact = false, named = false }: { label: string; look: ButtonLook; onPress?: () => void; compact?: boolean; named?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const ramp = useAccentRamp();
  const still = useReducedMotion();
  const success = theme.tokens.status.success;
  const color = look === 'off' ? c.faint : look === 'accent' ? theme.ink.onAction : look === 'busy' ? c.accentText : look === 'done' ? success : theme.tokens.text.inverse;
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled: !onPress, busy: look === 'busy' }} disabled={!onPress} onPress={onPress}
    style={({ pressed }) => [styles.button, compact && styles.compact, { backgroundColor: theme.tokens.fillSubtle, transform: [{ scale: pressed ? 0.97 : 1 }] }]}>
    <Reveal on={look === 'accent'} from={1} style={StyleSheet.absoluteFill}><LinearGradient colors={ramp} style={styles.flex} /></Reveal>
    <Reveal on={look === 'busy'} from={1} style={[StyleSheet.absoluteFill, { backgroundColor: c.accentDim }]} />
    <Reveal on={look === 'plain'} from={1} style={[StyleSheet.absoluteFill, { backgroundColor: theme.tokens.text.primary }]} />
    <Reveal on={look === 'done'} from={1} style={[StyleSheet.absoluteFill, { backgroundColor: withAlpha(success, 0.18) }]} />
    {named ? <Animated.Text key={label} entering={still ? undefined : FadeIn.duration(250)} numberOfLines={1} ellipsizeMode="middle" style={[styles.buttonText, { color }]}>{label}</Animated.Text>
      : <Text style={[styles.buttonText, { color }]}>{label}</Text>}
  </Pressable>;
}

export function GhostButton({ label, onPress, disabled = false }: { label: string; onPress: () => void; disabled?: boolean }) {
  const c = useSettingsColors();
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} disabled={disabled} onPress={onPress}
    style={({ pressed }) => [styles.ghost, { borderColor: c.borderStrong, opacity: disabled ? 0.35 : 1 }, pressed && { backgroundColor: c.hover }]}>
    <Text style={[styles.ghostText, { color: c.text }]}>{label}</Text>
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  button: { flex: 1.4, minHeight: 50, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.md, borderCurve: 'continuous', overflow: 'hidden' },
  compact: { minHeight: 46 },
  buttonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, textAlign: 'center' },
  ghost: { flex: 1, minHeight: 46, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  ghostText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, textAlign: 'center' },
}));
