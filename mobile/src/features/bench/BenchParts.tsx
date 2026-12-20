import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { benchCompetitorName, benchLiveText, benchVerdictLine, type BenchRunDetail, type BenchRunSummary } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineRow } from '../machines/MachineRows';
import { useNow } from '../../ui/useNow';

// As peças da página que a animação da novidade `bancada-de-agentes` também desenha.
export type Load<T> = { kind: 'loading' } | { kind: 'error'; text: string } | { kind: 'ok'; data: T };

export function GroupTitle({ children }: { children: string }) {
  const c = useSettingsColors();
  return <Text accessibilityRole="header" style={[styles.groupTitle, { color: c.muted }]}>{children}</Text>;
}

export function LastRunRow({ run, detail, onPress }: { run: BenchRunSummary; detail: Load<BenchRunDetail>; onPress: () => void }) {
  // A interrompida só continua pelo desktop: o motivo e o aviso no lugar do veredito.
  if (run.state === 'interrupted') {
    const why = run.error || m.native_bench_live_interrupted_note();
    return <MachineRow title={m.native_bench_interrupted_title()} description={`${why}\n${m.bench_mobile_continue_desktop()}`} onPress={onPress} />;
  }
  const verdict = detail.kind === 'ok' ? detail.data.verdict.all : null;
  const line = verdict ? benchVerdictLine(verdict, (id) => benchCompetitorName(detail.kind === 'ok' ? detail.data.summary : run, id)) : null;
  // Sem veredito, o título já é o nome da suíte: a descrição diz que não há comparação.
  const description = detail.kind === 'error' ? detail.text : detail.kind === 'loading' ? m.comum_carregando()
    : line ? line.detail ?? run.suite_name : m.bench_mobile_line_none();
  return <MachineRow title={line?.title ?? run.suite_name} description={description || undefined} onPress={onPress} />;
}

export function LiveCard({ run }: { run: BenchRunSummary }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const running = run.state === 'running';
  // O tempo andando entre um evento e outro; parado, fica o último.
  const now = useNow(running, 30000);
  const live = benchLiveText(run, now / 1000);
  const tone = running ? c.accentText : theme.tokens.status.warning;
  const pill = run.state === 'stopping' ? m.native_bench_live_stopping() : run.state === 'interrupted' ? m.native_bench_live_interrupted() : m.native_bench_live_running();
  const names = run.competitors.map((x) => x.name || x.id).join(' × ');
  return <SectionCard>
    <View style={styles.live}>
      <View style={styles.liveHead}>
        <Text style={[styles.strong, { color: c.text }]} numberOfLines={2}>{run.suite_name}</Text>
        <Text style={[styles.pill, { color: tone, borderColor: withAlpha(tone, 0.5) }]}>{pill}</Text>
      </View>
      {names ? <Text style={[styles.small, { color: c.muted }]}>{names}</Text> : null}
      <View accessible accessibilityRole="progressbar" accessibilityLabel={m.native_bench_pill_aria({ feitas: String(live.finished), total: String(live.total) })}
        accessibilityValue={{ min: 0, max: live.total, now: live.finished }} style={[styles.track, { backgroundColor: c.border }]}>
        <View style={[styles.fill, { width: `${Math.round(live.progress * 100)}%` as const, backgroundColor: tone }]} />
      </View>
      <View style={styles.liveFoot}>
        <Text style={[styles.small, { color: c.text }]}>{live.line}</Text>
        <Text style={[styles.small, { color: c.text }]}>{live.spent}</Text>
      </View>
      {live.failed ? <Text style={[styles.small, { color: theme.tokens.status.warning }]}>{live.failed}</Text> : null}
      {run.error ? <Text selectable style={[styles.small, { color: theme.tokens.status.error }]}>{run.error}</Text> : null}
      <Text style={[styles.small, { color: c.faint }]}>{run.state === 'interrupted' ? m.native_bench_live_interrupted_note() : m.native_bench_live_note()}</Text>
    </View>
  </SectionCard>;
}

const styles = StyleSheet.create((theme) => ({
  groupTitle: { paddingHorizontal: theme.base.space[4], fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, marginBottom: -theme.base.space[2] },
  live: { padding: theme.base.space[4], gap: theme.base.space[2] },
  liveHead: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  liveFoot: { flexDirection: 'row', justifyContent: 'space-between', flexWrap: 'wrap', gap: theme.base.space[2] },
  strong: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  pill: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold, borderWidth: 1, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], overflow: 'hidden' },
  track: { height: 6, borderRadius: theme.base.radius.full, overflow: 'hidden' },
  fill: { height: '100%', borderRadius: theme.base.radius.full },
}));
