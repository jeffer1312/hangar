import { useRef, useState } from 'react';
import { Platform, Pressable, ScrollView, Text, View, useWindowDimensions, type LayoutChangeEvent, type NativeScrollEvent, type NativeSyntheticEvent } from 'react-native';
import { useHeaderHeight } from 'expo-router/react-navigation';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';
import { useSettingsColors } from './colors';
import { compactSections, SECTIONS, visibleSection, type SectionKey, type SectionOffsets } from './appearanceSections';

const labels: Record<SectionKey, () => string> = {
  theme: m.config_tema_curto,
  color: m.native_settings_color,
  background: m.native_settings_background_group,
  reading: m.native_settings_reading_group,
  text: m.native_settings_text_group,
  conversation: m.native_settings_conversation_group,
  list: m.row_options_title,
  tablet: m.tablet_landscape,
};

type TabProps = {
  current: SectionKey;
  compact: boolean;
  onPick: (key: SectionKey) => void;
  onExpand: () => void;
};

export function AppearanceTabs({ current, compact, onPick, onExpand }: TabProps) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(0);
  const { fontScale } = useWindowDimensions();
  const narrow = width > 0 && width < 340 * fontScale;
  const rows = compact ? [compactSections(current, narrow)] : [SECTIONS.slice(0, 5), SECTIONS.slice(5)];
  return (
    <View style={[styles.bar, { borderColor: c.border, backgroundColor: superficie(theme, 0.98) }]}
      onLayout={e => setWidth(e.nativeEvent.layout.width)}>
      {rows.map((keys, row) => (
        <View key={row} style={[styles.row, !compact && styles.wrap]}>
          {keys.map(key => {
            const on = key === current;
            return (
              <Pressable key={key} accessibilityRole="tab" accessibilityState={{ selected: on }}
                onPress={() => onPick(key)} style={({ pressed }) => [
                  styles.tab, compact && styles.shrink,
                  { backgroundColor: on ? c.accentDim : pressed ? c.hover : 'transparent' },
                ]}>
                <Text style={[styles.name, { color: on ? c.accentText : c.muted }, on && styles.selected]}>{labels[key]()}</Text>
              </Pressable>
            );
          })}
          {compact ? (
            <Pressable accessibilityRole="button" accessibilityLabel={m.config_aparencia_show_sections()} onPress={onExpand}
              style={({ pressed }) => [styles.expand, { borderLeftColor: c.border }, pressed && { backgroundColor: c.hover }]}>
              <Icon name="ChevronDown" size={16} color={c.muted} />
            </Pressable>
          ) : null}
        </View>
      ))}
    </View>
  );
}

export function useAppearanceSections() {
  const header = useHeaderHeight();
  const { theme } = useUnistyles();
  const window = useWindowDimensions();
  const safe = useSafeAreaInsets();
  const reduced = useReducedMotion();
  const scroll = useRef<ScrollView>(null);
  const offsets = useRef<SectionOffsets>({});
  const headerInset = Platform.OS === 'ios' ? header : 0;
  const gap = theme.base.space[3];
  const bar = useRef({ bottom: Infinity, height: 44 + theme.base.space[0.5] * 2 + 2 });
  const last = useRef({ top: 0, atEnd: false });
  const tabletHeight = useRef(0);
  const [current, setCurrent] = useState<SectionKey>('theme');
  const [pinned, setPinned] = useState(false);
  const [expanded, setExpanded] = useState(false);

  function update() {
    const { top, atEnd } = last.current;
    const { bottom, height } = bar.current;
    const fixed = top + height >= bottom;
    const active = visibleSection(offsets.current, top + height + gap, atEnd);
    if (fixed !== pinned) setPinned(fixed);
    if (active !== current) setCurrent(active);
  }

  function onScroll({ nativeEvent: e }: NativeSyntheticEvent<NativeScrollEvent>) {
    const top = Math.max(0, e.contentOffset.y + headerInset);
    const atEnd = top > 0 && e.contentOffset.y + e.layoutMeasurement.height >= e.contentSize.height + e.contentInset.bottom - 1;
    if (expanded && Math.abs(top - last.current.top) > 1) setExpanded(false);
    last.current = { top, atEnd };
    update();
  }

  const at = (key: SectionKey) => ({ nativeEvent: { layout } }: LayoutChangeEvent) => {
    offsets.current[key] = layout.y;
    if (key === 'tablet') tabletHeight.current = layout.height;
    update();
  };

  function jump(key: SectionKey) {
    const y = offsets.current[key];
    if (y === undefined) return;
    setExpanded(false);
    setCurrent(key);
    // Com a rolagem além da borda permitida no iOS, alinhar um cartão curto ao topo deixaria um vazio embaixo.
    const available = window.height - header - safe.bottom - bar.current.height - gap;
    if (key === 'tablet' && tabletHeight.current + theme.base.space[8] <= available) {
      scroll.current?.scrollToEnd({ animated: !reduced });
    } else {
      scroll.current?.scrollTo({ y: y - bar.current.height - gap - headerInset, animated: !reduced });
    }
  }

  const props = { current, onPick: jump, onExpand: () => setExpanded(true) };
  // A faixa aberta mantém seu lugar no conteúdo. Recolher não desloca os destinos da rolagem.
  const shortcuts = (
    <View onLayout={({ nativeEvent: { layout } }) => {
      bar.current.bottom = layout.y + layout.height;
      update();
    }} pointerEvents={pinned ? 'none' : 'auto'} accessibilityElementsHidden={pinned}
      importantForAccessibility={pinned ? 'no-hide-descendants' : 'auto'} style={pinned && styles.hidden}>
      <AppearanceTabs {...props} compact={false} />
    </View>
  );
  const floatingHeader = pinned ? (
    <Animated.View key={expanded ? 'all' : 'compact'} entering={reduced ? undefined : FadeIn.duration(140)}
      style={[styles.backing, { backgroundColor: theme.tokens.bg.base, marginLeft: safe.left, marginRight: safe.right }]}
      onLayout={({ nativeEvent: { layout } }) => {
        if (!expanded && layout.height > 0 && bar.current.height !== layout.height) {
          bar.current.height = layout.height;
          update();
        }
      }}>
      <AppearanceTabs {...props} compact={!expanded} />
    </Animated.View>
  ) : undefined;
  return { scroll, onScroll, at, shortcuts, floatingHeader };
}

const styles = StyleSheet.create((theme) => ({
  bar: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[0.5] },
  row: { flexDirection: 'row', alignItems: 'stretch' },
  wrap: { flexWrap: 'wrap' },
  tab: { flexGrow: 1, minWidth: 44, minHeight: 44, paddingHorizontal: theme.base.space[1],
    alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.sm },
  shrink: { flexShrink: 1 },
  name: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, textAlign: 'center' },
  selected: { fontWeight: theme.base.weight.semibold },
  expand: { minWidth: 44, minHeight: 44, borderLeftWidth: 1, alignItems: 'center', justifyContent: 'center' },
  backing: { borderRadius: theme.base.radius.md },
  hidden: { opacity: 0 },
}));
