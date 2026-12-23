import { ScrollView, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { benchCompetitorName, dropBenchCompetitor, errorText, retryBenchCompetitor, type BenchPaused, type BenchRunSummary, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors } from '../config/colors';
import { Button } from '../config/WhatsAppParts';
import { Sheet } from '../../ui/Sheet';
import { Notice, useBenchAction } from './benchLoad';

// Parar a rodada e decidir sobre o agente pausado: a página da bancada e a do pedido usam as mesmas peças.
export type Action = 'stop' | 'retry' | 'drop';

// O código do servidor que a tela sabe dizer; o resto sai com o texto que ele mandou.
export function actionFailure(e: unknown): string {
  const { code, envelope } = (e ?? {}) as { code?: string; envelope?: { msg?: unknown } };
  if (code === 'bench_run_not_active') return m.bench_mobile_stop_ended();
  if (code === 'bench_competitor_not_paused') return m.bench_mobile_paused_gone();
  return typeof envelope?.msg === 'string' && envelope.msg ? envelope.msg : errorText(e);
}

const STOP: Record<NonNullable<BenchRunSummary['kind']> | 'run', [title: () => string, body: () => string]> = {
  run: [m.bench_mobile_stop_title, m.bench_mobile_stop_body],
  duel: [m.native_bench_duel_stop_title, m.bench_mobile_duel_stop_body],
  request: [m.native_bench_request_stop_title, m.native_bench_request_stop_body],
};

export function StopSheet({ kind = 'run', onConfirm, onClose }: { kind?: keyof typeof STOP; onConfirm: () => void; onClose: () => void }) {
  const insets = useSafeAreaInsets();
  const c = useSettingsColors();
  const [title, body] = STOP[kind];
  return <Sheet open onDismiss={onClose}>
    <ScrollView contentContainerStyle={[styles.sheet, { paddingBottom: insets.bottom + 24 }]}>
      <Text accessibilityRole="header" style={[styles.strong, { color: c.text }]}>{title()}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{body()}</Text>
      <Button kind="danger" label={m.bench_mobile_stop()} onPress={onConfirm} />
      <Button kind="ghost" label={m.comum_cancelar()} onPress={onClose} />
    </ScrollView>
  </Sheet>;
}

const PAUSED_NOTE = { run: m.bench_mobile_paused_note, duel: m.native_bench_duel_paused_note, request: m.native_bench_request_paused_note };

export function PausedCard({ server, run, paused, reload }: { server: Server; run: BenchRunSummary; paused: BenchPaused; reload: () => void }) {
  const c = useSettingsColors();
  const [state, act] = useBenchAction<Action>(server, `paused:${run.run_id}:${paused.competitor}:${paused.since_ts ?? ''}`, reload, { failure: actionFailure });
  // Sozinho não há com quem seguir.
  const others = run.competitors.length - run.dropped.length > 1;
  return <SectionCard icon="TriangleAlert" tone="danger" title={m.bench_mobile_paused_title({ nome: benchCompetitorName(run, paused.competitor) })}
    subtitle={paused.reason || undefined}>
    <View style={styles.card}>
      <Text style={[styles.small, { color: c.muted }]}>{PAUSED_NOTE[run.kind ?? 'run']()}</Text>
      {state.error ? <Notice text={state.error} error flush /> : null}
      {run.capped ? <Text style={[styles.small, { color: c.muted }]}>{m.bench_mobile_continue_desktop()}</Text>
        : <Button label={m.bench_mobile_retry()} loading={state.busy === 'retry'} disabled={state.busy === 'drop'}
          onPress={() => void act('retry', () => retryBenchCompetitor(server, run.run_id, paused.competitor))} />}
      {others ? <Button kind="ghost" label={m.bench_mobile_drop()} loading={state.busy === 'drop'} disabled={state.busy === 'retry'}
        onPress={() => void act('drop', () => dropBenchCompetitor(server, run.run_id, paused.competitor))} /> : null}
    </View>
  </SectionCard>;
}

const styles = StyleSheet.create((theme) => ({
  strong: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  sheet: { paddingHorizontal: theme.base.space[4], gap: theme.base.space[3] },
  card: { padding: theme.base.space[4], gap: theme.base.space[2] },
}));
