import type { ReactNode } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  benchCompetitorName, benchDuelAsks, benchDuelPagesReady, benchEffort, benchLiveText, benchRunActive, benchRunLine, benchTasks, benchWhen,
  type BenchCompetitor, type BenchDuelSummary, type BenchExec, type BenchRunSummary,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineRow } from '../machines/MachineRows';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { useNow } from '../../ui/useNow';

// As peças da página que a animação da novidade `bancada-de-agentes` também desenha.
export type Load<T> = { kind: 'loading' } | { kind: 'error'; text: string } | { kind: 'ok'; data: T };

export function GroupTitle({ children }: { children: string }) {
  const c = useSettingsColors();
  return <Text accessibilityRole="header" style={[styles.groupTitle, { color: c.muted }]}>{children}</Text>;
}

const names = (run: BenchRunSummary) => run.competitors.map((x) => x.name || x.id).join(' × ');

/** Uma comparação que não está rodando: quem participou, como terminou e em que tarefas. `resolvable`: o aviso do agente
 *  pausado dela está nesta tela. */
export function RunRow({ run, resolvable = false, onPress }: { run: BenchRunSummary; resolvable?: boolean; onPress: () => void }) {
  const line = run.state === 'interrupted' ? null : benchRunLine(run);
  const interrupted = run.state !== 'interrupted' ? null
    : [m.bench_mobile_interrupted(), ...(run.paused.length
      ? [...run.paused.map((p) => m.bench_mobile_paused_title({ nome: benchCompetitorName(run, p.competitor) })), ...(run.capped && run.error ? [run.error] : [])]
      : [run.error || m.bench_mobile_interrupted_why()]), ...(run.paused.length && resolvable && !run.capped ? [] : [m.bench_mobile_continue_desktop()])].join('\n');
  const result = interrupted ?? (line ? [line.title, line.detail].filter(Boolean).join(' · ') : '');
  return <MachineRow title={names(run) || run.suite_name} value={benchWhen(run.created_ts)}
    description={[result, `${run.suite_name} · ${benchTasks(run.cases)}`].filter(Boolean).join('\n')} onPress={onPress} />;
}

/** Um duelo: os pedidos e em que pé está, sem dizer quem fez cada página. `stopped`: o motivo de ele ter parado no meio. */
export function DuelRow({ duel, stopped, onPress }: { duel: BenchDuelSummary; stopped?: BenchRunSummary; onPress: () => void }) {
  const votes = m.native_bench_duel_votes_done({ n: String(duel.voted), total: String(duel.total) });
  const pages = benchDuelPagesReady(duel.pages_done, duel.pages_total);
  const state = duel.stage === 'voting' ? `${m.native_bench_duel_votes_left()} · ${votes}`
    : duel.stage === 'counted' ? (duel.total ? m.native_bench_duel_votes_in() : m.bench_mobile_duel_no_matches())
    : duel.stage === 'revealed' ? m.bench_mobile_duel_revealed()
    : benchRunActive(duel.phase) || duel.phase === 'done' ? pages
    : [`${duel.phase === 'stopped' ? m.bench_mobile_stopped() : m.bench_mobile_interrupted()} · ${pages}`,
      ...(stopped?.paused.map((p) => m.bench_mobile_paused_title({ nome: benchCompetitorName(stopped, p.competitor) })) ?? []),
      stopped?.error ?? '', stopped?.paused.length ? '' : m.bench_mobile_continue_desktop()].filter(Boolean).join('\n');
  return <MachineRow title={duel.asks.join(', ') || m.native_bench_tab_duel()} value={benchWhen(duel.created_ts)} description={state} onPress={onPress} />;
}

