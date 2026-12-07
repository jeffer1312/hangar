import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { visualPercent } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { VISUAL_CARD_THUMB, VisualCardFrame, VisualPairRow, VisualThumb, visualCardTitle } from '../visual/VisualCard';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const PRESS = 1.5;
const DISMISS = 2.4;
const CYCLE = 5.4;
const STEPS = [PRESS, DISMISS];
// Parada (movimento reduzido): mostra o cartão com o botão × em destaque e os prints preservados abaixo.
const STILL = 1.8;
const RATIO = 800 / 1280;
const CHANGED = { orders: 0.142, form: 0.084 };
const noop = () => {};
const source = (uri: string) => ({ uri, headers: {} });

export type DismissScene = 'shown' | 'pressing' | 'dismissed';

export function frameAt(t: number): DismissScene {
  if (t < PRESS) return 'shown';
  if (t < DISMISS) return 'pressing';
  return 'dismissed';
}

function SampleShot({ bg, bar, card }: { bg: string; bar: string; card: string }) {
  return (
    <View style={[styles.shot, { backgroundColor: bg }]}>
      <View style={[styles.shotBar, { backgroundColor: bar }]} />
      <View style={[styles.shotCard, { backgroundColor: card }]} />
    </View>
  );
}

export function VisualCardDismissAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [inView, setInView] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');

  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow?.((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);

  const still = reduced || paused || !active || !focused || !inView;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const scene = frameAt(t);
  const enter = still ? undefined : FadeIn.duration(220);

  const thumb = (bg: string, bar: string, card: string, uri: string) => (
    <VisualThumb source={source(uri)} width={VISUAL_CARD_THUMB} ratio={RATIO} drawing={<SampleShot bg={bg} bar={bar} card={card} />} />
  );
  const pctA = visualPercent(CHANGED.orders);
  const pctB = visualPercent(CHANGED.form);
  const sectionLabel = `${m.visual_section().toUpperCase()} · 2`;

  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
      <View style={styles.scene}>
        <View style={styles.reply}>
          <View style={[styles.bar, { width: '88%' }]} />
          <View style={[styles.bar, { width: '62%' }]} />
          {scene !== 'dismissed' ? (
            <Animated.View key="card" entering={enter} style={styles.cardWrap}>
              <VisualCardFrame title={visualCardTitle(2)} onOpen={noop} onDismiss={noop}>
                <VisualPairRow
                  before={thumb('#181c24', '#262e3e', '#323c4e', 'orders-before')}
                  after={thumb('#181c24', '#305682', '#426c98', 'orders-after')}
                  path="/pedidos"
                  changed={m.visual_changed({ pct: pctA })}
                  pct={pctA}
                  onPress={noop}
                />
                <VisualPairRow
                  before={thumb('#1e1a24', '#342a44', '#403652', 'form-before')}
                  after={thumb('#1e1a24', '#3e765c', '#4c846c', 'form-after')}
                  path="/pedidos/novo"
                  changed={m.visual_changed({ pct: pctB })}
                  pct={pctB}
                  onPress={noop}
                />
              </VisualCardFrame>
              {scene === 'pressing' ? <View style={styles.pressRing} /> : null}
            </Animated.View>
          ) : null}
        </View>
        <View style={[styles.contextPill, scene === 'dismissed' && styles.contextActive]}>
          <Icon name="Columns2" size={14} color={scene === 'dismissed' ? theme.tokens.accent.base : theme.tokens.text.muted} />
          <Text style={[styles.contextTitle, scene === 'dismissed' && styles.contextTitleActive]} numberOfLines={1}>{sectionLabel}</Text>
          <Text style={styles.contextPaths} numberOfLines={1}>/pedidos · /pedidos/novo</Text>
        </View>
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    padding: theme.base.space[3],
    borderRadius: theme.base.radius.md,
    borderCurve: 'continuous',
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme, 0.6),
    overflow: 'hidden',
  },
  scene: { minHeight: 224, justifyContent: 'space-between', gap: theme.base.space[3] },
  reply: { gap: theme.base.space[2] },
  bar: { height: 8, borderRadius: theme.base.radius.xs, backgroundColor: theme.tokens.border.default },
  cardWrap: { position: 'relative' },
  pressRing: {
    position: 'absolute',
    top: theme.base.space[3] + 6,
    right: theme.base.space[3] + 6,
    width: 32,
    height: 32,
    borderRadius: theme.base.radius.sm,
    borderWidth: 2,
    borderColor: theme.tokens.accent.base,
    backgroundColor: 'rgba(99, 102, 241, 0.16)',
  },
  shot: { flex: 1, padding: theme.base.space[1], gap: theme.base.space[1] },
  shotBar: { height: 5, borderRadius: theme.base.radius.xs },
  shotCard: { flex: 1, borderRadius: theme.base.radius.xs },
  contextPill: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.sm,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme),
  },
  contextActive: { borderColor: theme.tokens.accent.base },
  contextTitle: { ...theme.type.caption, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.muted },
  contextTitleActive: { color: theme.tokens.text.primary },
  contextPaths: { flex: 1, minWidth: 0, ...theme.type.mono, color: theme.tokens.text.muted },
}));
