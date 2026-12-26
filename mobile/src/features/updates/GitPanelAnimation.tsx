import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { BranchCard } from '../git/BranchCard';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `painel-git-do-celular`: três commits esperando, o envio em curso e o cartão em dia.
const CYCLE = 6;
const SENDING = 1.8;
const SENT = 3;
const STEPS = [SENDING, SENT];
const STILL = 0;

const noop = () => {};

export function GitPanelAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const t = useScriptStep(STEPS, CYCLE, STILL, still);
  const sending = t >= SENDING && t < SENT;
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <BranchCard branch={m.news_branch_sample_work()} ahead={t >= SENT ? 0 : 3} behind={0} busy={sending} disabled={sending}
      onBranches={noop} onPull={noop} onSend={noop} onFetch={noop} />
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  // Altura do quadro mais alto: o cartão não pula entre os passos.
  stage: {
    minHeight: 140, padding: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
}));
