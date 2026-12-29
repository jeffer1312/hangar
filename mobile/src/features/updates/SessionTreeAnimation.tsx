import { useMemo } from 'react';
import { View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { defaultRowLayout } from '@hangar/core';
import { SessionRow } from '../sessions/SessionRow';
import { GroupBlockHeader, GroupLineRow, SessionSectionCard } from '../sessions/SessionSection';
import type { GroupHead } from '../sessions/sessionSections';
import { superficie } from '../../theme/superficie';
import { CODE, sampleRows } from './GroupTagsAnimation';
import { useScriptStep } from './scriptStep';
import { useOnScreen } from '../../ui/onScreen';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `arvore-das-sessoes`: uma sessão do grupo faz uma pergunta e é respondida, sem sair do lugar dela na árvore.
const CYCLE = 7;
const ASK = 1.4;
const ANSWER = 4.8;
const STEPS = [ASK, ANSWER];
// Movimento reduzido: a pergunta à vista.
const STILL = 3;

const noop = () => {};

export function SessionTreeAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const { ref, onLayout, visible } = useOnScreen();
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced || !visible);
  const asking = t >= ASK && t < ANSWER;
  const rows = useMemo(() => sampleRows({ provider: 'codex', state: asking ? 'awaiting_input' : 'working' }), [asking]);
  // O desenho de fábrica, e não o da pessoa: a novidade é a árvore, que ela pode ter trocado.
  const view = useMemo(() => defaultRowLayout(true).list, []);
  const head: GroupHead = {
    id: 'pair:news', label: `${CODE} ${m.news_linked_sample_parent()}`, machines: 1, size: rows.length, awaiting: asking ? 1 : 0, collapsed: false,
    gid: 'news-group', tag: null, code: CODE, members: rows,
  };
  return <View ref={ref} onLayout={onLayout} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <GroupBlockHeader home head={head} onToggle={noop} />
    {rows.map((s, i) => <SessionSectionCard homeMark={view.mark} key={s.name} index={i} total={rows.length} nested={i > 0}>
      <GroupLineRow home line={i === rows.length - 1 ? 'last' : 'member'} view={view} first={i === 0} compact>
        <SessionRow listLevel="nested" session={s} compact mostrarServidor={false} layout={view} onPress={noop} />
      </GroupLineRow>
    </SessionSectionCard>)}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
