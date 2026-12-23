import { useState } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  agentName, benchEffort, benchElapsed, duelCost, duelFailureLine, duelScore, duelVerdict, type BenchDuel, type BenchDuelResult, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors, withAlpha } from '../config/colors';
import { SectionCard } from '../config/SectionCard';
import { Button } from '../config/WhatsAppParts';
import { MachineHelp } from '../machines/MachineRows';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { DuelThumb } from './DuelPage';

/** O duelo revelado: quem a pessoa preferiu e o placar de cada agente. */
export function DuelResult({ server, duel, restarting, onRanking, onRestart }: {
  server: Server; duel: BenchDuel; restarting: boolean; onRanking: () => void; onRestart: () => void;
}) {
  const c = useSettingsColors();
  const [unsupported, setUnsupported] = useState(false);
  return <>
    <View style={styles.verdict}>
      <Text accessibilityRole="header" style={[styles.headline, { color: c.text }]}>{duelVerdict(duel)}</Text>
      {duel.asks.length === 1 && duel.total ? <Text style={[styles.body, { color: c.muted }]}>{m.bench_mobile_duel_sample()}</Text> : null}
    </View>
    {(duel.results ?? []).map((r) => <ResultCard key={r.competitor.id} server={server} duel={duel} result={r} onUnsupported={() => setUnsupported(true)} />)}
    {unsupported ? <MachineHelp>{m.native_bench_duel_no_image()}</MachineHelp> : null}
    <Button label={m.bench_mobile_duel_see_ranking()} onPress={onRanking} />
    {/* Sem duelo não há o que votar de novo. */}
    {duel.total ? <Button kind="ghost" label={m.bench_mobile_duel_vote_again()} loading={restarting} onPress={onRestart} /> : null}
  </>;
}

function ResultCard({ server, duel, result, onUnsupported }: { server: Server; duel: BenchDuel; result: BenchDuelResult; onUnsupported: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { competitor: agent } = result;
  const first = result.position === 1;
  const cost = duelCost(result);
  const status = theme.tokens.status;
  const dots = [...Array<string>(result.wins).fill(status.success), ...Array<string>(result.ties).fill(status.warning), ...Array<string>(result.losses).fill(c.borderStrong)];
  return <SectionCard>
    <View style={[styles.card, first && { backgroundColor: withAlpha(c.accent, 0.1) }]}>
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
        {result.agent_s === null ? null : <Text style={[styles.small, { color: c.muted }]}>{m.bench_mobile_duel_time()} <Text style={{ color: c.text }}>{benchElapsed(result.agent_s)}</Text></Text>}
        {cost ? <Text style={[styles.small, { color: c.muted }]}>{m.bench_mobile_duel_cost()} <Text style={{ color: c.text }}>{cost}</Text></Text> : null}
      </View> : null}
      {result.failed.map((f, i) => <Text key={i} style={[styles.small, { color: status.warning }]}>{duelFailureLine(duel, f)}</Text>)}
      {result.thumb ? <DuelThumb server={server} runId={duel.run_id} page={result.thumb} label={agent.name} onUnsupported={onUnsupported} /> : null}
    </View>
  </SectionCard>;
}

const styles = StyleSheet.create((theme) => ({
  verdict: { paddingHorizontal: theme.base.space[1], gap: theme.base.space[1.5] },
  headline: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  card: { padding: theme.base.space[4], gap: theme.base.space[3] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  position: { minWidth: 22, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, textAlign: 'center' },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  dots: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[1] },
  dot: { width: 22, height: 7, borderRadius: theme.base.radius.full },
  numbers: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[4] },
}));
