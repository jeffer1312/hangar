import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { ScheduledTask } from '@hangar/core';
import { MachineGroup } from '../machines/MachineRows';
import { TaskRow } from '../scheduledTasks/TaskRow';
import { useSettingsColors } from '../config/colors';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const STEPS = [3];
const noop = () => {};
export function ScheduledHiddenAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const c = useSettingsColors();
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
  const t = useScriptStep(STEPS, 6, 3, still);
  const alerted = t >= 3;
  const task = useMemo<ScheduledTask>(() => ({
    id: 'news-hidden', revision: 1, name: m.news_scheduled_backup_name(), prompt: m.news_scheduled_backup_prompt(), enabled: true,
    visibility: 'hidden_notify',
    schedule: { kind: 'interval', minutes: 30 },
    target: { kind: 'new', launch: {}, worktree: false }, next_run_at: '2026-12-18T22:00:00-03:00', last_run_at: null,
    last_status: 'sent', last_error: null, last_session: null,
  }), []);
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <MachineGroup>
      <TaskRow task={task} timezone="America/Sao_Paulo" onEdit={noop} onToggle={noop} onRun={noop} onDelete={noop} onOpen={noop} />
    </MachineGroup>
    <Animated.View key={alerted ? 'alert' : 'silent'} entering={still ? undefined : FadeIn.duration(220)} style={[styles.banner, alerted && { borderColor: c.accentText }]}>
      <Text style={[styles.bannerText, { color: alerted ? c.accentText : c.muted }]}>
        {alerted ? m.scheduled_news_hidden_alert() : m.scheduled_news_hidden_silent()}
      </Text>
    </Animated.View>
  </View>;
}
const styles = StyleSheet.create((theme) => ({
  stage: { minHeight: 280, padding: theme.base.space[2], gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  banner: { minHeight: 40, justifyContent: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.sm, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default },
  bannerText: { fontSize: theme.base.text.xs },
}));
