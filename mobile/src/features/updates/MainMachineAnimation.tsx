import { useMemo, useState } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { Stage, useClock, type StageMachine, type StagePhase } from '../mainMachine/Stage';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `maquina-principal`, no palco da própria tela: a escolhida acende, vai ao centro, manda ajustes, chaves e
// regras às outras, e todas ganham o ✓.
const CYCLE = 11.5;
const PICK = 2.2;
const LINK = 3.2;
const SEND = [4.7, 6, 7.3];
const DONE = 8.6;
const STEPS = [PICK, LINK, ...SEND, DONE];
// Movimento reduzido: o desfecho, com tudo ligado.
const STILL = DONE;
const SENT = [m.main_machine_step_settings, m.main_machine_step_keys, m.main_machine_step_rules];

/** Se a principal já foi escolhida, a fase do palco e quantas etapas partiram no instante `t` do roteiro. */
export function frameAt(t: number): { picked: boolean; phase: StagePhase; beats: number } {
  return { picked: t >= PICK, phase: t >= DONE ? 'done' : t >= LINK ? 'linking' : 'choose', beats: SEND.filter((at) => t >= at).length };
}

export function MainMachineAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const clock = useClock(!still);
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  // O palco só anda para a frente: cada volta do roteiro monta outro.
  const [turn, setTurn] = useState({ t, round: 0 });
  if (turn.t !== t) setTurn({ t, round: turn.round + (t < turn.t ? 1 : 0) });
  const { picked, phase, beats } = frameAt(t);
  const machines = useMemo((): StageMachine[] => {
    const machine = (id: string, name: string, icon: StageMachine['icon'], role: StageMachine['role']): StageMachine => ({
      id, name, icon, role, off: false, sent: SEND.map((_, step) => role === 'receives' && step < beats), badge: phase === 'done' ? 'ok' : null,
    });
    return [
      machine('news-notebook', m.news_rows_sample_machine(), 'Laptop', 'main'),
      machine('news-desktop', m.news_connect_sample_machine(), 'Monitor', 'receives'),
      machine('news-server', m.news_tags_sample_machine(), 'Server', 'receives'),
    ];
  }, [phase, beats]);
  const [title, body] = phase === 'choose' ? [m.main_machine_choose_title(), m.main_machine_choose_body()]
    : phase === 'done' ? [m.main_machine_done_title(), m.main_machine_done_body()]
      : [m.main_machine_linking_title(), beats ? SENT[beats - 1]() : m.main_machine_linking_body()];
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <View style={styles.texts}>
      <Text style={styles.title} numberOfLines={1}>{title}</Text>
      <Text style={styles.body} numberOfLines={2}>{body}</Text>
    </View>
    <Stage key={turn.round} machines={machines} picked={picked} phase={phase} beats={beats} width={width - 2} clock={clock} />
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: { paddingTop: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  // Altura reservada para duas linhas embaixo do título: o palco não pula quando o texto troca.
  texts: { minHeight: 64, paddingHorizontal: theme.base.space[3], gap: theme.base.space[1] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, textAlign: 'center' },
  body: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.text.muted, textAlign: 'center' },
}));
