import { useState } from 'react';
import { Text, View } from 'react-native';
import Animated, { FadeInDown } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { outsideApp, outsideAppName, type OutsideAppKind, type OutsideSession } from '@hangar/core';
import { AppsStage, type AppsPhase } from '../outsideApps/AppsStage';
import { SessionItem } from '../outsideApps/AppPath';
import { splitCode } from '../outsideApps/model';
import { OUT, useClock } from '../mainMachine/Stage';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `apps-de-fora`, no palco da própria tela: o Muse é escolhido, pede para entrar, é autorizado, conecta e abre uma sessão.
const CYCLE = 10.8;
const PICK = 1.4;
const CONNECT = 2;
const SENT = 2.8;
const ASK = 3.8;
const ALLOW = 4.9;
const DONE = 7.2;
const SESSION = 8.2;
const STEPS = [PICK, CONNECT, SENT, ASK, ALLOW, DONE, SESSION];
// Movimento reduzido: conectado, com a sessão dele à vista.
const STILL = SESSION;
const MUSE = outsideApp('muse');
const CODE = '4821';
const NONE: readonly OutsideAppKind[] = [];

export interface Frame { picked: boolean; phase: AppsPhase; waiting: boolean; beats: number; session: boolean }
/** O quadro no instante `t` do roteiro. */
export function frameAt(t: number): Frame {
  return {
    picked: t >= PICK, waiting: t >= SENT, beats: [SENT, ALLOW].filter((at) => t >= at).length, session: t >= SESSION,
    phase: t >= DONE ? 'done' : t >= ALLOW ? 'linking' : t >= ASK ? 'allow' : t >= CONNECT ? 'steps' : 'choose',
  };
}

export function OutsideAppsAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const clock = useClock(!still);
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  // O palco só anda para a frente: cada volta do roteiro monta outro.
  const [turn, setTurn] = useState({ t, round: 0 });
  if (turn.t !== t) setTurn({ t, round: turn.round + (t < turn.t ? 1 : 0) });
  const { picked, phase, waiting, beats, session } = frameAt(t);
  const name = outsideAppName(MUSE);
  const app = { app: name };
  const [before, after] = splitCode(CODE);
  const title = phase === 'choose' ? m.outside_apps_intro_title() : phase === 'steps' ? m.outside_apps_steps_title(app) : phase === 'allow' ? m.outside_apps_allow_title(app)
    : phase === 'linking' ? m.outside_apps_linking_title(app) : m.outside_apps_done_title(app);
  const body = phase === 'choose' ? m.outside_apps_intro_body() : phase === 'steps' ? m.outside_apps_steps_body() : phase === 'linking' ? m.outside_apps_linking_body() : m.outside_apps_done_body();
  const status = phase === 'allow' ? m.outside_apps_state_asking() : phase === 'linking' ? m.outside_apps_linking_title(app) : phase === 'done' ? m.outside_apps_connected()
    : waiting ? m.outside_apps_step_waiting(app) : m.outside_apps_state_missing();
  const sample: OutsideSession = { session: m.outside_apps_news_sample_session(), at: 0, state: 'working', delivered: false };
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <View style={styles.texts}>
      <Text style={styles.title} numberOfLines={1}>{title}</Text>
      <Text style={styles.body} numberOfLines={2}>{phase === 'allow' ? <>{before}<Text style={styles.code}>{CODE}</Text>{after}</> : body}</Text>
    </View>
    <AppsStage key={turn.round} chosen={picked ? MUSE.kind : null} name={name} status={status} connected={NONE} phase={phase} waiting={waiting} beats={beats} width={width - 2} clock={clock} />
    <View style={styles.session}>
      {session ? <Animated.View entering={still ? undefined : FadeInDown.duration(450).easing(OUT).withInitialValues({ transform: [{ translateY: 12 }] })}>
        <SessionItem name={name} session={sample} />
      </Animated.View> : null}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: { paddingTop: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  // Alturas reservadas para o texto e a sessão: o palco não pula quando eles trocam.
  texts: { minHeight: 64, paddingHorizontal: theme.base.space[3], gap: theme.base.space[1] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, textAlign: 'center' },
  body: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.text.muted, textAlign: 'center' },
  code: { fontWeight: theme.base.weight.bold, letterSpacing: 2, color: theme.tokens.text.primary },
  session: { minHeight: 84, paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[3] },
}));
