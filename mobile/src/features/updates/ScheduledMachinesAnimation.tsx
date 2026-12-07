import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, LinearTransition, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { serverColor, type ScheduledTask } from '@hangar/core';
import { MachineGroup } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { SettingRow } from '../create/SettingRow';
import { Segmented } from '../config/Segmented';
import { TaskRow, type TaskMachine } from '../scheduledTasks/TaskRow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `tarefas-de-todas-as-maquinas`: as tarefas das duas máquinas juntas, o filtro escolhe uma, e na volta a
// máquina que não respondeu aparece no aviso.
const CYCLE = 7.5;
const FILTER = 2.5;
const OFFLINE = 5;
const STEPS = [FILTER, OFFLINE];
// Movimento reduzido: as duas máquinas juntas.
const STILL = 0;
const ZONE = 'America/Sao_Paulo';

const noop = () => {};

function sampleTask(id: string, name: string, prompt: string, time: string, weekdays: number[], next: string): ScheduledTask {
  return {
    id, revision: 1, name, prompt, enabled: true, schedule: { kind: 'weekly', time, weekdays },
    target: { kind: 'new', launch: {}, worktree: false }, next_run_at: next, last_run_at: null,
    last_status: 'sent', last_error: null, last_session: null,
  };
}

export function ScheduledMachinesAnimation({ width }: { width: number }) {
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
  const one = t >= FILTER && t < OFFLINE;
  const offline = t >= OFFLINE;
  const [home, server] = useMemo<[TaskMachine, TaskMachine]>(() => [
    { id: 'news-home', label: m.news_scheduled_machine_home(), color: serverColor('news-home'), icon: 'House' },
    { id: 'news-server', label: m.news_scheduled_machine_server(), color: serverColor('news-server'), icon: 'Server' },
  ], []);
  const tasks = useMemo(() => [
    { machine: home, task: sampleTask('home', m.scheduled_news_name(), m.scheduled_news_prompt(), '09:00', [1, 2, 3, 4, 5], '2026-12-07T09:00:00-03:00') },
    { machine: server, task: sampleTask('server', m.news_scheduled_backup_name(), m.news_scheduled_backup_prompt(), '23:00', [0, 1, 2, 3, 4, 5, 6], '2026-12-06T23:00:00-03:00') },
  ], [home, server]);
  const shown = one ? tasks.filter(({ machine }) => machine === server) : tasks;
  const layout = still ? undefined : LinearTransition.duration(260);
  const enter = still ? undefined : FadeIn.duration(240);
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <MachineGroup><SettingRow icon="Server" label={m.scheduled_server()} value={one ? server.label : m.scheduled_all_machines()}
      actions={[{ id: 'all', title: m.scheduled_all_machines(), state: one ? 'off' : 'on' },
        ...[home, server].map((s) => ({ id: s.id, title: s.label, state: one && s === server ? 'on' as const : 'off' as const }))]}
      onAction={noop} /></MachineGroup>
    <Segmented<'all' | 'on' | 'off'> label={m.scheduled_title()} value="all" minHeight={44} onChange={noop} options={[
      { v: 'all', label: m.scheduled_all() }, { v: 'on', label: m.scheduled_active() }, { v: 'off', label: m.scheduled_paused() },
    ]} />
    {offline ? <Animated.View entering={enter}><Notice text={m.scheduled_machine_offline({ machine: m.news_scheduled_machine_laptop() })} error /></Animated.View> : null}
    <MachineGroup>{shown.map(({ machine, task }) => <Animated.View key={task.id} layout={layout} entering={enter}>
      <TaskRow task={task} timezone={ZONE} machine={machine} onEdit={noop} onToggle={noop} onRun={noop} onDelete={noop} />
    </Animated.View>)}</MachineGroup>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura do quadro mais alto (aviso e duas tarefas): o cartão não pula entre os passos.
  stage: {
    minHeight: 520, gap: theme.base.space[2], padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
