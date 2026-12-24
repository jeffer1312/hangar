import { useEffect, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { haptic } from '../ui/haptics';
import { Icon, type IconName } from '../ui/Icon';

export interface ModeTile { id: string; label: string; icon?: IconName; hint?: string; risky?: boolean }

/** Os modos em blocos: um toque troca, e a frase embaixo diz o que o escolhido faz.
 *  O bloco acende no toque e volta ao que valia se `onPick` terminar sem a troca. */
export function ModeTiles({ label, modes, value, disabled = false, onPick }: {
  label: string; modes: ModeTile[]; value: string | null; disabled?: boolean; onPick: (id: string) => unknown;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [pending, setPending] = useState<string | null>(null);
  const turn = useRef(0);
  useEffect(() => () => { turn.current++; }, []);
  const shown = pending ?? value;
  const pick = (id: string) => {
    if (id === shown) return;
    haptic.selection();
    const mine = ++turn.current;
    setPending(id);
    const settle = () => { if (mine === turn.current) setPending(null); };
    void Promise.resolve(onPick(id)).then(settle, settle);
  };
  const hint = modes.find((it) => it.id === shown)?.hint;
  // Três por linha; as que sobram na última dividem a largura.
  const rows = Array.from({ length: Math.ceil(modes.length / 3) }, (_, i) => modes.slice(i * 3, i * 3 + 3));
  return <View style={styles.root}>
    <View style={styles.grid} accessibilityRole="radiogroup" accessibilityLabel={label}>
      {rows.map((row) => <View key={row[0].id} style={styles.row}>{row.map((it) => {
        const on = it.id === shown;
        const color = on ? theme.ink.onAccent : theme.tokens.text.secondary;
        return <Pressable key={it.id} disabled={disabled} onPress={() => pick(it.id)}
          accessibilityRole="radio" accessibilityLabel={it.label} accessibilityHint={it.hint} accessibilityState={{ selected: on, checked: on, disabled }}
          style={({ pressed }) => [styles.tile, { backgroundColor: on ? theme.tokens.accent.press : theme.tokens.fillSubtle }, pressed && styles.pressed, disabled && !on && !pending && styles.off]}>
          <Icon name={it.icon ?? 'Circle'} size={20} color={it.risky && !on ? theme.tokens.status.warning : color} />
          <Text style={[styles.name, { color }]} numberOfLines={2}>{it.label}</Text>
        </Pressable>;
      })}</View>)}
    </View>
    {hint ? <Animated.Text key={shown} entering={reduced ? undefined : FadeIn.duration(200)} style={styles.hint}>{hint}</Animated.Text> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  root: { gap: theme.base.space[3] },
  grid: { gap: theme.base.space[2] },
  row: { flexDirection: 'row', gap: theme.base.space[2] },
  tile: { flex: 1, minWidth: 0, minHeight: 82, justifyContent: 'space-between', gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.lg },
  name: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  hint: { fontSize: theme.base.text.xs, lineHeight: 19, color: theme.tokens.text.secondary },
  pressed: { transform: [{ scale: 0.96 }] },
  off: { opacity: 0.5 },
}));