/** O agente no alto do cartão dele: marca, nome e uma linha apagada. */
export function AgentHead({ agent, detail }: { agent: BenchCompetitor; detail?: string }) {
  const c = useSettingsColors();
  return <View style={styles.agent}>
    {agent.harness ? <ProviderGlyph provider={agent.harness} size={30} /> : null}
    <View style={styles.agentTexts}>
      <Text accessibilityRole="header" style={[styles.strong, { color: c.text }]}>{agent.name || agent.id}</Text>
      {detail ? <Text style={[styles.small, { color: c.muted }]}>{detail}</Text> : null}
    </View>
  </View>;
}

export const agentDetail = (agent: BenchCompetitor, ...rest: string[]) => [benchEffort(agent.effort), ...rest].filter(Boolean).join(' · ');

export function Track({ value, color, label, max, now }: { value: number; color: string; label?: string; max?: number; now?: number }) {
  const c = useSettingsColors();
  return <View accessible={!!label} accessibilityRole={label ? 'progressbar' : undefined} accessibilityLabel={label}
    accessibilityValue={label ? { min: 0, max, now } : undefined} style={[styles.track, { backgroundColor: c.border }]}>
    <View style={[styles.fill, { width: `${Math.round(value * 100)}%` as const, backgroundColor: color }]} />
  </View>;
}

const NO_EXECS: BenchExec[] = [];

const SUBJECT: Record<NonNullable<BenchRunSummary['kind']> | 'run', (run: BenchRunSummary) => string[]> = {
  run: (run) => [run.suite_name, benchTasks(run.cases)],
  duel: (run) => [m.native_bench_tab_duel(), benchDuelAsks(run.cases)],
  request: () => [m.native_bench_request_title()],
};

/** A comparação em andamento. `footer`: o Parar da página. */
export function LiveCard({ run, execs = NO_EXECS, footer }: { run: BenchRunSummary; execs?: BenchExec[]; footer?: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const running = run.state === 'running';
  // O tempo andando entre um evento e outro; parado, fica o último.
  const now = useNow(running, 30000);
  const live = benchLiveText(run, execs, now / 1000);
  const tone = running ? c.accentText : theme.tokens.status.warning;
  const numbers = [live.left, live.spent].filter(Boolean).join(' · ');
  return <SectionCard>
    <View style={styles.live}>
      <View style={styles.liveHead}>
        <Text style={[styles.strong, { color: c.text }]}>{names(run) || run.suite_name}</Text>
        <Text style={[styles.pill, { color: tone, borderColor: withAlpha(tone, 0.5) }]}>{running ? m.bench_mobile_running() : m.bench_mobile_stopping()}</Text>
      </View>
      <Text style={[styles.small, { color: c.muted }]}>{[...SUBJECT[run.kind ?? 'run'](run), m.bench_mobile_started({ quando: benchWhen(run.created_ts) })].join(' · ')}</Text>
      <Track value={live.progress} color={tone} label={live.ready} max={live.total} now={live.done} />
      <Text style={[styles.strong, { color: c.text }]}>{live.ready}</Text>
      {numbers ? <Text style={[styles.small, { color: c.muted }]}>{numbers}</Text> : null}
      {live.failed ? <Text style={[styles.small, { color: theme.tokens.status.warning }]}>{live.failed}</Text> : null}
      {run.error ? <Text selectable style={[styles.small, { color: theme.tokens.status.error }]}>{run.error}</Text> : null}
      {running ? <Text style={[styles.small, { color: c.faint }]}>{m.bench_mobile_note()}</Text> : null}
      {footer}
    </View>
  </SectionCard>;
}

const styles = StyleSheet.create((theme) => ({
  groupTitle: { paddingHorizontal: theme.base.space[4], fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, marginBottom: -theme.base.space[2] },
  live: { padding: theme.base.space[4], gap: theme.base.space[2] },
  liveHead: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  strong: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  pill: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold, borderWidth: 1, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], overflow: 'hidden' },
  track: { height: 6, borderRadius: theme.base.radius.full, overflow: 'hidden' },
  fill: { height: '100%', borderRadius: theme.base.radius.full },
  agent: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  agentTexts: { flex: 1, minWidth: 0 },
}));
