import { Text, View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { ChatEvent, WorkSummary } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { ToolGroup } from '../../chat/tools/ToolGroup';
import { UserBubble } from '../../chat/UserBubble';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

// Roteiro do `resumo-das-ferramentas`: a conversa com uma linha por trecho de trabalho e, depois, só a conversa.
const HIDDEN_AT = 3;
const STEPS = [HIDDEN_AT];
const CYCLE = 6;

const NONE: WorkSummary = { to: '', thoughts: 0, read: 0, searched: 0, edited: 0, created: 0, ran: 0, other: 0, failures: 0, memories: 0 };
const run = (id: string, work: Partial<WorkSummary>): ChatEvent[] => [{ id, kind: 'work', work: { ...NONE, ...work } }];
const LOOKED = run('news-tools-looked', { thoughts: 5, read: 12, ran: 34 });
const FIXED = run('news-tools-fixed', { thoughts: 2, edited: 5, ran: 3 });
const noResult = () => null;
const noop = () => {};

export function ToolSummaryAnimation({ width }: { width: number }) {
  const shown = useScriptStep(STEPS, CYCLE, 0, useReducedMotion()) < HIDDEN_AT;
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <UserBubble text={m.news_tool_summary_ask()} />
    {shown ? <ToolGroup parts={LOOKED} resultOf={noResult} onAbrir={noop} /> : null}
    <Text style={styles.reply}>{m.news_tool_summary_found()}</Text>
    {shown ? <ToolGroup parts={FIXED} resultOf={noResult} onAbrir={noop} /> : null}
    <Text style={styles.reply}>{m.news_tool_summary_done()}</Text>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    minHeight: 240, gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  reply: { ...theme.type.body, color: theme.tokens.text.primary },
}));
