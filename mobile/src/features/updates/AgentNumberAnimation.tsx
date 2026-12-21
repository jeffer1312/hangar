import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { maskPhone, type WhatsappOverview, type ZapState } from '@hangar/core';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { CallCardView, NumberPicker, StatusCard } from '../config/AgentNumber';
import { useScriptStep } from './scriptStep';
import { CALL_CYCLE, CALL_STEPS, CALL_STILL, NUMBER_CYCLE, NUMBER_STEPS, NUMBER_STILL, callFrame, numberFrame } from './agentNumberScript';
import * as m from '@hangar/core/src/paraglide/messages';

const noop = () => {};
// O pessoal como o servidor manda, já mascarado.
const PERSONAL = '+55 64 •••••-1234';
const AGENT_DIGITS = '5564999989876';
const ZAP: ZapState = {
  supported: true, unsupported_reason: null, installed: true, accepted_at: '2026-12-20T10:00:00Z', paused: false, assistant_elsewhere: false,
  installed_tag: 'v0.4.0', version: '0.4.0', account: 'hangar', service: 'running', connected: true, number: AGENT_DIGITS, pairing: null,
  job: null, update: null,
};
const week = (approvals: number): WhatsappOverview =>
  ({ requests_week: approvals + 9, text_decisions_week: approvals, calls_week: 1, watched_contacts: [], ignored: [] });

/** O palco e se a animação fica parada: movimento reduzido, tela coberta ou sem foco, app em segundo plano ou palco fora da tela. */
function useStage() {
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
  return { stage, still: reduced || paused || !active || !focused || !inView };
}

/** `numero-de-agente`: o seletor "Número" passa ao agente conectado e o cartão dele conta a aprovação que chega. */
export function AgentNumberAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const t = useScriptStep(NUMBER_STEPS, NUMBER_CYCLE, NUMBER_STILL, still);
  const frame = numberFrame(t);
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants"
      style={[styles.stage, styles.number, { width }]}>
      <NumberPicker value={frame.agent ? 'agent' : 'personal'} onChange={noop} personal={{ tone: 'success', sub: PERSONAL }}
        agent={frame.agent ? { add: false, tone: 'success', sub: maskPhone(AGENT_DIGITS) } : { add: true, tone: 'muted', sub: '' }} />
      {frame.agent ? (
        <Animated.View entering={still ? undefined : FadeIn.duration(260)}>
          <StatusCard state={ZAP} machine="Hangar" paused={false} onUpdate={noop} overview={week(frame.approved ? 4 : 3)} busy={null} />
        </Animated.View>
      ) : null}
    </View>
  );
}

/** `ligacao-do-assistente`: no cartão "Ligação" a voz passa a Codex e o urgente liga. */
export function AgentCallAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const t = useScriptStep(CALL_STEPS, CALL_CYCLE, CALL_STILL, still);
  const frame = callFrame(t);
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
      <CallCardView voice={frame.voice} accountName={m.assistant_engines_default()} urgent={frame.urgent} onVoice={noop} onUrgent={noop} />
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    gap: theme.base.space[3], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous', borderWidth: 1,
    borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  // Altura reservada para o cartão do agente: o quadro não pula quando ele aparece.
  number: { minHeight: 340 },
}));
