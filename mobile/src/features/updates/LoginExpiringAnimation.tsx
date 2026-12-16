import { useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AppState, View, useWindowDimensions, type LayoutChangeEvent } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { AggSession, LoginExpiringAccount } from '@hangar/core';
import { LoginExpiringAction, LoginExpiringLines } from '../sessions/LoginExpiringNotice';
import { noticeStyles } from '../sessions/KeyringNotice';
import { SessionRow } from '../sessions/SessionRow';
import { sampleRowSession } from '../rowLayout/sample';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `aviso-login-vencendo`: a lista de sessões, a faixa da conta que vence em 3 h desce sobre ela e o
// Fazer login é apertado.
const CYCLE = 6;
const SHOW = 0.8;
const PRESS = 3.4;
const RELEASE = 4.4;
const STEPS = [SHOW, PRESS, RELEASE] as const;
// Movimento reduzido: a faixa já na lista, com o botão à vista.
const STILL = 2.5;
const FADE = { duration: 280 };
// O relógio parado dá sempre "3 h".
const sampleAccounts = (): LoginExpiringAccount[] => [{ label: m.news_login_expiring_sample_account(), expires_at: 3 * 3600 }];
const SAMPLE_NOW = 0;
const noop = () => {};

/** Faixa à vista e botão apertado no instante `t` do roteiro. */
export function frameAt(t: number) {
  return { shown: t >= SHOW, pressed: t >= PRESS && t < RELEASE };
}

export function LoginExpiringAnimation({ width }: { width: number }) {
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
  const frame = frameAt(t);
  const rows = useMemo<AggSession[]>(() => {
    const first = sampleRowSession(theme.tokens.accent.base);
    return [first, { ...first, name: m.news_demo_session(), state: 'idle', label: undefined, branch: undefined, plan_total: undefined, plan_done: undefined }];
  }, [theme]);

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width }]}
    >
      <Reveal shown={frame.shown} still={still}>
        <View style={noticeStyles.box}>
          <LoginExpiringLines accounts={sampleAccounts()} now={SAMPLE_NOW} />
          <Press on={frame.pressed} still={still}>
            <LoginExpiringAction onPress={noop} />
          </Press>
        </View>
      </Reveal>
      <WorkingMarkPaused.Provider value={still}>
        {rows.map((row) => <SessionRow key={row.name} session={row} compact mostrarServidor={false} onPress={noop} />)}
      </WorkingMarkPaused.Provider>
    </View>
  );
}

/** A faixa desce empurrando a lista: altura e opacidade na thread de UI, a partir da altura medida. */
function Reveal({ shown, still, children }: { shown: boolean; still: boolean; children: ReactNode }) {
  const height = useSharedValue(0);
  const style = useAnimatedStyle(() => {
    if (still) return { height: shown ? height.value : 0, opacity: shown ? 1 : 0 };
    return { height: withTiming(shown ? height.value : 0, FADE), opacity: withTiming(shown ? 1 : 0, FADE) };
  }, [shown, still]);
  const measure = (e: LayoutChangeEvent) => { height.value = e.nativeEvent.layout.height; };
  return (
    <Animated.View style={[styles.reveal, style]}>
      <View style={styles.revealContent} onLayout={measure}>{children}</View>
    </Animated.View>
  );
}

/** O toque: o botão afunda, um anel de destaque acende e some. */
function Press({ on, still, children }: { on: boolean; still: boolean; children: ReactNode }) {
  const { theme } = useUnistyles();
  const sink = useAnimatedStyle(() => ({
    transform: [{ scale: !still && on ? withSequence(withTiming(0.95, { duration: 110 }), withTiming(1, { duration: 200 })) : 1 }],
  }), [on, still]);
  const ring = useAnimatedStyle(() => ({ opacity: still ? 0 : withTiming(on ? 1 : 0, { duration: 160 }) }), [on, still]);
  return (
    <Animated.View style={sink}>
      {children}
      <Animated.View style={[styles.ring, { borderColor: theme.tokens.accent.dim }, ring]} />
    </Animated.View>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Altura fixa: a faixa empurra as linhas para baixo e o cartão não muda de tamanho.
  stage: {
    height: 236, paddingVertical: theme.base.space[2], gap: theme.base.space[1], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  reveal: { overflow: 'hidden' },
  // Fora do fluxo: dentro de um pai com altura 0 o conteúdo media 0 e a faixa nunca abria.
  revealContent: { position: 'absolute', top: 0, left: 0, right: 0 },
  ring: { position: 'absolute', top: -3, left: -3, right: -3, bottom: -3, borderWidth: 2, borderRadius: theme.base.radius.full },
}));
