import { useEffect, useMemo, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, LinearTransition, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { AggSession } from '@hangar/core';
import { SessionRow } from '../sessions/SessionRow';
import { GroupBlockHeader, groupHex, SessionSectionCard } from '../sessions/SessionSection';
import type { GroupHead } from '../sessions/sessionSections';
import { CheckRow } from '../config/CheckRow';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `grupos-cores-etiquetas`: as melhorias nascem desligadas; ligada a cor por grupo, o cabeçalho e a faixa
// ganham a cor do grupo; ligado o resumo, o grupo recolhe e mostra uma bolinha por sessão.
const CYCLE = 7;
const COLORS = 1;
const SUMMARY = 2.6;
const COLLAPSE = 3.4;
const STEPS = [COLORS, SUMMARY, COLLAPSE];
// Movimento reduzido: as duas ligadas e o grupo aberto, com a cor e a etiqueta à vista.
const STILL = 3;

const noop = () => {};
export const CODE = 'ABC-12';

export function sampleRows(tests: Partial<AggSession> = {}): AggSession[] {
  const base = { serverId: 'news', serverLabel: '', serverColor: '', provider: 'claude' as const, tracked: true, branch: 'main' };
  const now = Date.now() / 1000;
  return [
    { ...base, name: m.news_linked_sample_parent(), state: 'working', label: m.news_linked_sample_task_parent(), last_activity: now - 60 },
    { ...base, name: m.news_linked_sample_child_tests(), state: 'awaiting_input', label: m.news_linked_sample_task_tests(), last_activity: now - 120, ...tests },
    { ...base, name: m.news_linked_sample_child_docs(), state: 'idle', label: m.news_linked_sample_task_docs(), last_activity: now - 180 },
  ];
}

export function GroupTagsAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const focused = useIsFocused();
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (reduced || !focused || !active) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, window.height]);
  const still = reduced || !active || !focused || !visible;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const rows = useMemo(sampleRows, []);
  const colored = t >= COLORS;
  const summary = t >= SUMMARY;
  const collapsed = t >= COLLAPSE;
  const head: GroupHead = useMemo(() => ({
    id: 'pair:news', label: `${CODE} ${m.news_linked_sample_parent()}`, machines: 1, size: rows.length,
    awaiting: rows.filter((r) => r.state === 'awaiting_input').length, collapsed, gid: 'news-group',
    tag: { label: m.news_tags_sample_account_work(), color: 'violet' }, code: CODE, members: rows,
  }), [rows, collapsed]);
  const layout = still ? undefined : LinearTransition.duration(240);
  const enter = still ? undefined : FadeIn.duration(220);
  const shown = collapsed ? [] : rows;
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <Animated.View layout={layout}>
      <GroupBlockHeader head={head} onToggle={noop} colored={colored} summary={summary} />
    </Animated.View>
    {shown.map((s, index) => <Animated.View key={s.name} layout={layout} entering={enter}>
      <SessionSectionCard index={index} total={shown.length} stripe={colored ? groupHex(head) : null}>
        <SessionRow session={s} compact mostrarServidor={false} onPress={noop} />
      </SessionSectionCard>
    </Animated.View>)}
    <Animated.View layout={layout} style={styles.options}>
      <CheckRow title={m.row_option_group_colors()} checked={colored} onToggle={noop} />
      <CheckRow title={m.row_option_collapsed_summary()} checked={summary} onToggle={noop} />
    </Animated.View>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura reservada para o quadro mais alto (o grupo aberto): o cartão não pula entre os passos.
  stage: {
    minHeight: 330, padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  options: { marginTop: theme.base.space[2] },
}));
