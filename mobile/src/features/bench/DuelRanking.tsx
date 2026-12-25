import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { benchDuelFailure, benchEffort, benchPct, duelCount, getBenchDuelRanking, type BenchDuelRanking, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSettingsColors } from '../config/colors';
import { MachineGroup, MachineHelp } from '../machines/MachineRows';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { useBenchFeed } from './benchFeed';
import { Track } from './BenchParts';
import { Status, useLoad } from './benchLoad';

/** De quem a pessoa mais gosta, somando os duelos já revelados. */
export function DuelRanking({ server }: { server: Server }) {
  const c = useSettingsColors();
  const feed = useBenchFeed(server.id);
  const [load, reload] = useLoad<BenchDuelRanking>(() => getBenchDuelRanking(server), `${server.id}|${server.baseUrl}`,
    { refresh: feed?.duel ? `${feed.duel.run_id}:${feed.duel.revision}` : '', failure: (e) => benchDuelFailure(e).text });
  return <Status load={load} retry={reload}>{(d) => <>{d.rows.length ? <>
    <View style={styles.head}>
      <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.native_bench_duel_ranking_title()}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{m.native_bench_duel_ranking_sub()}</Text>
    </View>
    <MachineGroup>{d.rows.map((r, i) => <View key={`${r.harness}|${r.engine ?? ''}|${r.model}|${r.effort ?? ''}|${i}`} style={[styles.row, { borderTopColor: c.border }]}>
      <View style={styles.line}>
        <Text style={[styles.position, { color: r.position === 1 ? c.accentText : c.faint }]}>{String(r.position)}</Text>
        {r.harness ? <ProviderGlyph provider={r.harness} size={22} /> : null}
        <Text style={[styles.name, { color: c.text }]}>{[r.name, benchEffort(r.effort)].filter(Boolean).join(' · ')}</Text>
        <Text style={[styles.pct, { color: c.text }]}>{benchPct(r.pct)}</Text>
      </View>
      <Track value={r.pct / 100} color={c.accent} />
      <Text style={[styles.small, { color: c.muted }]}>{duelCount(r.duels)}</Text>
    </View>)}</MachineGroup>
    <MachineHelp>{m.native_bench_duel_ranking_note()}</MachineHelp>
  </> : <MachineHelp>{m.native_bench_duel_ranking_empty()}</MachineHelp>}
    {d.unreadable ? <MachineHelp>{d.unreadable === 1 ? m.native_bench_duel_unreadable_one({ count: '1' }) : m.native_bench_duel_unreadable_many({ count: String(d.unreadable) })}</MachineHelp> : null}
  </>}</Status>;
}

const styles = StyleSheet.create((theme) => ({
  head: { paddingHorizontal: theme.base.space[4], gap: theme.base.space[1] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  row: { padding: theme.base.space[4], gap: theme.base.space[2], borderTopWidth: 1 },
  line: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  position: { minWidth: 20, fontSize: theme.base.text.base, fontWeight: theme.base.weight.bold, textAlign: 'center' },
  name: { flex: 1, minWidth: 0, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  pct: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
}));
