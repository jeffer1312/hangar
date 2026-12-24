import { useMemo } from 'react';
import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { AggSession } from '@hangar/core';
import { SessionMenuPreview, type SessionMenuPage } from '../sessions/SessionMenu';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useScriptStep } from './scriptStep';
import { useStageStill } from './useStageStill';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `menus-do-celular`: a sessão sobe dois lugares, o Continuar sozinho liga e o menu entra em Parear e volta.
const CYCLE = 7.5;
const UP = 1.2;
const UP2 = 2.0;
const AUTO = 3.2;
const PAIR = 4.6;
const BACK = 6.6;
const STEPS = [UP, UP2, AUTO, PAIR, BACK];
// Movimento reduzido: o menu com a sessão já no lugar novo e o interruptor ligado.
const STILL = 3.5;
const TOTAL = 4;

const noop = () => {};
const HANDLERS = { onRenomear: noop, onGit: noop, onWorktree: noop, onHidden: noop, onMove: noop, onAutoContinue: noop, onMachineMove: noop, onPair: noop, onExcluir: noop };

export function SessionMenuAnimation({ width }: { width: number }) {
  const { stage, still } = useStageStill();
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const auto = t >= AUTO;
  const session = useMemo((): AggSession => ({
    serverId: 'news', serverLabel: m.news_tags_sample_machine(), serverColor: '', name: m.news_tags_sample_session(), provider: 'claude', state: 'working', tracked: true,
    cwd: '/repo', worktree: true, worktree_path: '/repo-login', branch: 'main', last_activity: 1, auto_continue_off: !auto,
  }), [auto]);
  const page: SessionMenuPage = t >= PAIR && t < BACK ? 'pair' : 'menu';
  const index = t >= UP2 ? 1 : t >= UP ? 2 : 3;
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {/* Parado, o avatar que trabalha também para. */}
    <WorkingMarkPaused.Provider value={still}>
      <SessionMenuPreview {...HANDLERS} session={session} page={page} onPage={noop} place={{ index, total: TOTAL }} canMoveUp={index > 1} />
    </WorkingMarkPaused.Provider>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura do menu inteiro: a tela de Parear, mais baixa, não faz o cartão pular.
  stage: {
    minHeight: 400, paddingTop: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
