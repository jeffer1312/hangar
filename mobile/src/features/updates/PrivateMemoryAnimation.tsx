import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import * as m from '@hangar/core/src/paraglide/messages';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { MachineGroup, MachineRow } from '../machines/MachineRows';
import { useScriptStep } from './scriptStep';

const steps = [1.8];

export function PrivateMemoryAnimation({ width }: { width: number }) {
  const stage = useRef<View>(null);
  const { height } = useWindowDimensions();
  const paused = useContext(WorkingMarkPaused);
  const focused = useIsFocused();
  const reduced = useReducedMotion();
  const [active, setActive] = useState(AppState.currentState === 'active');
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (!focused || paused || !active || reduced) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, h) => setVisible(h > 0 && y < height && y + h > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [active, focused, height, paused, reduced]);
  const still = reduced || paused || !focused || !active || !visible;
  const enabled = useScriptStep(steps, 6, 5, still) >= steps[0];
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={{ width, minHeight: 175 }}>
      <MachineGroup>
        <MachineRow title={m.memory_beta_mobile()} value={enabled ? m.memory_beta_on() : m.memory_beta_off()} />
        <Animated.View key={String(enabled)} entering={still ? undefined : FadeIn.duration(220)}>
          <MachineRow title={enabled ? m.memory_beta_notes() : m.memory_beta_impact()}
            description={enabled ? m.memory_beta_review() : m.memory_beta_intro()} />
        </Animated.View>
      </MachineGroup>
    </View>
  );
}
