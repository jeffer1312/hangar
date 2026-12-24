import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { BenchDuelResult } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Segmented } from '../config/Segmented';
import { DuelCard, DuelHeadline, DuelResultCard, DuelVoteButtons } from '../bench/DuelParts';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

type Side = 'a' | 'b';
const CYCLE = 7;
/** A página B à vista, a A de volta, o voto nela e os nomes. */
const OTHER = 1.1;
const BACK = 2.2;
const VOTE = 2.9;
const NAMES = 3.9;
const STEPS = [OTHER, BACK, VOTE, NAMES];
const noop = () => {};

/** A página à vista e se o voto já foi dado no instante `t`; `null` = os nomes. */
export function votingAt(t: number): { side: Side; voted: boolean } | null {
  if (t >= NAMES) return null;
  return { side: t >= OTHER && t < BACK ? 'b' : 'a', voted: t >= VOTE };
}

// As cores são das páginas, não do tema: num duelo de verdade cada agente escolhe as suas.
const ORANGE = '#ff6242', PLUM = '#2b1038', YELLOW = '#ffd23f', VIOLET = '#6d64c6', PURPLE = '#764ba2', BLUE = '#667eea', WHITE = '#ffffff', GREY = '#8a869c';

function Bar({ width, height, color }: { width: `${number}%`; height: number; color: string }) {
  return <View style={{ width, height, borderRadius: height / 2, backgroundColor: color }} />;
}

function SamplePage({ side }: { side: Side }) {
  if (side === 'a') return <View style={[styles.page, styles.across, { backgroundColor: ORANGE }]}>
    <View style={styles.column}>
      <Text style={[styles.pageTitle, { color: PLUM }]}>{m.news_bench_duel_page_a()}</Text>
      <View style={[styles.block, { backgroundColor: YELLOW }]}><Bar width="40%" height={6} color={PLUM} /><Bar width="100%" height={3} color={PLUM} /></View>
    </View>
    <View style={[styles.column, styles.block, { backgroundColor: WHITE }]}>
      <Bar width="50%" height={5} color={GREY} /><Bar width="70%" height={12} color={PLUM} /><Bar width="100%" height={14} color={PLUM} />
    </View>
  </View>;
  return <View style={[styles.page, { backgroundColor: WHITE }]}>
    <View style={[styles.band, { backgroundColor: VIOLET }]} />
    <Text style={[styles.pageTitle, styles.centered, { color: WHITE }]}>{m.news_bench_duel_page_b()}</Text>
    <View style={styles.across}>
      {[false, true, false].map((chosen, i) => <View key={i} style={[styles.plan, { borderColor: chosen ? PURPLE : '#e3e1ec', backgroundColor: WHITE }]}>
        <Bar width="60%" height={4} color={GREY} /><Bar width="80%" height={9} color={PURPLE} /><Bar width="100%" height={9} color={BLUE} />
      </View>)}
    </View>
  </View>;
}

const result = (won: boolean): BenchDuelResult => ({
  competitor: { id: won ? 'a' : 'b', name: won ? m.news_bench_duel_agent_a() : m.news_bench_duel_agent_b(), harness: won ? 'claude' : 'codex', engine: null, model: '', effort: null },
  position: won ? 1 : 2, wins: won ? 1 : 0, ties: 0, losses: won ? 0 : 1, points: won ? 1 : 0,
  agent_s: won ? 360 : 480, usd: won ? 0.92 : 0.58, usd_partial: false, pages: [], failed: [], thumb: null,
});

/** `duelo-de-layout`: as duas páginas do mesmo pedido, um voto às cegas e só então os nomes de quem fez cada uma. */
export function BenchDuelAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const focused = useIsFocused();
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !visible;
  const voting = votingAt(useScriptStep(STEPS, CYCLE, NAMES, still));
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    {voting ? <>
      <Text style={styles.question}>{m.native_bench_duel_which()}</Text>
      <Segmented<Side> label={m.bench_mobile_duel_side()} value={voting.side} onChange={noop}
        options={[{ v: 'a', label: m.bench_mobile_duel_page({ letra: 'A' }) }, { v: 'b', label: m.bench_mobile_duel_page({ letra: 'B' }) }]} />
      <DuelCard letter={voting.side.toUpperCase()} mark={voting.voted ? 'win' : undefined}><SamplePage side={voting.side} /></DuelCard>
      <DuelVoteButtons off={voting.voted} busy={null} onVote={noop} />
    </> : <Animated.View entering={still ? undefined : FadeIn.duration(260)} style={styles.group}>
      <DuelHeadline>{m.native_bench_duel_won_one({ name: m.news_bench_duel_agent_a() })}</DuelHeadline>
      <DuelResultCard result={result(true)} />
      <DuelResultCard result={result(false)} />
    </Animated.View>}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  // Altura da votação reservada: o cartão não pula quando os nomes entram.
  stage: { minHeight: 430, justifyContent: 'center', padding: theme.base.space[3], gap: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  group: { gap: theme.base.space[3] },
  question: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  page: { height: 160, padding: theme.base.space[3], gap: theme.base.space[3], overflow: 'hidden' },
  across: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  column: { flex: 1, minWidth: 0, gap: theme.base.space[2] },
  block: { padding: theme.base.space[2], gap: theme.base.space[2], borderRadius: theme.base.radius.sm },
  band: { position: 'absolute', top: 0, left: 0, right: 0, height: 88 },
  pageTitle: { fontSize: theme.base.text.lg, lineHeight: 22, fontWeight: theme.base.weight.bold },
  centered: { textAlign: 'center' },
  plan: { flex: 1, minWidth: 0, alignItems: 'center', padding: theme.base.space[2], gap: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.xs },
}));
