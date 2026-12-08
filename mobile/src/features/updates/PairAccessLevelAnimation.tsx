import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { PairLevelChip, PairRequestCard } from '../pair/PairCards';
import { PersonCircle } from '../company/OrgPhoto';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const CYCLE = 6.5;
const ASKING = 1.4;
const ALLOWING = 3.8;
const FULL = 4.6;
const STEPS = [ASKING, ALLOWING, FULL] as const;
// Quadro parado: o selo em "Ver e mandar recado" e o pedido de acesso completo à espera.
const STILL = 2.5;

type Step = 'view' | 'asking' | 'allowing' | 'full';

function stepAt(t: number): Step {
  if (t >= FULL) return 'full';
  if (t >= ALLOWING) return 'allowing';
  if (t >= ASKING) return 'asking';
  return 'view';
}

const noop = () => {};

export function PairAccessLevelAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');

  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);

  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);

  const still = reduced || paused || !active || !focused || !visible;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const step = stepAt(t);
  const compact = width < 400;
  const enter = still ? undefined : FadeIn.duration(220);
  const exit = still ? undefined : FadeOut.duration(160);
  const level = step === 'full' ? 'full' : 'view';
  const owner = m.news_demo_colleague();
  const session = m.news_demo_session();

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[
        styles.stage,
        compact && styles.compactPad,
        { width, borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.7) },
      ]}
    >
      <View style={[styles.header, { borderColor: theme.tokens.border.subtle }]}>
        <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1}>{session}</Text>
        <Animated.View key={level} entering={enter} style={styles.chipRow}>
          <PairLevelChip owner={owner} level={level} photo={<PersonCircle uri={null} name={owner} size={14} />} />
        </Animated.View>
      </View>

      <View style={styles.outcome}>
        {step === 'asking' || step === 'allowing' ? (
          <Animated.View key="card" entering={enter} exiting={exit}>
            <PairRequestCard owner={owner} name={session} disabled={step === 'allowing'} busy={step === 'allowing'} onDecline={noop} onAllow={noop} />
          </Animated.View>
        ) : step === 'full' ? (
          <Animated.View key="done" entering={enter} exiting={exit} style={styles.done}>
            <Icon name="Check" size={14} color={theme.tokens.status.success} />
            <Text style={[styles.doneText, { color: theme.tokens.text.secondary }]}>{m.pair_access_applies_now({ dono: owner })}</Text>
          </Animated.View>
        ) : null}
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: { height: 212, borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  compactPad: { padding: theme.base.space[2] },
  header: { gap: theme.base.space[1], borderBottomWidth: 1, paddingBottom: theme.base.space[2] },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, fontFamily: theme.base.fontMono },
  chipRow: { flexDirection: 'row' },
  outcome: { flex: 1, justifyContent: 'center' },
  done: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[2] },
  doneText: { flex: 1, fontSize: theme.base.text.xs },
}));
