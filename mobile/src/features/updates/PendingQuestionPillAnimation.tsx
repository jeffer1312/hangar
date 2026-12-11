import { useContext } from 'react';
import { Text, View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { AskReopenPill } from '../ask/AskReopenPill';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

// Roteiro do `pergunta-na-pilula`: a folha da pergunta aberta, a pessoa a fecha para ler a conversa e a pílula
// fica no canto; o toque nela traz a folha de volta na mesma pergunta.
const CYCLE = 7;
const CLOSE = 2.2;
const REOPEN = 5;
const STEPS = [CLOSE, REOPEN];
// Movimento reduzido: a conversa à vista com a pílula no canto.
const STILL = CLOSE + 0.1;
const noop = () => {};

/** A folha está aberta no instante `t` do roteiro. */
export function sheetOpenAt(t: number): boolean {
  return t < CLOSE || t >= REOPEN;
}

export function PendingQuestionPillAnimation({ width }: { width: number }) {
  const reduced = useReducedMotion();
  // Tela coberta (folha fechada, conversa por baixo): o roteiro para.
  const paused = useContext(WorkingMarkPaused);
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced || paused);
  const open = sheetOpenAt(t);
  const question = m.news_ask_pill_pergunta();
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <Text style={styles.context}>{m.news_ask_pill_contexto()}</Text>
    {open ? (
      <View style={styles.sheet}>
        <Text style={styles.step}>2/2</Text>
        <Text style={styles.question}>{question}</Text>
        <Text style={styles.option}>{m.news_ask_pill_opcao_sim()}</Text>
        <Text style={styles.option}>{m.news_ask_pill_opcao_nao()}</Text>
      </View>
    ) : (
      <View style={styles.corner}>
        <AskReopenPill total={2} step={1} onPress={noop} />
      </View>
    )}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    height: 220, padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  context: { ...theme.type.label, color: theme.tokens.text.primary },
  sheet: {
    position: 'absolute', left: 0, right: 0, bottom: 0, minHeight: 150, gap: theme.base.space[2], padding: theme.base.space[3],
    borderTopLeftRadius: theme.base.radius.lg, borderTopRightRadius: theme.base.radius.lg,
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.elevated,
  },
  step: { ...theme.type.mono, color: theme.tokens.text.secondary },
  question: { ...theme.type.label, color: theme.tokens.text.primary, fontWeight: theme.base.weight.semibold },
  option: {
    ...theme.type.label, color: theme.tokens.text.primary, padding: theme.base.space[2],
    borderRadius: theme.base.radius.md, borderWidth: 1, borderColor: theme.tokens.border.default,
  },
  corner: { position: 'absolute', right: theme.base.space[3], bottom: theme.base.space[3] },
}));
