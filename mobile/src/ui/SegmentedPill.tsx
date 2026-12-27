import { useEffect } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { haptic } from './haptics';
import { EASE_OUT } from './motion';

export interface Segment { id: string; label: string; count?: number; selected: boolean; disabled?: boolean; hint?: string }

// Faixa de 36: o toque completa os 44.
const HIT = { top: 4, bottom: 4 };

/** Escolha única numa faixa só; o fundo da escolhida desliza até ela. */
export function SegmentedPill({ items, onPick, label, disabled = false, role = 'radio', tone = 'accent' }: {
  items: Segment[]; onPick: (id: string) => void; label?: string; disabled?: boolean; role?: 'radio' | 'tab'; tone?: 'accent' | 'neutral';
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const index = items.findIndex((it) => it.selected);
  const at = useSharedValue(Math.max(0, index));
  useEffect(() => { if (index >= 0) at.value = reduced ? index : withTiming(index, { duration: 240, easing: EASE_OUT }); }, [at, index, reduced]);
  const slide = useAnimatedStyle(() => ({ transform: [{ translateX: `${at.value * 100}%` as const }] }));
  return <View style={styles.track} accessibilityRole={role === 'tab' ? 'tablist' : 'radiogroup'} accessibilityLabel={label}>
    <View style={styles.inner}>
      {index >= 0 ? <Animated.View pointerEvents="none" style={[styles.indicator, { width: `${100 / items.length}%`,
        backgroundColor: tone === 'accent' ? theme.tokens.accent.press : theme.tokens.border.strong }, slide]} /> : null}
      {items.map((it) => {
        const off = disabled || !!it.disabled;
        return <Pressable key={it.id} disabled={off} hitSlop={HIT} onPress={() => {
            if (it.selected) return;
            if (role === 'radio') haptic.selection();
            onPick(it.id);
          }}
          accessibilityRole={role} accessibilityLabel={it.label} accessibilityHint={it.hint} accessibilityValue={it.count === undefined ? undefined : { text: String(it.count) }}
          accessibilityState={role === 'tab' ? { selected: it.selected, disabled: off } : { selected: it.selected, checked: it.selected, disabled: off }}
          style={[styles.segment, off && !it.selected && styles.off]}>
          <Text style={[styles.text, it.selected && { fontWeight: theme.base.weight.semibold, color: tone === 'accent' ? theme.ink.onAccent : theme.tokens.text.primary }]}
            numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.8}>{it.label}{it.count === undefined ? null : ` ${it.count}`}</Text>
        </Pressable>;
      })}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  track: { padding: theme.base.space[1], borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  inner: { flexDirection: 'row' },
  indicator: { position: 'absolute', left: 0, top: 0, bottom: 0, borderRadius: theme.base.radius.full },
  segment: { flex: 1, minWidth: 0, minHeight: 36, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  text: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  off: { opacity: 0.45 },
}));
