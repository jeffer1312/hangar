import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { intlLocale, type MemoryStats } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { usePalette } from '../assistant/AssistantPageParts';
import { Grid2, StateRow } from './pageParts';
import type { Load } from './useMemoryPage';

/** Os dois números das notas; os sonhos da semana ficam na aba Sonho e o gasto do mês na aba Gasto. */
export function MemoryStatsBlock({ stats, onRetry }: { stats: Load<MemoryStats>; onRetry: () => void }) {
  // Desligada, quem avisa é o bloco dos lugares, logo abaixo.
  if (stats.kind === 'off') return null;
  if (stats.kind === 'error') return <StateRow error text={stats.text} retryLabel={m.lista_tentar_novamente()} onRetry={onRetry} />;
  const locale = intlLocale();
  const n = (v: number) => v.toLocaleString(locale);
  const data = stats.kind === 'ok' ? stats.data : null;
  return (
    <Grid2>
      <StatCard label={m.mobile_memory_stat_notes()} value={data ? n(data.notes.total) : ''}
        detail={data ? m.mobile_memory_stat_notes_new({ n: n(data.notes.new_week) }) : ''} />
      <StatCard label={m.mobile_memory_stat_uses()} value={data ? n(data.uses.search + data.uses.read) : ''}
        detail={data ? m.mobile_memory_stat_uses_detail({ search: n(data.uses.search), read: n(data.uses.read) }) : ''} />
    </Grid2>
  );
}

function StatCard({ label, value, detail }: { label: string; value: string; detail: string }) {
  const p = usePalette();
  return (
    <View style={[styles.card, { backgroundColor: p.s1, borderColor: p.line }]} accessible
      accessibilityLabel={[label, value || m.comum_carregando(), detail].filter(Boolean).join('. ')}>
      <Text style={[styles.label, { color: p.sub }]}>{label}</Text>
      <Text style={[styles.value, { color: value ? p.ink : p.ter }]} numberOfLines={1} adjustsFontSizeToFit>{value || '—'}</Text>
      {detail ? <Text style={[styles.detail, { color: p.ter }]}>{detail}</Text> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  card: { flexGrow: 1, borderRadius: theme.base.radius.lg, borderWidth: 1, padding: theme.base.space[3] },
  label: { fontSize: theme.base.text.xs, lineHeight: 18 },
  value: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'], marginTop: theme.base.space[0.5] },
  detail: { fontSize: theme.base.text.xxs, lineHeight: 16 },
}));
