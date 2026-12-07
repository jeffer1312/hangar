import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, LinearTransition, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { AggSession } from '@hangar/core';
import { SessionRow } from '../sessions/SessionRow';
import { SessionSectionCard } from '../sessions/SessionSection';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `sessao-da-tarefa-agendada`: na hora marcada a conversa da tarefa entra na lista com o nome dela e o
// relógio; termina o pedido e fica parada, com a próxima vez no relógio.
const CYCLE = 6.5;
const OPEN = 1.4;
const DONE = 4.2;
const STEPS = [OPEN, DONE];
// Movimento reduzido: a conversa da tarefa já na lista, parada.
const STILL = 5;

const noop = () => {};

/** Amanhã às 9h no fuso do aparelho: a tarefa diária acabou de rodar. */
function tomorrowNine(): string {
  const at = new Date();
  at.setDate(at.getDate() + 1);
  at.setHours(9, 0, 0, 0);
  return at.toISOString();
}

function sampleRows(): AggSession[] {
  const base = { serverId: 'news', serverLabel: '', serverColor: '', provider: 'claude' as const, tracked: true, state: 'idle' as const, branch: 'main' };
  const now = Date.now() / 1000;
  return [
    { ...base, name: m.news_tags_sample_session(), last_activity: now - 240 },
    { ...base, name: m.news_rename_sample_generic(), last_activity: now - 900 },
    { ...base, name: m.news_scheduled_session_name(), last_activity: now,
      scheduled: { task: 'news', name: m.scheduled_news_name(), next_run_at: tomorrowNine() } },
  ];
}

export function ScheduledSessionAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !visible;
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const rows = useMemo(sampleRows, []);
  const shown = t >= OPEN;
  const working = t >= OPEN && t < DONE;
  const list = useMemo(() => (shown ? rows : rows.slice(0, 2)).map((r) => r !== rows[2] ? r
    : working ? { ...r, state: 'working' as const, label: m.news_codex_agent_task() } : r), [rows, shown, working]);
  const layout = still ? undefined : LinearTransition.duration(260);
  const enter = still ? undefined : FadeIn.duration(240);
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {list.map((s, index) => <Animated.View key={s.name} layout={layout} entering={s === list[2] ? enter : undefined}>
      <SessionSectionCard index={index} total={list.length}>
        <SessionRow session={s} compact mostrarServidor={false} onPress={noop} />
      </SessionSectionCard>
    </Animated.View>)}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura do quadro mais alto (três linhas, a nova trabalhando): o cartão não pula entre os passos.
  stage: {
    minHeight: 232, padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
