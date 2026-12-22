import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeInDown, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { nightDuration } from '@hangar/core';
import { NightDial } from '../night/NightDial';
import { NightStripView } from '../night/NightStrip';
import { nightClock } from '../night/model';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `modo-noite`: a ponta do mostrador anda até as 6 da manhã, o modo liga e a faixa da lista aparece.
const CYCLE = 6.5;
const MOVE = 1.5;
const ON = 3.1;
const STEPS = [MOVE, ON];
// Movimento reduzido: o desfecho, com o modo ligado e a faixa.
const STILL = 4.5;
const GLIDE_MS = 1300;
const DIAL = 176;

// Minutos do dia: 23:40 agora, 00:40 antes de a ponta andar, 06:00 no fim.
const NOW = 23 * 60 + 40;
const FIRST = 40;
const MORNING = 6 * 60;
const LEFT = (24 * 60 - NOW + MORNING) * 60;
const SESSIONS = 4;

/** 6 da manhã no relógio do aparelho, em segundos: a faixa mostra a hora no formato do idioma. */
function morning(): number {
  const at = new Date();
  at.setHours(6, 0, 0, 0);
  return at.getTime() / 1000;
}

export function NightModeAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const focused = useIsFocused();
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !visible;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const on = t >= ON;
  const end = t >= MOVE ? MORNING : FIRST;
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <NightDial size={DIAL} now={NOW} start={NOW} end={end} on={on} seconds={t >= MOVE ? LEFT : (24 * 60 - NOW + FIRST) * 60} glideMs={still ? undefined : GLIDE_MS} />
    <View style={styles.strip}>
      {on ? <Animated.View entering={still ? undefined : FadeInDown.duration(260)} exiting={still ? undefined : FadeOut.duration(150)}>
        <NightStripView title={m.night_until_long({ time: nightClock(morning()) })} detail={m.night_left_sessions({ time: nightDuration(LEFT), count: SESSIONS })} />
      </Animated.View> : null}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: { gap: theme.base.space[3], padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  // Altura reservada para a faixa: o cartão não pula quando ela entra.
  strip: { minHeight: 60 },
}));
