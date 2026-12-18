import { useEffect, type ReactNode } from 'react';
import { Pressable, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import Animated, { Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { accountMatchRange } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import { useSettingsColors } from './colors';
import { SettingsGlyph, SettingsSeal } from './SettingsSeal';
import { SETTINGS_PAGES, settingsListColor, type SettingsPageId } from './settingsPages';

const PRESS_EASE = Easing.bezier(0.23, 1, 0.32, 1);

export function SettingsGroupButton({ title, expanded, count, onPress, dot }: {
  title: string; expanded: boolean; count: number; onPress: () => void; dot?: { color: string; label: string };
}) {
  const c = useSettingsColors();
  return (
    <Pressable accessibilityRole="button" accessibilityState={{ expanded }} onPress={onPress}
      accessibilityLabel={dot ? `${title}, ${dot.label}` : title}
      style={({ pressed }) => [styles.toggle, pressed && { backgroundColor: c.hover }]}>
      <Icon name={expanded ? 'ChevronDown' : 'ChevronRight'} size={16} color={c.muted} />
      <Text style={[styles.toggleText, { color: c.text }]}>{title}</Text>
      {dot ? <View style={[styles.dot, { backgroundColor: dot.color }]} /> : null}
      <Text style={[styles.count, { color: c.muted }]}>{count}</Text>
    </Pressable>
  );
}

export function SettingsMenuGroup({ title, right }: { title: string; right?: ReactNode }) {
  const c = useSettingsColors();
  return (
    <View style={styles.group}>
      <Text style={[styles.groupText, { color: c.faint }]} accessibilityRole="header">{title}</Text>
      {right}
    </View>
  );
}

/**
 * Item da navegação: o símbolo da página na cor da área e o nome, sem caixa; o toque é o realce. `dot` é o ponto de estado
 * na própria linha (cor e o que ele diz ao leitor de tela).
 */
export function SettingsMenuItem({ page, label, badge, dot, onPress }: {
  page?: SettingsPageId; label: string; badge?: string; dot?: { color: string; label: string }; onPress: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return (
    <Pressable
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={[label, dot?.label, badge].filter(Boolean).join(', ')}
      style={({ pressed }) => [styles.item, pressed && { backgroundColor: c.hover }]}
    >
      {page ? <SettingsGlyph glyph={SETTINGS_PAGES[page].glyph} size={20} color={settingsListColor(SETTINGS_PAGES[page].area, c.dark)} /> : null}
      <Text style={[styles.itemText, { color: c.muted }]}>{label}</Text>
      {dot ? <View style={[styles.dot, { backgroundColor: dot.color }]} /> : null}
      {badge ? <Text style={[styles.badge, { color: theme.tokens.text.inverse, backgroundColor: c.accentText }]}>{badge}</Text> : null}
    </Pressable>
  );
}

/** Cartão agrupado da navegação mobile: acompanha o slider de Solidez sobre o papel de parede. */
export function SettingsCard({ children, style }: { children: ReactNode; style?: StyleProp<ViewStyle> }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return (
    <View style={[styles.card, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }, style]}>
      {children}
    </View>
  );
}

export function SettingsSectionLabel({ title, spaced }: { title: string; spaced?: boolean }) {
  const c = useSettingsColors();
  return (
    <Text
      style={[styles.sectionLabel, spaced && styles.sectionSpaced, { color: c.faint }]}
      accessibilityRole="header"
    >
      {title}
    </Text>
  );
}

function HighlightedText({ text, query, accentDim }: { text: string; query?: string; accentDim: string }) {
  const range = query ? accountMatchRange(text, query) : null;
  if (!range) return <>{text}</>;
  const [start, end] = range;
  return (
    <>
      {text.slice(0, start)}
      <Text style={{ backgroundColor: accentDim }}>{text.slice(start, end)}</Text>
      {text.slice(end)}
    </>
  );
}

function RowChevron({ pressed }: { pressed: boolean }) {
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const shift = useSharedValue(0);
  useEffect(() => {
    shift.value = reduced ? 0 : withTiming(pressed ? 2 : 0, { duration: 120, easing: PRESS_EASE });
  }, [pressed, reduced, shift]);
  const anim = useAnimatedStyle(() => ({ transform: [{ translateX: shift.value }] }));
  return (
    <Animated.View style={anim}>
      <Icon name="ChevronRight" size={16} color={pressed ? c.muted : c.faint} />
    </Animated.View>
  );
}

/** Linha de categoria na tela raiz: selo oficial 36×36, título primário, subtítulo de itens e chevron. */
export function SettingsCategoryRow({ sealPage, title, subtitle, badge, dot, isFirst, onPress }: {
  sealPage: SettingsPageId;
  title: string;
  subtitle?: string;
  badge?: string;
  dot?: { color: string; label: string };
  isFirst?: boolean;
  onPress: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return (
    <View style={styles.rowWrap}>
      {!isFirst ? <View style={[styles.dividerRoot, { backgroundColor: c.border }]} pointerEvents="none" /> : null}
      <Pressable
        onPress={onPress}
        accessibilityRole="button"
        accessibilityLabel={[title, dot?.label, badge].filter(Boolean).join(', ')}
        style={({ pressed }) => [styles.categoryRow, pressed && { backgroundColor: c.hover }]}
      >
        {({ pressed }) => (
          <>
            <SettingsSeal page={sealPage} size={36} />
            <View style={styles.rowText}>
              <Text style={[styles.rowTitle, { color: c.text }]}>{title}</Text>
              {subtitle ? <Text style={[styles.rowSub, { color: c.muted }]} numberOfLines={2}>{subtitle}</Text> : null}
            </View>
            <View style={styles.rowRight}>
              {dot ? <View style={[styles.dot, { backgroundColor: dot.color }]} /> : null}
              {badge ? <Text style={[styles.badge, { color: theme.tokens.text.inverse, backgroundColor: c.accentText }]}>{badge}</Text> : null}
              <RowChevron pressed={pressed} />
            </View>
          </>
        )}
      </Pressable>
    </View>
  );
}

/** Linha de página nas sub-telas e na busca: símbolo oficial 20pt na cor da área, título primário e escopo/grupo. */
export function SettingsPageRow({ page, title, subtitle, highlight, badge, dot, isFirst, index = 0, stagger, onPress }: {
  page: SettingsPageId;
  title: string;
  subtitle?: string;
  highlight?: string;
  badge?: string;
  dot?: { color: string; label: string };
  isFirst?: boolean;
  index?: number;
  stagger?: boolean;
  onPress: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const shouldStagger = Boolean(stagger && !reduced);
  const opacity = useSharedValue(shouldStagger ? 0 : 1);
  const offset = useSharedValue(shouldStagger ? 6 : 0);

  useEffect(() => {
    if (!shouldStagger) return;
    const delay = Math.min(index, 5) * 28;
    opacity.value = withDelay(delay, withTiming(1, { duration: 180, easing: PRESS_EASE }));
    offset.value = withDelay(delay, withTiming(0, { duration: 180, easing: PRESS_EASE }));
  }, [index, offset, opacity, shouldStagger]);

  const enterStyle = useAnimatedStyle(() => ({
    opacity: opacity.value,
    transform: [{ translateY: offset.value }],
  }));

  return (
    <Animated.View style={[styles.rowWrap, shouldStagger && enterStyle]}>
      {!isFirst ? <View style={[styles.dividerSub, { backgroundColor: c.border }]} pointerEvents="none" /> : null}
      <Pressable
        onPress={onPress}
        accessibilityRole="button"
        accessibilityLabel={[title, dot?.label, badge].filter(Boolean).join(', ')}
        style={({ pressed }) => [styles.pageRow, pressed && { backgroundColor: c.hover }]}
      >
        {({ pressed }) => (
          <>
            <View style={styles.glyphBox}>
              <SettingsGlyph glyph={SETTINGS_PAGES[page].glyph} size={20} color={settingsListColor(SETTINGS_PAGES[page].area, c.dark)} />
            </View>
            <View style={styles.rowText}>
              <Text style={[styles.rowTitle, { color: c.text }]}>
                <HighlightedText text={title} query={highlight} accentDim={c.accentDim} />
              </Text>
              {subtitle ? (
                <Text style={[styles.rowSub, { color: c.muted }]} numberOfLines={1}>
                  <HighlightedText text={subtitle} query={highlight} accentDim={c.accentDim} />
                </Text>
              ) : null}
            </View>
            <View style={styles.rowRight}>
              {dot ? <View style={[styles.dot, { backgroundColor: dot.color }]} /> : null}
              {badge ? <Text style={[styles.badge, { color: theme.tokens.text.inverse, backgroundColor: c.accentText }]}>{badge}</Text> : null}
              <RowChevron pressed={pressed} />
            </View>
          </>
        )}
      </Pressable>
    </Animated.View>
  );
}

const styles = StyleSheet.create((theme) => ({
  toggle: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], padding: theme.base.space[2], borderRadius: theme.base.radius.sm },
  count: { fontSize: theme.base.text.xs },
  toggleText: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  group: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1.5] },
  groupText: { flex: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  item: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1.5], borderRadius: theme.base.radius.sm },
  itemText: { flex: 1, fontSize: theme.base.text.sm },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  badge: { ...theme.type.badge, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full, overflow: 'hidden' },
  card: { borderRadius: theme.base.radius.lg, borderWidth: 1, overflow: 'hidden' },
  sectionLabel: {
    fontSize: theme.base.text.xxxs,
    fontWeight: theme.base.weight.semibold,
    textTransform: 'uppercase',
    letterSpacing: 0.6,
    paddingHorizontal: theme.base.space[4],
    paddingBottom: theme.base.space[2],
  },
  sectionSpaced: { marginTop: theme.base.space[6] },
  rowWrap: { position: 'relative' },
  dividerRoot: { position: 'absolute', top: 0, left: 64, right: 16, height: 1 },
  dividerSub: { position: 'absolute', top: 0, left: 52, right: 16, height: 1 },
  categoryRow: {
    minHeight: 64,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
  },
  pageRow: {
    minHeight: 56,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
  },
  glyphBox: { width: 24, height: 24, alignItems: 'center', justifyContent: 'center' },
  rowText: { flex: 1, minWidth: 0 },
  rowTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  rowSub: { fontSize: theme.base.text.xs, marginTop: theme.base.space[1] },
  rowRight: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
}));
