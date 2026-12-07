import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { useIsFocused } from 'expo-router/react-navigation';
import { useSettingsColors } from '../config/colors';
import { ResourceCatalogRow } from '../config/resource-catalog-row';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const steps = [3];
export function ResourceCatalogAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const covered = useContext(WorkingMarkPaused);
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const { height: windowHeight } = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => {
    const sub = AppState.addEventListener('change', state => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (reduced || covered || !focused || !active) {
      setVisible(false);
      return;
    }
    let mounted = true;
    const measure = () => stage.current?.measureInWindow((_x, y, _width, height) => {
      if (mounted) setVisible(height > 0 && y < windowHeight && y + height > 0);
    });
    measure();
    const interval = setInterval(measure, 500);
    return () => { mounted = false; clearInterval(interval); };
  }, [reduced, covered, focused, active, windowHeight]);
  const still = reduced || covered || !focused || !active || !visible;
  const tool = useScriptStep(steps, 6, 4, still) >= 3;
  const item = tool
    ? { name: 'sessions', description: m.native_catalog_sample_sessions(), catalog: 160, load: null }
    : { name: 'hangar-preview', description: m.native_catalog_sample_preview(), catalog: 300, load: 3200 };
  return <View ref={stage} collapsable={false} style={{ width, minHeight: 155, padding: theme.base.space[3] }} accessible={false}>
    <Text style={{ color: c.text, fontSize: theme.base.text.sm }}>{tool ? m.native_catalog_mcp() : m.native_catalog_skills()}</Text>
    <Animated.View key={item.name} entering={still ? undefined : FadeIn.duration(180)}>
      <ResourceCatalogRow item={item} expanded />
    </Animated.View>
  </View>;
}
