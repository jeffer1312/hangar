import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { ciFailedTrigger, type ScheduledTask } from '@hangar/core';
import { MachineGroup } from '../machines/MachineRows';
import { TaskRow } from '../scheduledTasks/TaskRow';
import { useSettingsColors } from '../config/colors';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { defaultPrompt } from '../scheduledTasks/webhookText';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const STEPS = [3];
const noop = () => {};
export function ScheduledWebhookAnimation({ width }: { width: number }) {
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
  const arrived = t >= 3;
  const task = useMemo<ScheduledTask>(() => ({
    id: 'news-webhook', revision: 1, name: m.scheduled_webhook_default_name(), prompt: defaultPrompt(), enabled: true,
    schedule: { kind: 'webhook', ...ciFailedTrigger() }, webhook: { problem: null, last_at: arrived ? '2026-12-26T14:05:00-03:00' : null, repo: null },
    target: { kind: 'new', launch: {}, worktree: false }, next_run_at: null, last_run_at: null,
    last_status: arrived ? 'sent' : 'never', last_error: null, last_session: null,
  }), [arrived]);
  return <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
    <MachineGroup>
      <TaskRow task={task} timezone="America/Sao_Paulo" onEdit={noop} onToggle={noop} onRun={noop} onDelete={noop} onOpen={noop} />
    </MachineGroup>
    {arrived ? <Animated.View entering={still ? undefined : FadeIn.duration(220)} style={[styles.banner, { borderColor: c.accentText }]}>
      <Text style={[styles.bannerText, { color: c.accentText }]}>{m.scheduled_news_session()}</Text>
    </Animated.View> : null}
  </View>;
}
const styles = StyleSheet.create((theme) => ({
  stage: { minHeight: 280, padding: theme.base.space[2], gap: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden' },
  banner: { minHeight: 40, justifyContent: 'center', paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.sm, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default },
  bannerText: { fontSize: theme.base.text.xs },
}));
