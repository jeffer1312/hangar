import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useSharedValue } from 'react-native-reanimated';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { VoiceOrb } from '../voice/VoiceOrb';
import type { VoiceOrbForm } from '../voice/voiceOrbFrame';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `orbe-da-voz`: um pedido do começo ao fim, com a forma da orbe em cada momento.
const STEP = 1.8;
const SCRIPT: readonly (readonly [VoiceOrbForm, () => string])[] = [
  ['idle', m.native_voice_orb_ready],
  ['listen', () => `“${m.news_voice_providers_asked()}”`],
  ['think', m.live_voice_status_thinking],
  ['act', m.live_voice_status_working],
  ['ok', m.news_voice_providers_done],
  ['speak', m.live_voice_status_voice],
];
const STEPS = SCRIPT.map((_, i) => i * STEP);
const STILL = 4 * STEP;
const LEVEL = 0.6;

export function VoiceOrbAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const { stage, still } = useStage();
  const t = useScriptStep(STEPS, SCRIPT.length * STEP, STILL, still);
  const level = useSharedValue(LEVEL);
  const [form, label] = SCRIPT[Math.min(SCRIPT.length - 1, Math.floor(t / STEP))];
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <Text style={[styles.label, { color: form === 'ok' ? theme.tokens.status.success : form === 'listen' ? theme.tokens.accent.base : theme.tokens.text.primary }]} numberOfLines={1}>{label()}</Text>
    <WorkingMarkPaused.Provider value={still}><VoiceOrb form={form} radius={40} level={level} /></WorkingMarkPaused.Provider>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    alignItems: 'center', gap: theme.base.space[4], paddingVertical: theme.base.space[5], paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.md, borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  label: { ...theme.type.control, textAlign: 'center' },
}));
