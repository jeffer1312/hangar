import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Segmented } from '../config/Segmented';
import { Button } from '../config/WhatsAppParts';
import { DuelHeadline } from '../bench/DuelParts';
import { AnswerCard, AnswerFoot, Letter, MadeBy, PromptBubble } from '../bench/RequestParts';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

type Side = 'a' | 'b';
const CYCLE = 7;
/** A resposta em texto à vista, a página de volta, a escolha dela e os nomes. */
const OTHER = 1.4;
const BACK = 2.8;
const PICK = 3.4;
const NAMES = 4.2;
const STEPS = [OTHER, BACK, PICK, NAMES];
const noop = () => {};

/** A resposta à vista e se a escolha já foi feita no instante `t`; `null` = os nomes. */
export function choosingAt(t: number): { side: Side; picked: boolean } | null {
  if (t >= NAMES) return null;
  return { side: t >= OTHER && t < BACK ? 'b' : 'a', picked: t >= PICK };
}

/** Uma responde com uma página, a outra com texto. */
function SampleAnswer({ side }: { side: Side }) {
  const { theme } = useUnistyles();
  if (side === 'b') return <View style={styles.answer}><Text style={[styles.text, { color: theme.tokens.text.primary }]}>{m.news_bench_request_text()}</Text></View>;
  return <View style={[styles.answer, styles.page]}>
    <Text style={styles.pageTitle}>{m.news_bench_request_page()}</Text>
    <View style={styles.flags}>{FLAGS.map((color) => <View key={color} style={[styles.flag, { backgroundColor: color }]} />)}</View>
    <View style={styles.line} /><View style={[styles.line, styles.short]} />
  </View>;
}

/** `fazer-um-pedido`: um pedido, uma resposta de cada agente em página ou em texto, a escolha às cegas e só então os nomes. */
export function BenchRequestAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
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
  const choosing = choosingAt(useScriptStep(STEPS, CYCLE, NAMES, still));
  const letter = choosing?.side.toUpperCase() ?? 'A';
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <PromptBubble prompt={m.news_bench_request_prompt()} />
    {choosing ? <>
      <Text style={[styles.question, { color: theme.tokens.text.primary }]}>{m.native_bench_request_which()}</Text>
      <Segmented<Side> label={m.bench_request_answer()} value={choosing.side} onChange={noop} options={[{ v: 'a', label: 'A' }, { v: 'b', label: 'B' }]} />
      <AnswerCard label={m.native_bench_request_letter({ letter })} mark={choosing.picked ? 'win' : undefined} head={<Letter>{letter}</Letter>}>
        <SampleAnswer side={choosing.side} />
        <AnswerFoot><View style={styles.fill}><Button label={m.native_bench_request_like({ letter })} disabled={choosing.picked} onPress={noop} /></View></AnswerFoot>
      </AnswerCard>
    </> : <Animated.View entering={still ? undefined : FadeIn.duration(260)} style={styles.group}>
      <DuelHeadline>{m.native_bench_request_won({ name: m.news_bench_duel_agent_a() })}</DuelHeadline>
      <AnswerCard label={m.native_bench_request_letter({ letter: 'A' })} mark="win"
        head={<MadeBy harness="claude" name={m.news_bench_duel_agent_a()} letter="A" seconds={190} />}><SampleAnswer side="a" /></AnswerCard>
      <AnswerCard label={m.native_bench_request_letter({ letter: 'B' })} mark="lose"
        head={<MadeBy harness="codex" name={m.news_bench_duel_agent_b()} letter="B" seconds={45} />}><SampleAnswer side="b" /></AnswerCard>
    </Animated.View>}
  </View>;
}

// As cores são da página de exemplo, não do tema: cada agente escolhe as suas.
const FLAGS = ['#ff6242', '#ffd23f', '#3fb68b', '#667eea'];

const styles = StyleSheet.create((theme) => ({
  // Altura do quadro final reservada: o cartão não pula quando os nomes entram.
  stage: { minHeight: 500, justifyContent: 'center', padding: theme.base.space[3], gap: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  group: { gap: theme.base.space[3] },
  question: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  answer: { minHeight: 120, justifyContent: 'center', padding: theme.base.space[4], gap: theme.base.space[2] },
  text: { fontSize: theme.base.text.sm, lineHeight: 21 },
  page: { alignItems: 'center', backgroundColor: '#fff6e5' },
  pageTitle: { fontSize: theme.base.text.xl, lineHeight: 28, fontWeight: theme.base.weight.bold, color: '#2b1038' },
  flags: { flexDirection: 'row', gap: theme.base.space[2] },
  flag: { width: 22, height: 22, borderBottomLeftRadius: 11, borderBottomRightRadius: 11 },
  line: { width: '70%', height: 5, borderRadius: 3, backgroundColor: '#2b1038' },
  short: { width: '45%' },
  fill: { flex: 1, minWidth: 0 },
}));
