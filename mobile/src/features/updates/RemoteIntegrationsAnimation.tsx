import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { copyResultText, type RemoteMachine } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { Notice } from '../machines/parts';
import { RemoteSection, remoteKey } from '../integrations/RemoteMachines';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `integracoes-entre-maquinas`: "Em outras máquinas" com o Gmail que o notebook repassa a esta; o
// "Copiar para esta máquina" trabalha e a cópia chega.
const CYCLE = 6.4;
const COPYING = 1.4;
const DONE = 3;
const STEPS = [COPYING, DONE];
// Parada: a cópia já chegada, com o Gmail disponível aqui.
const STILL = 4;
const noop = () => {};

const NOTEBOOK: RemoteMachine = {
  server_id: 'notebook',
  name: 'notebook',
  online: true,
  last_seen: null,
  outdated: false,
  integrations: [{
    id: 'gmail',
    name: m.news_demo_gmail(),
    preset: 'google-gmail-app',
    brand: { icon: 'gmail', color: '#EA4335' },
    status: 'ready',
    policy: 'read_free_ask_write',
    account_label: m.news_demo_gmail_account(),
    hidden_here: false,
  }],
};
const GMAIL = NOTEBOOK.integrations[0];

/** Cópia em andamento e cópia chegada no instante `t`. */
export function frameAt(t: number) {
  return { copying: t >= COPYING && t < DONE, done: t >= DONE };
}

export function RemoteIntegrationsAnimation({ width }: { width: number }) {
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

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width }]}
    >
      <RemoteSection
        machines={[NOTEBOOK]}
        error=""
        busyKey={frame.copying ? `copy:${remoteKey(NOTEBOOK, GMAIL)}` : null}
        onRetry={noop}
        onUse={noop}
        onCopyHere={noop}
        tour={false}
      />
      {/* O retorno que a tela mostra no aviso depois da cópia. */}
      {frame.done ? (
        <Animated.View entering={still ? undefined : FadeIn.duration(240)} exiting={still ? undefined : FadeOut.duration(160)}>
          <Notice text={copyResultText({ server_id: NOTEBOOK.server_id, status: 'copied' }, m.integrations_this_machine(), GMAIL.id)} />
        </Animated.View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Altura reservada para o retorno da cópia: o cartão não pula entre os passos.
  stage: {
    minHeight: 300, padding: theme.base.space[3], gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
