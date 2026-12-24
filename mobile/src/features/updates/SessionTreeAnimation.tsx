import { useMemo } from 'react';
import { View } from 'react-native';
import Animated, { FadeIn, LinearTransition, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { defaultRowLayout, type AggSession } from '@hangar/core';
import { SessionRow } from '../sessions/SessionRow';
import { GroupBlockHeader, GroupLineRow, SessionSectionCard, SessionSectionHeader } from '../sessions/SessionSection';
import { WAITING_SECTION_ID, type GroupHead, type SessionSection } from '../sessions/sessionSections';
import { superficie } from '../../theme/superficie';
import { CODE, sampleRows } from './GroupTagsAnimation';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `arvore-das-sessoes`: a sessão do grupo que faz uma pergunta sobe para "Esperando você" e, respondida,
// volta para o lugar dela na árvore.
const CYCLE = 7;
const ASK = 1.4;
const ANSWER = 4.8;
const STEPS = [ASK, ANSWER];
// Movimento reduzido: a que pergunta já no topo e as outras na árvore.
const STILL = 3;

const noop = () => {};
const NONE = new Map<string, never>();

export function SessionTreeAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced);
  const asking = t >= ASK && t < ANSWER;
  const rows = useMemo(() => sampleRows({ provider: 'codex', state: asking ? 'awaiting_input' : 'working' }), [asking]);
  // O desenho de fábrica, e não o da pessoa: a novidade é a árvore, que ela pode ter trocado.
  const view = useMemo(() => defaultRowLayout(true).list, []);
  const [parent, tests, docs] = rows;
  const members = asking ? [parent, docs] : rows;
  const head: GroupHead = {
    id: 'pair:news', label: `${CODE} ${m.news_linked_sample_parent()}`, machines: 1, size: rows.length, awaiting: asking ? 1 : 0, collapsed: false,
    gid: 'news-group', tag: null, code: CODE, members: rows,
  };
  const waiting: SessionSection = { id: WAITING_SECTION_ID, label: m.home_sessions_awaiting(), color: null, total: 1, collapsed: false, data: [tests],
    heads: NONE, rowGroups: NONE, liftedCodes: NONE };
  const layout = reduced ? undefined : LinearTransition.duration(240);
  const row = (s: AggSession, liftedCode: string | null) =>
    <SessionRow session={s} compact mostrarServidor={false} layout={view} liftedCode={liftedCode} onPress={noop} />;
  const items = [
    ...(asking ? [
      { key: 'waiting', node: <SessionSectionHeader section={waiting} onToggle={noop} /> },
      { key: tests.name, node: <SessionSectionCard index={0} total={1}>{row(tests, CODE)}</SessionSectionCard> },
    ] : []),
    { key: 'head', node: <GroupBlockHeader head={head} onToggle={noop} /> },
    ...members.map((s, i) => ({ key: s.name, node:
      <SessionSectionCard index={i} total={members.length} nested={i > 0}>
        <GroupLineRow line={i === members.length - 1 ? 'last' : 'member'} view={view} first={i === 0} compact>{row(s, null)}</GroupLineRow>
      </SessionSectionCard> })),
  ];
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {items.map(({ key, node }) => <Animated.View key={key} layout={layout} entering={key === 'waiting' && !reduced ? FadeIn.duration(200) : undefined}>{node}</Animated.View>)}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura do quadro mais alto, com a seção do topo: o cartão não pula entre os passos.
  stage: {
    minHeight: 330, padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
