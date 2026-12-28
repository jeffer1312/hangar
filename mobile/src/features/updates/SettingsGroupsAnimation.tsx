import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import settings from '@hangar/core/src/settings-pages.json';
import * as m from '@hangar/core/src/paraglide/messages';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { SettingsGroupButton, SettingsMenuItem } from '../config/SettingsMenu';
import { useScriptStep } from './scriptStep';

const STEPS = [2];
const noop = () => {};

export function SettingsGroupsAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [inView, setInView] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const expanded = useScriptStep(STEPS, 6, 2, still) >= 2;
  return (
    <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <SettingsGroupButton title={m.native_settings_group_projects()} count={settings.groups.projects.length} expanded={expanded} onPress={noop} />
      <Animated.View style={styles.pages} entering={still ? undefined : FadeIn.duration(180)} key={String(expanded)}>
        {expanded ? <>
          <SettingsMenuItem page="project_folders" label={m.native_settings_page_project_folders()} onPress={noop} />
          <SettingsMenuItem page="sessions" label={m.settings_sessions_title()} onPress={noop} />
          <SettingsMenuItem page="placement" label={m.native_settings_page_placement()} onPress={noop} />
          <SettingsMenuItem page="worktrees" label={m.worktrees_titulo()} onPress={noop} />
          <SettingsMenuItem page="attachments" label={m.native_settings_page_attachments()} onPress={noop} />
        </> : null}
      </Animated.View>
      <SettingsGroupButton title={m.native_settings_group_agents()} count={settings.groups.agents.filter((page) => page !== 'windows').length} expanded={false} onPress={noop} />
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: { minHeight: 352, padding: theme.base.space[2], borderRadius: theme.base.radius.md,
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6) },
  pages: { paddingLeft: theme.base.space[3] },
}));
