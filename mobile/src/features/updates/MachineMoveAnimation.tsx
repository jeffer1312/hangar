import { useMemo, useState } from 'react';
import { View } from 'react-native';
import Animated, { FadeIn } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { MACHINE_MOVE_WAITING, fmtBytes, type MachineMoveStep } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { CARD_ORB_Y, RiderCard, StepRow } from '../machineMove/MovePieces';
import { MOVE_STAGE_HEIGHT, MoveStage, type MoveOrb, type MovePlace } from '../machineMove/MoveStage';
import { useClock } from '../mainMachine/Stage';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';

// Roteiro do `levar-o-grupo` e do `continuar-em-outra-maquina`, com as peças da folha: o grupo entra no palco e viaja para
// a outra máquina, uma sessão de cada vez.
const CYCLE = 9.8;
const GROUP = 1.8;
const GO = 3.4;
const TRIPS = [4, 5.2, 6.4];
const HALF = 0.7;
const END = 7.9;
const STEPS = [GROUP, GO, ...TRIPS, ...TRIPS.map((at) => at + HALF), END];
// Movimento reduzido: o grupo escolhido, antes de ir.
const STILL = GROUP;
const MB = 1024 * 1024;
const SIZES = [287 * MB, 144 * MB, 116 * MB];
const PROVIDERS = ['claude', 'claude', 'codex'];
const PAD = 8;
const GAP = 8;

/** Se o grupo já entrou, se a ida começou, se todas chegaram e o passo de cada sessão no instante `t` do roteiro. */
export function frameAt(t: number): { group: boolean; going: boolean; done: boolean; steps: MachineMoveStep[] } {
  const steps = TRIPS.map((at, index): MachineMoveStep => (t >= at + HALF ? { ...MACHINE_MOVE_WAITING, kind: 'done', part: 1 }
    : t >= at ? { ...MACHINE_MOVE_WAITING, kind: 'sending', part: 0.55, bytes: SIZES[index]! / 8 } : MACHINE_MOVE_WAITING));
  return { group: t >= GROUP, going: t >= GO, done: t >= END, steps };
}

export function MachineMoveAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const clock = useClock(!still);
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  // O palco só anda para a frente: cada volta do roteiro monta outro.
  const [turn, setTurn] = useState({ t, round: 0 });
  if (turn.t !== t) setTurn({ t, round: turn.round + (t < turn.t ? 1 : 0) });
  const { group, going, done, steps } = useMemo(() => frameAt(t), [t]);
  const inner = width - 2;
  const card = Math.floor((inner - 2 * PAD - 2 * GAP) / 3);
  const names = [m.news_rename_sample_name(), m.news_tags_sample_session(), m.news_tags_sample_session_other()];
  const notes = [fmtBytes(SIZES[0]!), fmtBytes(SIZES[1]!), m.machine_move_rider_working()];
  const there = m.news_rows_sample_machine();
  const place = (id: string, name: string, icon: MovePlace['icon'], line: string): MovePlace => ({ id, name, icon, line, label: line, usable: true });
  const orbs = names.flatMap((name, slot): MoveOrb[] => (slot && !group ? [] : [{ name, provider: PROVIDERS[slot]!, slot, part: steps[slot]!.part, sending: steps[slot]!.kind === 'sending',
    from: slot ? { x: PAD + (card + GAP) * slot + card / 2, y: MOVE_STAGE_HEIGHT + CARD_ORB_Y } : null }]));
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <MoveStage key={turn.round} here={place('news-here', m.native_news_placement_free(), 'Laptop', m.machine_move_here())} there={place('news-there', there, 'Monitor', m.machine_move_status_has_repo())}
      others={NONE} route={m.machine_move_route_lan()} orbs={orbs} slots={names.length} files={2} flight={null} going={going} done={done} width={inner} clock={clock} />
    {going ? <Animated.View key="going" entering={still ? undefined : FadeIn.duration(260)} style={styles.rows}>
      {names.map((name, index) => <StepRow key={name} provider={PROVIDERS[index]!} name={name} step={steps[index]!} machine={there} />)}
    </Animated.View> : <View style={styles.cards}>
      {names.map((name, index) => <RiderCard key={name} provider={PROVIDERS[index]!} name={name} note={notes[index]!} on={index === 0 || group} width={card} />)}
    </View>}
  </View>;
}

const NONE: readonly MovePlace[] = [];

const styles = StyleSheet.create((theme) => ({
  // Altura das três linhas da ida: o cartão não pula quando os cartões viram linhas.
  stage: { minHeight: MOVE_STAGE_HEIGHT + 3 * 64 + 2 * 8 + 14, borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  rows: { paddingHorizontal: PAD, gap: theme.base.space[2] },
  cards: { flexDirection: 'row', paddingHorizontal: PAD, gap: GAP },
}));
