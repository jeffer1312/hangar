import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { WorkingLine } from '../../chat/LiveWork';
import { superficie } from '../../theme/superficie';
import type { OrbActivity } from '../../ui/orbFrame';
import { PauseOffScreen } from '../../ui/onScreen';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `bolinha-do-trabalho`: a linha de trabalho passa pelas cinco atividades, cada uma com o movimento dela.
const STEP = 2.6;
const SCRIPT: readonly (readonly [OrbActivity, () => string])[] = [
  ['think', m.pensamento_vivo],
  ['search', m.current_tool_search_bare],
  ['edit', m.current_tool_edit_bare],
  ['run', m.current_tool_run_bare],
  ['write', m.native_working_line],
];
const STEPS = SCRIPT.map((_, i) => i * STEP);

export function WorkingOrbAnimation({ width }: { width: number }) {
  const t = useScriptStep(STEPS, SCRIPT.length * STEP, 0, useReducedMotion());
  const [activity, label] = SCRIPT[Math.min(SCRIPT.length - 1, Math.floor(t / STEP))];
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <PauseOffScreen><WorkingLine label={label()} since={null} activity={activity} /></PauseOffScreen>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
