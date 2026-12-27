import { useMemo } from 'react';
import { Text, View } from 'react-native';
import Animated, { FadeIn, FadeInDown } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { composeWithContextRefs, MODEL_QUERY_MIN, modelDisplay, modelRefFrom, type ModelMention } from '@hangar/core';
import { ComposerBox } from '../../chat/ComposerField';
import { SessionMentionSuggest } from '../../chat/SessionMentionSuggest';
import { SubagentGroup } from '../../chat/SubagentCard';
import type { Subagent } from '../../chat/SubagentRow';
import { UserBubble } from '../../chat/UserBubble';
import { ContextRefTray } from '../../ui/ContextRefTray';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `modelo-com-arroba`: o @ digitado no meio da frase abre a lista do modelo, a escolha vira a etiqueta
// acima do campo e o nome na frase, o resto é digitado, e a mensagem enviada ganha embaixo o subagente trabalhando.
const CYCLE = 9;
const TYPE = 0.5;
const PICK = 3.2;
const REST = 3.7;
const SEND = 5.4;
const CHILD = 6.1;
const TYPE_GAP = 0.06;
// Movimento reduzido: a mensagem enviada e o subagente já trabalhando.
const STILL = CHILD + 2.5;
const QUERY = '@opus';
const OPUS = 'claude-opus-5-6';
const NAME = modelDisplay('claude', OPUS);
const noop = () => {};

const typingSteps = (start: number, text: string) => Array.from(text, (_, i) => start + i * TYPE_GAP);
const typedAt = (t: number, start: number, text: string) => Array.from(text).filter((_, i) => t >= start + i * TYPE_GAP).join('');

/** O campo, a lista, a etiqueta e o subagente no instante `t`; `elapsed` nulo = ainda sem subagente. */
export function frameAt(t: number, before: string, after: string) {
  const typed = typedAt(t, TYPE, before + QUERY);
  const picked = t >= PICK;
  const sent = t >= SEND;
  return {
    field: sent ? '' : picked ? before + NAME + typedAt(t, REST, after) : typed,
    query: !picked && typed.length - before.length > MODEL_QUERY_MIN ? typed.slice(before.length + 1) : null,
    chip: picked && !sent,
    sent,
    elapsed: t >= CHILD ? Math.floor(t - CHILD) : null,
  };
}

export function ModelMentionAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const before = m.news_model_mention_sample_before();
  const after = m.news_model_mention_sample_after();
  const steps = useMemo(() => [...typingSteps(TYPE, before + QUERY), PICK, ...typingSteps(REST, after), SEND, CHILD, CHILD + 1, CHILD + 2], [before, after]);
  const { field, query, chip, sent, elapsed } = frameAt(useScriptStep(steps, CYCLE, STILL, still), before, after);
  const opus = { model: OPUS, name: NAME, account: null, accountLabel: '', usedPct: null, auto: false };
  const rows: ModelMention[] = [
    { ...opus, provider: 'claude', auto: true },
    { ...opus, provider: 'claude', account: 'sample', accountLabel: m.news_model_mention_account(), usedPct: 11 },
    { ...opus, provider: 'antigravity' },
  ];
  const ref = modelRefFrom(rows[0], []);
  const child: Subagent = {
    call: { name: m.news_model_mention_task(), provider: 'claude', model: OPUS, account: null, ts: null, opened: true }, row: undefined, phase: 'working',
  };
  return (
    <WorkingMarkPaused.Provider value={still}>
      <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
        {sent ? (
          <Animated.View entering={still ? undefined : FadeInDown.duration(220)}>
            <UserBubble text={composeWithContextRefs([ref], before + NAME + after)} />
          </Animated.View>
        ) : null}
        {elapsed !== null ? (
          <Animated.View entering={still ? undefined : FadeIn.duration(220)}>
            <SubagentGroup items={[child]} elapsed={elapsed} onOpen={noop} />
          </Animated.View>
        ) : null}
        <View><ComposerBox focused={!!field}
          popup={<SessionMentionSuggest query={query} sessions={[]} modelGroups={[{ name: NAME, rows }]} onPickSession={noop} />}>
          {chip ? (
            <Animated.View entering={still ? undefined : FadeIn.duration(180)}>
              <ContextRefTray refs={[{ ...ref, draftId: 'sample' }]} draftKey="" />
            </Animated.View>
          ) : null}
          {/* Texto no lugar do campo: a miniatura não abre o teclado. */}
          <Text style={[styles.field, !field && styles.placeholder]}>{field || m.composer_mensagem_para({ nome: 'Claude' })}</Text>
        </ComposerBox></View>
      </View>
    </WorkingMarkPaused.Provider>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Altura da lista aberta, com o conteúdo no pé: ela cresce para cima e o cartão não pula.
  stage: {
    minHeight: 288, justifyContent: 'flex-end', gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.md,
    borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  field: { padding: theme.base.space[3], fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  placeholder: { color: theme.tokens.text.muted },
}));
