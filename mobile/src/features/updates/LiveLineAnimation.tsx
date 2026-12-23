import { useMemo } from 'react';
import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { currentTool, currentToolLabel, type ChatEvent } from '@hangar/core';
import { ToolGroup } from '../../chat/tools/ToolGroup';
import { workActivity } from '../../chat/liveWork';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

// Roteiro do `linha-ao-vivo`: a mesma linha pensa, lê, edita e roda um comando, somando o que já fez; no fim vira o resumo.
const STEP = 2.2;
const WORKING = 4;
const STEPS = Array.from({ length: WORKING + 1 }, (_, i) => i * STEP);
const CYCLE = STEP * (WORKING + 1) + 0.8;
// Movimento reduzido: rodando um comando, com o que já foi feito embaixo.
const STILL = STEP * (WORKING - 0.5);

const use = (id: string, tool_name: string, tool_input: Record<string, unknown>): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name, tool_input });
const PARTS: ChatEvent[] = [
  { id: 'news-live-think', kind: 'thinking', text: '' },
  use('news-live-read', 'Read', { file_path: 'app.ts' }),
  use('news-live-edit', 'Edit', { file_path: 'app.ts' }),
  use('news-live-run', 'Bash', { command: 'npm test' }),
];
const DONE: ChatEvent = { id: 'news-live-done', kind: 'tool_result', result: 'ok' };
const resultOf = () => DONE;
const noop = () => {};

export function LiveLineAnimation({ width }: { width: number }) {
  const t = useScriptStep(STEPS, CYCLE, STILL, useReducedMotion());
  const at = Math.min(WORKING, Math.floor(t / STEP));
  const parts = useMemo(() => PARTS.slice(0, at + 1), [at]);
  const work = useMemo(() => {
    if (at === WORKING) return undefined;
    const { tool_name, tool_input } = PARTS[at];
    const tool = tool_name ? currentTool(tool_name, tool_input) : null;
    return { doing: tool && currentToolLabel(tool), since: null, activity: workActivity(tool?.family, false) };
  }, [at]);
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <ToolGroup parts={parts} resultOf={resultOf} onAbrir={noop} work={work} />
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    minHeight: 72, justifyContent: 'center', padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
