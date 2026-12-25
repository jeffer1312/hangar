import type { ReactNode } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { agentName, benchEffort, benchElapsed, duelCost, duelScore, type BenchDuelChoice, type BenchDuelResult } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors, withAlpha } from '../config/colors';
import { SectionCard } from '../config/SectionCard';
import { Button } from '../config/WhatsAppParts';
import { ProviderGlyph } from '../../ui/ProviderGlyph';

// As peças do duelo que a animação da novidade `duelo-de-layout` também desenha: nada aqui abre página nem fala com o servidor.

/** A moldura de uma página do duelo, com a letra dela. `mark`: o que o voto disse dela. */
export function DuelCard({ letter, mark, children }: { letter: string; mark?: 'win' | 'lose'; children: ReactNode }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  return <View style={[styles.card, { borderColor: mark === 'win' ? theme.tokens.status.success : c.borderStrong }, mark === 'lose' && styles.lost]}>
    <View style={[styles.head, { borderBottomColor: c.border }]}>
      <View style={[styles.letter, { backgroundColor: c.text }]}><Text style={[styles.letterText, { color: theme.tokens.text.inverse }]}>{letter}</Text></View>
    </View>
    {children}
  </View>;
}

/** `busy`: o voto que está indo para o servidor. */
export function DuelVoteButtons({ off, busy, onVote }: { off: boolean; busy: string | null; onVote: (choice: BenchDuelChoice) => void }) {
  return <View style={styles.votes}>
    <View style={styles.pair}>
      <View style={styles.half}><Button label={m.native_bench_duel_a_wins()} disabled={off} loading={busy === 'a'} onPress={() => onVote('a')} /></View>
      <View style={styles.half}><Button label={m.native_bench_duel_b_wins()} disabled={off} loading={busy === 'b'} onPress={() => onVote('b')} /></View>
    </View>
    <Button kind="ghost" label={m.native_bench_duel_tie()} disabled={off} loading={busy === 'tie'} onPress={() => onVote('tie')} />
  </View>;
}

export function DuelHeadline({ children }: { children: string }) {
  const c = useSettingsColors();
  return <Text accessibilityRole="header" style={[styles.headline, { color: c.text }]}>{children}</Text>;
}

/** O placar de um agente. `children`: o que vai embaixo dos números, como a miniatura da página. */
export function DuelResultCard({ result, children }: { result: BenchDuelResult; children?: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { competitor: agent } = result;
  const first = result.position === 1;
  const cost = duelCost(result);
  const status = theme.tokens.status;
  const dots = [...Array<string>(result.wins).fill(status.success), ...Array<string>(result.ties).fill(status.warning), ...Array<string>(result.losses).fill(c.borderStrong)];
  return <SectionCard>
    <View style={[styles.result, first && { backgroundColor: withAlpha(c.accent, 0.1) }]}>
      <View style={styles.row}>
        <Text style={[styles.position, { color: first ? c.accentText : c.faint }]}>{String(result.position)}</Text>
        {agent.harness ? <ProviderGlyph provider={agent.harness} size={30} /> : null}
        <View style={styles.texts}>
          <Text accessibilityRole="header" style={[styles.name, { color: c.text }]}>{agent.name}</Text>
          <Text style={[styles.small, { color: c.faint }]}>{[agent.harness ? agentName(agent.harness) : '', benchEffort(agent.effort)].filter(Boolean).join(' · ')}</Text>
        </View>
      </View>
      <View style={styles.dots}>
        {dots.map((color, i) => <View key={i} style={[styles.dot, { backgroundColor: color }]} />)}
        <Text style={[styles.body, { color: c.muted }]}>{duelScore(result)}</Text>
      </View>
      {result.agent_s !== null || cost ? <View style={styles.numbers}>
        {result.agent_s === null ? null : <Text style={[styles.small, { color: c.muted }]}>{m.native_bench_duel_time()} <Text style={{ color: c.text }}>{benchElapsed(result.agent_s)}</Text></Text>}
        {cost ? <Text style={[styles.small, { color: c.muted }]}>{m.native_bench_duel_cost()} <Text style={{ color: c.text }}>{cost}</Text></Text> : null}
      </View> : null}
      {children}
    </View>
  </SectionCard>;
}

const styles = StyleSheet.create((theme) => ({
  card: { borderWidth: 2, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  lost: { opacity: 0.38 },
  head: { flexDirection: 'row', alignItems: 'center', padding: theme.base.space[2], borderBottomWidth: 1 },
  letter: { width: 30, height: 30, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  letterText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold },
  votes: { gap: theme.base.space[2] },
  pair: { flexDirection: 'row', gap: theme.base.space[2] },
  half: { flex: 1, minWidth: 0 },
  headline: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  result: { padding: theme.base.space[4], gap: theme.base.space[3] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  position: { minWidth: 22, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, textAlign: 'center' },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  dots: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[1] },
  dot: { width: 22, height: 7, borderRadius: theme.base.radius.full },
  numbers: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[4] },
}));
