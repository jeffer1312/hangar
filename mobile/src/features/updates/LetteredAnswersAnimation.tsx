import { useContext, useMemo } from 'react';
import { Text, View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { composeLettered, letteredCuts } from '@hangar/core';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { ComposerBox } from '../../chat/ComposerField';
import { LetteredLine, LetteredSend } from '../../chat/LetteredLine';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `letras-clicaveis`, o mesmo do nativo: a resposta com duas perguntas, um toque na letra de cada uma, e
// a resposta curta (`1A 2B`) aparece na caixa de mensagem e o "Enviar respostas" surge com as duas marcadas.
const CYCLE = 7;
const CLICKS: readonly [number, number, string][] = [[1.6, 1, 'A'], [3.4, 2, 'B']];
// A caixa esvazia e as letras se apagam até o ciclo recomeçar.
const CLEAR = 6.4;
const STEPS = [...CLICKS.map(([at]) => at), CLEAR];
// Movimento reduzido: as duas letras marcadas, a resposta já na caixa e o Enviar à vista.
const STILL = CLEAR - 0.1;
const noop = () => {};

/** As letras marcadas no instante `t` do roteiro. */
export function picksAt(t: number): Map<number | null, string> {
  return new Map(t >= CLEAR ? [] : CLICKS.filter(([at]) => t >= at).map(([, n, letter]) => [n, letter] as const));
}

export function LetteredAnswersAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  // Tela coberta (folha fechada, conversa por baixo): o roteiro para.
  const paused = useContext(WorkingMarkPaused);
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced || paused);
  const md = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const sample = m.native_news_lettered_sample();
  // As mesmas perguntas que a conversa acharia na resposta, pelo mesmo leitor, cada linha logo abaixo da pergunta.
  const pieces = useMemo(() => {
    let from = 0;
    return letteredCuts(sample).map(([end, question]) => {
      const text = sample.slice(from, end).trim();
      from = end;
      return { text, question };
    });
  }, [sample]);
  const picks = picksAt(t);
  const answer = composeLettered(picks);
  return <View style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {pieces.map(({ text, question }) => <View key={question.number ?? 0} style={styles.question}>
      <EnrichedMarkdownText markdown={text} markdownStyle={md} flavor="github" />
      <LetteredLine question={question} picked={picks.get(question.number)} onPick={noop} prominent />
    </View>)}
    {picks.size === pieces.length ? <LetteredSend preview={answer} onSend={noop} prominent /> : null}
    <ComposerBox focused={!!answer}>
      <Text style={[styles.field, !answer && styles.placeholder]} numberOfLines={1}>
        {answer || m.composer_mensagem_para({ nome: 'Claude' })}
      </Text>
    </ComposerBox>
  </View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    gap: theme.base.space[3], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  question: { gap: theme.base.space[2] },
  field: { padding: theme.base.space[3], fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  placeholder: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted },
}));
