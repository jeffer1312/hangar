import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { BenchRunSummary, BenchVerdict } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { MachineGroup } from '../machines/MachineRows';
import { GroupTitle, LiveCard, RunRow } from '../bench/BenchParts';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

const CYCLE = 6;
const TOTAL = 12;
const TIE_MARGIN = 8;
/** Tarefas prontas a cada degrau; em `RESULT` a comparação acaba e a linha do veredito aparece. */
const PROGRESS: readonly (readonly [number, number])[] = [[0, 3], [0.5, 5], [1, 7], [1.5, 9], [2, 11], [2.5, 12]];
const RESULT = 3;
const STEPS = [...PROGRESS.map(([at]) => at).filter((at) => at > 0), RESULT];
const noop = () => {};

/** O quadro em `t`: as tarefas prontas enquanto a comparação anda; `null` = o veredito. */
export function doneAt(t: number): number | null {
  if (t >= RESULT) return null;
  return [...PROGRESS].reverse().find(([at]) => t >= at)?.[1] ?? PROGRESS[0][1];
}

export function BenchAnimation({ width }: { width: number }) {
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
  const t = useScriptStep(STEPS, CYCLE, 1.5, still);
  // Movimento reduzido: a comparação no meio e o veredito juntos, num quadro só que conta a história toda.
  const done = reduced ? 9 : doneAt(t);
  const verdictShown = reduced || done === null;
  const startedAt = useMemo(() => Date.now() / 1000 - 12 * 60, []);
  const run = useMemo<BenchRunSummary>(() => ({
    run_id: 'news-bench', created_ts: startedAt, suite_name: m.news_bench_suite(), suite_path: '', state: 'running', total: TOTAL, done: done ?? TOTAL,
    failed: 0, running: [], cost_usd: 0.65 * (done ?? TOTAL), estimate_usd: 0.65 * TOTAL, cases: 6, env: 'clean', error: null,
    competitors: [{ id: 'a', name: m.news_bench_agent_a(), harness: null, effort: null, mean_pct: 82 },
      { id: 'b', name: m.news_bench_agent_b(), harness: null, effort: null, mean_pct: 79 }], paused: [], dropped: [], capped: false,
  }), [done, startedAt]);
  const finished = useMemo<BenchRunSummary>(() => {
    // Empate com notas próximas, e um deles custando menos da metade por tarefa.
    const verdict: BenchVerdict = { kind: 'tie', a: 'a', b: 'b', mean_a: 82, mean_b: 79, diff: 3, margin: TIE_MARGIN, n_paired: 12, differ: 3,
      graded_a: 12, total_a: 12, graded_b: 12, total_b: 12, cost_a: 10.8, cost_b: 4.8, time_a: null, time_b: null };
    return { ...run, state: 'done', done: TOTAL, verdict };
  }, [run]);
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    {done !== null ? <Animated.View key="live" exiting={still ? undefined : FadeOut.duration(200)} style={styles.group}>
      <GroupTitle>{m.bench_mobile_now()}</GroupTitle>
      <LiveCard run={run} />
    </Animated.View> : null}
    {verdictShown ? <Animated.View key="last" entering={still ? undefined : FadeIn.duration(260)} style={styles.group}>
      <GroupTitle>{m.bench_mobile_runs()}</GroupTitle>
      <MachineGroup><RunRow run={finished} onPress={noop} /></MachineGroup>
    </Animated.View> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: { minHeight: 300, padding: theme.base.space[2], gap: theme.base.space[4], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  group: { gap: theme.base.space[4] },
}));
