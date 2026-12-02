import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { CodexHook } from '@hangar/core';
import { CodexHookRow } from '../config/CodexHookRow';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

// Roteiro do `hooks-no-codex`: os hooks começam desligados e o primeiro liga.
const CYCLE = 5;
const FLIP = 1.8;
const STEPS = [FLIP];
// Movimento reduzido: o primeiro já ligado.
const STILL = 3;

const noop = () => {};
const sample = (name: string, event: string, matcher: string | null): CodexHook =>
  ({ id: name, name, event, matcher, command: name, enabled: false, reason: null });
const FIRST = sample('bash-gate', 'PreToolUse', 'Bash');
const SECOND = sample('sync-skills.sh', 'SessionStart', null);

export function CodexHooksAnimation({ width }: { width: number }) {
  const t = useScriptStep(STEPS, CYCLE, STILL, useReducedMotion());
  return (
    <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <CodexHookRow hook={{ ...FIRST, enabled: t >= FLIP }} busy={false} onChange={noop} />
      <CodexHookRow hook={SECOND} busy={false} onChange={noop} />
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
