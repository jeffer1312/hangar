import { useState } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { duelFailureLine, duelVerdict, type BenchDuel, type BenchDuelResult, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors } from '../config/colors';
import { Button } from '../config/WhatsAppParts';
import { MachineHelp } from '../machines/MachineRows';
import { DuelThumb } from './DuelPage';
import { DuelHeadline, DuelResultCard } from './DuelParts';

/** O duelo revelado: quem a pessoa preferiu e o placar de cada agente. */
export function DuelResult({ server, duel, restarting, onRanking, onRestart }: {
  server: Server; duel: BenchDuel; restarting: boolean; onRanking: () => void; onRestart: () => void;
}) {
  const c = useSettingsColors();
  const [unsupported, setUnsupported] = useState(false);
  return <>
    <View style={styles.verdict}>
      <DuelHeadline>{duelVerdict(duel)}</DuelHeadline>
      {duel.asks.length === 1 && duel.total ? <Text style={[styles.body, { color: c.muted }]}>{m.native_bench_duel_sample()}</Text> : null}
    </View>
    {(duel.results ?? []).map((r) => <ResultCard key={r.competitor.id} server={server} duel={duel} result={r} onUnsupported={() => setUnsupported(true)} />)}
    {unsupported ? <MachineHelp>{m.native_bench_duel_no_image()}</MachineHelp> : null}
    <Button label={m.native_bench_duel_see_ranking()} onPress={onRanking} />
    {/* Sem duelo não há o que votar de novo. */}
    {duel.total ? <Button kind="ghost" label={m.native_bench_duel_vote_again()} loading={restarting} onPress={onRestart} /> : null}
  </>;
}

function ResultCard({ server, duel, result, onUnsupported }: { server: Server; duel: BenchDuel; result: BenchDuelResult; onUnsupported: () => void }) {
  const { theme } = useUnistyles();
  return <DuelResultCard result={result}>
    {result.failed.map((f, i) => <Text key={i} style={[styles.small, { color: theme.tokens.status.warning }]}>{duelFailureLine(duel, f)}</Text>)}
    {result.thumb ? <DuelThumb server={server} runId={duel.run_id} page={result.thumb} label={result.competitor.name} onUnsupported={onUnsupported} /> : null}
  </DuelResultCard>;
}

const styles = StyleSheet.create((theme) => ({
  verdict: { paddingHorizontal: theme.base.space[1], gap: theme.base.space[1.5] },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
}));
