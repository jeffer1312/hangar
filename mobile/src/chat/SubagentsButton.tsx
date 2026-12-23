import { Pressable, Text } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { subagentsAge, subagentsBackgroundLabel, subagentsCountLabel } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { BotMark } from '../ui/BotMark';
import { DisclosureChevron } from '../ui/DisclosureChevron';
import { Icon } from '../ui/Icon';
import { useNow } from '../ui/useNow';

/** Robô, quantos subagentes rodam e há quanto tempo o mais antigo roda; o toque abre os agentes. `outlined` é a
 *  pílula do cabeçalho; `filled`, a do grupo no fim da conversa, com seta quando abre algo: `open` diz que é o grupo
 *  logo abaixo que abre. `done` e `failed` contam quem já terminou. O relógio é só dele. */
export function SubagentsButton({ count, since, variant, background = false, open, done = 0, failed = 0, onPress, testID }: {
  count: number; since: number | null; variant: 'outlined' | 'filled'; background?: boolean; open?: boolean; done?: number; failed?: number;
  onPress?: () => void; testID?: string;
}) {
  const { theme } = useUnistyles();
  const now = useNow(since !== null);
  const accent = theme.tokens.accent.base;
  const muted = theme.tokens.text.muted;
  const label = background ? subagentsBackgroundLabel(count) : subagentsCountLabel(count);
  const age = subagentsAge(since, now);
  const outlined = variant === 'outlined';
  const doneText = done ? doneLabel(done) : '';
  const failedText = failed ? failedLabel(failed) : '';
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      disabled={!onPress}
      hitSlop={outlined ? OUTLINED_HIT_SLOP : FILLED_HIT_SLOP}
      style={({ pressed }) => outlined
        ? [styles.outlined, { borderColor: `${accent}73`, backgroundColor: pressed ? theme.tokens.bg.hover : `${accent}1a` }]
        : [styles.filled, { backgroundColor: pressed ? theme.tokens.bg.hover : theme.tokens.accent.dim }]}
      accessibilityRole={onPress ? 'button' : undefined}
      accessibilityLabel={[label, age, doneText, failedText].filter(Boolean).join(', ')}
      accessibilityHint={onPress && open === undefined ? m.subagents_open_hint() : undefined}
      accessibilityState={open === undefined ? undefined : { expanded: open }}
    >
      <BotMark size={outlined ? 13 : 14} color={accent} />
      {outlined ? (
        <Text style={[styles.outlinedText, { color: accent }]} numberOfLines={1}>
          {label}
          {age ? <Text style={[styles.outlinedAge, { color: muted }]}>{` · ${age}`}</Text> : null}
        </Text>
      ) : (
        <>
          <Text style={[styles.filledLabel, { color: accent }]} numberOfLines={1}>{label}</Text>
          {age ? <Text style={[styles.filledAge, { color: muted }]}>{age}</Text> : null}
          {doneText ? <Text style={[styles.outcome, { color: theme.tokens.status.success }]}>{doneText}</Text> : null}
          {failedText ? <Text style={[styles.outcome, { color: theme.tokens.status.error }]}>{failedText}</Text> : null}
          {!onPress ? null : open === undefined ? <Icon name="ChevronRight" size={12} color={accent} />
            : <DisclosureChevron open={open} size={12} color={accent} />}
        </>
      )}
    </Pressable>
  );
}

export const doneLabel = (n: number) => (n === 1 ? m.native_agents_done_1() : m.native_agents_done({ n }));
export const failedLabel = (n: number) => (n === 1 ? m.native_tools_failed_1() : m.native_tools_failed({ n }));

// A folga amplia o toque sem empurrar a linha, mas só dentro do pai: no cabeçalho, sem espaço em cima, ela vale
// quase só para baixo.
const OUTLINED_HIT_SLOP = { top: 10, bottom: 10 };
const FILLED_HIT_SLOP = { top: 9, bottom: 9 };

const styles = StyleSheet.create((theme) => ({
  outlined: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    minHeight: 24,
    flexShrink: 1,
    paddingHorizontal: theme.base.space[2],
    borderWidth: 1,
    borderRadius: theme.base.radius.full,
  },
  outlinedText: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  outlinedAge: { fontWeight: theme.base.weight.normal },
  filled: {
    flexDirection: 'row', alignItems: 'center', alignSelf: 'flex-start', gap: theme.base.space[1.5], maxWidth: '100%',
    minHeight: 26, paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm,
  },
  filledLabel: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  outcome: { flexShrink: 0, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  filledAge: { flexShrink: 0, fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
}));
