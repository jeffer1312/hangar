import { View } from 'react-native';
import Animated, { useAnimatedStyle, useReducedMotion, withTiming } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { MachineGroup, MachineRow } from '../machines/MachineRows';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const CYCLE = 6;
const LINKED = 2.6;
const STEPS = [LINKED];
const STILL = 3;
const FADE = { duration: 240 };

export function ApiKeysAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced);
  const linked = t >= LINKED;
  const badgeStyle = useAnimatedStyle(
    () => ({ opacity: reduced ? (linked ? 1 : 0.45) : withTiming(linked ? 1 : 0.45, FADE) }),
    [linked, reduced],
  );
  const uses = `${m.api_keys_feature_memory_semantic()}, ${m.api_keys_feature_jev_aux()}, ${m.api_keys_feature_voice_org()}`;

  return (
    <View
      style={[styles.stage, { width }]}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
    >
      <MachineGroup>
        <MachineRow
          title={m.api_keys_provider_openrouter()}
          description={`••••7K4M\n${linked ? uses : m.api_keys_unused()}`}
        />
      </MachineGroup>
      <Animated.View style={[styles.picker, badgeStyle]}>
        <MachineGroup>
          <MachineRow
            title={m.api_keys_semantic_key_label()}
            value={linked ? `${m.api_keys_provider_openrouter()} (••••7K4M)` : m.api_keys_semantic_disabled()}
          />
        </MachineGroup>
      </Animated.View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    padding: theme.base.space[3],
    gap: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    borderCurve: 'continuous',
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme, 0.6),
    overflow: 'hidden',
  },
  picker: {
    width: '100%',
  },
}));
