import { useMemo } from 'react';
import { Text, View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { branchChoices, commitsLeftOut, type FolderBranches } from '@hangar/core';
import { BranchRow } from '../create/BranchPage';
import { BaseField } from '../create/BranchPicker';
import { choiceText } from '../create/ChoiceParts';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `worktree-atualizada`: a branch está atrás, "Começa da branch" passa para a remota com o aviso, e a lista abre com as duas.
const CYCLE = 7;
const FETCHED = 1.6;
const LIST = 3.8;
const STEPS = [FETCHED, LIST];
// Movimento reduzido: a remota já marcada, com o aviso.
const STILL = FETCHED;

const noop = () => {};

export function WorktreeFreshAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced);
  const main = m.news_branch_sample_main();
  const upstream = m.news_branch_sample_upstream();
  const info = useMemo<FolderBranches>(() => ({ current: main, branches: [main], remotes: [], dirty: false,
    upstreams: { [main]: { upstream, ahead: 1, behind: 112 } } }), [main, upstream]);
  const base = t >= FETCHED ? upstream : main;
  const leftOut = commitsLeftOut(info, base);
  const { suggested, rest } = branchChoices(info);
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {t >= LIST ? [...suggested, ...rest].map((choice) => <BranchRow key={choice.name} choice={choice} on={choice.name === base} onPress={noop} />)
      : <>
        <BaseField info={info} base={base} disabled={false} onPress={noop} />
        {leftOut ? <Text style={[choiceText.warn, styles.note]}>{m.worktree_menu_commits_left_out({ branch: leftOut.branch, n: leftOut.ahead })}</Text> : null}
      </>}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura do quadro mais alto (a lista): o cartão não pula entre os passos.
  stage: {
    minHeight: 142, gap: theme.base.space[2], padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  note: { paddingHorizontal: theme.base.space[3] },
}));
