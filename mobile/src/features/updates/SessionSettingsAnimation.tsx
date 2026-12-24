import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { PICKER_FAVORITES, type PickerRow } from '@hangar/core';
import { SessionSettingsFrame } from '../../chat/SessionSettingsFrame';
import { EffortSection } from '../../chat/SessionSettingsParts';
import { superficie } from '../../theme/superficie';
import { ModelPicker } from '../pills/ModelPicker';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const WIDTH = 390;
const HEIGHT = 584;
const CYCLE = 6.5;
const STEPS = [1.5, 3, 4.5];
const noop = () => {};
const TABS = [PICKER_FAVORITES, 'claude', 'codex', 'kimi', 'antigravity'].map((id) => ({ id }));
const MODELS = [
  { agent: 'claude', id: 'opus', label: 'Opus 5.6' },
  { agent: 'claude', id: 'sonnet', label: 'Sonnet 5.6' },
  { agent: 'claude', id: 'haiku', label: 'Haiku 5.5' },
  { agent: 'codex', id: 'sol', label: 'GPT-6.2-Sol' },
  { agent: 'codex', id: 'sol-previous', label: 'GPT-6.1-Sol' },
];
const rowsWith = (selected: string): PickerRow[] => MODELS.map((row) => ({ ...row, selected: row.id === selected }));
const CLAUDE = rowsWith('opus');
const CODEX = rowsWith('sol');

export function SessionSettingsAnimation({ width }: { width: number }) {
  const t = useScriptStep(STEPS, CYCLE, STEPS[2], useReducedMotion());
  const codex = t >= STEPS[0];
  const picked = t >= STEPS[1];
  const scale = width / WIDTH;
  return <View style={[styles.stage, { width, height: HEIGHT * scale }]} pointerEvents="none"
    accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <View style={[styles.surface, { width: WIDTH, height: HEIGHT, transform: [{ scale }] }]}>
      <SessionSettingsFrame height={HEIGHT} title={m.native_session_settings_title()} tab="model" onTab={noop} onClose={noop}>
        <ModelPicker tabs={TABS} tab={codex ? 'codex' : 'claude'} onTab={noop} rows={picked ? CODEX : CLAUDE} onPick={noop} avoidKeyboard={false}
          footer={<EffortSection model={picked ? 'GPT-6.2-Sol' : 'Opus 5.6'} effort={{ select: async () => {},
            items: ['low', 'medium', 'high'].map((label) => ({ label, selected: label === (t >= STEPS[2] ? 'high' : 'medium') })) }} />} />
      </SessionSettingsFrame>
    </View>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: { overflow: 'hidden', borderRadius: theme.base.radius.md, borderWidth: 1, borderColor: theme.tokens.border.default },
  surface: { transformOrigin: 'top left', backgroundColor: superficie(theme, 0.95) },
}));
