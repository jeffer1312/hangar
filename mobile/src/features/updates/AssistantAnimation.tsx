import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { AssistantCard } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { AssistantButtonFace } from '../assistant/AssistantButton';
import { CardView, type CardHandlers } from '../assistant/AssistantMessage';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `assistente`: a marca do botão gira enquanto a rodada lê as integrações, o cartão de tarefa chega com o
// número no botão, e o Iniciar abre a sessão e tira o cartão da contagem.
const CYCLE = 6.5;
const ARRIVE = 1.6;
const START = 4.4;
const STEPS = [ARRIVE, START];
// Parada: o cartão esperando o Iniciar, que é o que a novidade promete.
const STILL = 3;
const noop = () => {};
const HANDLERS: CardHandlers = { busy: new Set(), onHide: noop, onApprove: noop, onOpenSession: noop };

/** A rodada lendo, o cartão chegado e a sessão aberta no instante `t`. */
export function frameAt(t: number) {
  return { running: t < ARRIVE, card: t >= ARRIVE, started: t >= START };
}

export function AssistantAnimation({ width }: { width: number }) {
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
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const frame = frameAt(t);
  const card: AssistantCard = {
    id: 'news-assistant', type: 'task', title: m.assistant_intro_3_card_title(), context: m.assistant_intro_3_card_body(),
    cwd: null, provider: 'claude', links: [], state: frame.started ? 'started' : 'open', error: null,
  };

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width }]}
    >
      <View style={styles.bar}>
        <AssistantButtonFace open={frame.card && !frame.started ? 1 : 0} active={!still} running={frame.running} />
      </View>
      {frame.card ? (
        <Animated.View entering={still ? undefined : FadeIn.duration(280)} exiting={still ? undefined : FadeOut.duration(160)} style={styles.card}>
          <CardView card={card} busy={false} handlers={HANDLERS} serverId="news-assistant" />
        </Animated.View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Altura reservada para o cartão: o quadro não pula entre os passos.
  stage: {
    minHeight: 240, borderRadius: theme.base.radius.md, borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  bar: {
    flexDirection: 'row', justifyContent: 'flex-end', paddingHorizontal: theme.base.space[2], borderBottomWidth: 1,
    borderBottomColor: theme.tokens.border.subtle,
  },
  card: { padding: theme.base.space[3] },
}));
