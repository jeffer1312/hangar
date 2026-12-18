import { Text, View, useWindowDimensions } from 'react-native';
import Animated, { Extrapolation, interpolate, useAnimatedStyle, useReducedMotion, type SharedValue } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { useSettingsColors } from './colors';

export const VIEWING_COLLAPSE_DISTANCE = 56;

/** Cabeçalho expansível que acompanha a rolagem na thread de UI. */
export function SettingsViewingHeader({ title, meta, dotColor, scrollY }: {
  title: string;
  meta: string;
  dotColor?: string;
  scrollY: SharedValue<number>;
}) {
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const { fontScale } = useWindowDimensions();
  const largeFont = fontScale >= 1.3;

  const anim = useAnimatedStyle(() => {
    const opacity = interpolate(scrollY.value, [0, VIEWING_COLLAPSE_DISTANCE], [1, 0.08], Extrapolation.CLAMP);
    if (reduced) return { opacity };
    const translateY = interpolate(scrollY.value, [0, VIEWING_COLLAPSE_DISTANCE], [0, -10], Extrapolation.CLAMP);
    return { opacity, transform: [{ translateY }] };
  });

  return (
    <Animated.View style={[styles.wrap, largeFont && styles.wrapLarge, anim]}>
      <Text style={[styles.title, { color: c.text }]} accessibilityRole="header">{title}</Text>
      <View style={styles.metaRow}>
        {dotColor ? <View style={[styles.dot, { backgroundColor: dotColor }]} /> : null}
        <Text style={[styles.meta, { color: c.muted }]}>{meta}</Text>
      </View>
    </Animated.View>
  );
}

/** Título compacto na barra de navegação nativa: entra suavemente quando o Viewing Area colapsa. */
export function SettingsCompactHeaderTitle({ title, scrollY }: {
  title: string;
  scrollY: SharedValue<number>;
}) {
  const c = useSettingsColors();
  const reduced = useReducedMotion();

  const anim = useAnimatedStyle(() => {
    const opacity = interpolate(scrollY.value, [34, VIEWING_COLLAPSE_DISTANCE], [0, 1], Extrapolation.CLAMP);
    if (reduced) return { opacity };
    const translateY = interpolate(scrollY.value, [34, VIEWING_COLLAPSE_DISTANCE], [6, 0], Extrapolation.CLAMP);
    return { opacity, transform: [{ translateY }] };
  });

  return (
    <Animated.View
      style={anim}
      accessible={false}
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
    >
      <Text style={[styles.compact, { color: c.text }]} numberOfLines={1}>{title}</Text>
    </Animated.View>
  );
}

const styles = StyleSheet.create((theme) => ({
  wrap: { paddingTop: theme.base.space[3], paddingBottom: theme.base.space[5] },
  wrapLarge: { paddingTop: theme.base.space[2], paddingBottom: theme.base.space[4] },
  title: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, letterSpacing: -0.6 },
  metaRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginTop: theme.base.space[2] },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  meta: { flexShrink: 1, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  compact: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
}));
