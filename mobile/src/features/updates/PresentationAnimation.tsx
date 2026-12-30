import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { DeckCard } from '../../chat/tools/DeckCard';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// O cartão chega na conversa, o botão abre a apresentação e uma opção é escolhida.
const STEPS = [0, 2, 3.8, 5];
const CYCLE = 7.2;
// Parada, mostra o cartão: é onde a pessoa começa.
const STILL = 1;

const noop = () => {};

export function PresentationAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [inView, setInView] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const step = STEPS.filter((at) => t >= at).length - 1;
  const line = { backgroundColor: theme.tokens.border.strong };
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
      {step <= 0 ? (
        <DeckCard title={m.news_presentation_title()} detail={m.page_presentation_scenes({ n: 3 })} onOpen={noop} />
      ) : (
        <Animated.View key={step === 1 ? 'map' : 'pick'} entering={still ? undefined : FadeIn.duration(240)} style={styles.box}>
          <Text style={styles.title}>{m.news_presentation_title()}</Text>
          <View style={styles.scene}>
            {step === 1 ? [0, 1, 2].map((i) => (
              <View key={i} style={styles.piece}>
                {i ? <View style={[styles.link, line]} /> : null}
                <View style={[styles.node, i === 1 && styles.on]}><View style={[styles.bar, line]} /></View>
              </View>
            )) : [0, 1].map((i) => (
              <View key={i} style={[styles.option, i === 1 && step === 3 && styles.on]}>
                <View style={[styles.bar, line]} /><View style={[styles.bar, line, styles.long]} />
              </View>
            ))}
          </View>
        </Animated.View>
      )}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: { minHeight: 150, justifyContent: 'center', padding: theme.base.space[3] },
  box: { borderWidth: 1, borderColor: theme.tokens.border.subtle, borderRadius: theme.base.radius.md, overflow: 'hidden', backgroundColor: theme.tokens.bg.surface },
  title: { ...theme.type.meta, color: theme.tokens.text.primary, padding: theme.base.space[2], borderBottomWidth: 1, borderColor: theme.tokens.border.subtle },
  scene: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], padding: theme.base.space[3], height: 100 },
  piece: { flex: 1, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  link: { width: theme.base.space[3], height: 1 },
  node: { flex: 1, height: 44, justifyContent: 'center', padding: theme.base.space[2], borderWidth: 1, borderColor: theme.tokens.border.strong, borderRadius: theme.base.radius.sm },
  option: { flex: 1, height: 68, gap: theme.base.space[2], padding: theme.base.space[2], borderWidth: 1, borderColor: theme.tokens.border.strong, borderRadius: theme.base.radius.sm },
  on: { borderColor: theme.tokens.accent.base, borderWidth: 2 },
  bar: { height: 6, width: '60%', borderRadius: theme.base.radius.sm },
  long: { width: '85%' },
}));
