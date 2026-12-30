import type { ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';

export function DemoButton({ label, onPress, kind = 'outline', icon }: {
  label: string; onPress: () => void; kind?: 'primary' | 'outline' | 'link'; icon?: IconName;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const color = kind === 'primary' ? theme.ink.onAction : kind === 'link' ? c.accentText : c.text;
  return <Pressable accessibilityRole="button" accessibilityLabel={label} onPress={() => { haptic.selection(); onPress(); }}
    style={[styles.button, kind === 'primary' ? { backgroundColor: theme.tokens.accent.base } : kind === 'outline' ? [styles.outline, { borderColor: c.borderStrong }] : styles.link]}>
    {icon ? <Icon name={icon} size={18} color={color} /> : null}
    <Text style={[styles.label, kind === 'link' && styles.linkLabel, { color }]}>{label}</Text>
  </Pressable>;
}

/** Passo numerado; `done` troca o número pelo visto. */
export function Step({ n, done = false, title, text, children }: { n: number; done?: boolean; title: string; text?: string; children?: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={styles.step}>
    <View style={[styles.mark, { backgroundColor: c.accentDim }]}>
      {done ? <Icon name="Check" size={15} color={theme.tokens.status.success} /> : <Text style={[styles.number, { color: c.accentText }]}>{n}</Text>}
    </View>
    <View style={styles.stepBody}>
      <Text style={[styles.stepTitle, { color: c.text }]}>{title}</Text>
      {text ? <Text style={[styles.stepText, { color: c.muted }]}>{text}</Text> : null}
      {children}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  button: { alignSelf: 'stretch', minHeight: 48, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.md },
  outline: { borderWidth: 1 },
  link: { minHeight: 44 },
  label: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, textAlign: 'center' },
  linkLabel: { fontSize: theme.base.text.sm },
  step: { flexDirection: 'row', gap: theme.base.space[3] },
  mark: { width: 26, height: 26, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  number: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold },
  stepBody: { flex: 1, minWidth: 0, gap: theme.base.space[1] },
  stepTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  stepText: { fontSize: theme.base.text.sm, lineHeight: 21 },
}));
