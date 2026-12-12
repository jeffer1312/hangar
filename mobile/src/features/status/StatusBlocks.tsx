import { memo, useCallback, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Svg, { Line, Polygon, Polyline } from 'react-native-svg';
import { useRouter } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import { connectStageView, intlLocale, providerName, type Provider, type StatusAttention, type StatusAttentionTarget, type StatusConnectStage, type StatusExit, type StatusExitsBlock, type StatusHostBlock,
  type StatusLeftoversBlock, type StatusMachine, type StatusOutsideBlock, type StatusPoint, type StatusServerBlock, type StatusSessionsBlock,
  type StatusSlowBlock, type StatusUpdateBlock, type StatusUsage, type StatusBandPoint, type StatusPcBlock, type StatusPart, type StatusSessionUse } from '@hangar/core';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { GrowFill, Segmented } from '../usage/CostsVisuals';
import { Composition, useChartColors } from '../usage/ReportUI';
import { useSettingsColors, withAlpha } from '../config/colors';
import { INK, RADIUS, SPACE } from '../../theme/scale';
import { Block, Chip, Chips, HourColumns, Legend, Meter, MiniSpark, Mono, RingArcs, SegBar, Signal, Sparkline, bandParts, shade, useBandColors, useSeriesColors, type HourColumn } from './StatusParts';
import { attentionText, BANDS, bandName, bandsOf, bytes, duration, exitDetail, exitKindText, isHot, num, partName, pct, platformName, processName,
  sessionRows, since, stateText, updateLines, when, type MemoryGroup, type SessionFilter, type SessionSort } from './format';
import * as m from '@hangar/core/src/paraglide/messages';

export type Place = { flash?: boolean; onLayout?: (y: number) => void };

export const HealthCard = memo(function HealthCard({ attention, server, onJump }: { attention: StatusAttention[]; server?: StatusServerBlock; onJump: (target: StatusAttentionTarget) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const ok = attention.length === 0;
  const tone = ok ? theme.tokens.status.success : theme.tokens.status.warning;
  const title = ok ? m.status_health_ok() : attention.length === 1 ? m.status_health_attention_one() : m.status_health_attention({ count: String(attention.length) });
  const seen = new Map<string, number>();
  return <View style={{ padding: SPACE[4], gap: SPACE[3], backgroundColor: c.inset, borderRadius: RADIUS.lg }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
      <View style={{ width: 52, height: 52, borderRadius: RADIUS.full, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(tone, 0.18) }}>
        <Icon name={ok ? 'Check' : 'TriangleAlert'} size={24} color={tone} />
      </View>
      <View style={{ flex: 1, minWidth: 0, gap: SPACE[0.5] }}>
        <Text accessibilityRole="header" style={{ color: c.text, ...theme.type.heading }}>{title}</Text>
        {server ? <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>
          {m.status_health_sub({ uptime: since(server.started_at), version: server.version })}
        </Text> : null}
      </View>
    </View>
    {ok ? null : <View style={{ gap: SPACE[1] }}>
      {attention.map((a) => {
        const color = a.severity === 'bad' ? theme.tokens.status.error : theme.tokens.status.warning;
        const text = attentionText(a);
        // Rótulo de máquina não é único: dois itens iguais ganham o número da repetição.
        const base = `${a.code}:${a.args.join('|')}`;
        const n = seen.get(base) ?? 0;
        seen.set(base, n + 1);
        return <Pressable key={n ? `${base}#${n}` : base} accessibilityRole="button" accessibilityLabel={text}
          onPress={() => { haptic.selection(); onJump(a.target); }}
          style={({ pressed }) => ({ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingHorizontal: SPACE[3],
            borderRadius: RADIUS.sm, borderWidth: 1, borderColor: c.border, backgroundColor: pressed ? c.hover : 'transparent' })}>
          <Icon name="TriangleAlert" size={14} color={color} />
          <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.sm }}>{text}</Text>
          <Icon name="ChevronRight" size={14} color={c.faint} />
        </Pressable>;
      })}
    </View>}
  </View>;
});

function StatTile({ label, value, sub, points, color, format, a11y }: { label: string; value: string; sub?: string; points: StatusPoint[]; color: string; format: (v: number, ago: number) => string; a11y: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={{ flex: 1, minWidth: 0, padding: SPACE[3], gap: SPACE[1], backgroundColor: c.inset, borderRadius: RADIUS.lg }}>
    <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{label}</Text>
    <Text numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.7} style={{ color: c.text, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{value}</Text>
    {sub ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{sub}</Text> : null}
    <Sparkline points={points} color={color} format={format} label={a11y} />
    <View style={{ flexDirection: 'row', justifyContent: 'space-between' }}>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xxxs }}>{m.status_axis_hour_ago()}</Text>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xxxs }}>{m.status_axis_now()}</Text>
    </View>
  </View>;
}

export const ServerTiles = memo(function ServerTiles({ server, onLayout }: { server: StatusServerBlock } & Place) {
  const colors = useChartColors();
  const memAvg = server.rss_avg_bytes !== undefined ? m.status_server_avg({ value: bytes(server.rss_avg_bytes) }) : undefined;
  const cpuAvg = server.cpu_avg_pct !== undefined ? m.status_server_avg({ value: pct(server.cpu_avg_pct) }) : undefined;
  return <View onLayout={(e) => onLayout?.(e.nativeEvent.layout.y)} style={{ flexDirection: 'row', gap: SPACE[2] }}>
    <StatTile label={m.status_server_memory()} value={bytes(server.rss_bytes)} sub={memAvg} points={server.rss_series} color={colors[0]}
      a11y={[m.status_server_memory(), bytes(server.rss_bytes), memAvg].filter(Boolean).join(', ')}
      format={memoryPoint} />
    <StatTile label={m.status_server_cpu()} value={pct(server.cpu_pct)} sub={cpuAvg} points={server.cpu_series} color={colors[2]}
      a11y={[m.status_server_cpu(), pct(server.cpu_pct), cpuAvg].filter(Boolean).join(', ')}
      format={cpuPoint} />
  </View>;
});

// Fora do componente: a mesma função em todo render, para o `Sparkline` em `memo` não redesenhar.
function memoryPoint(v: number, ago: number) { return m.status_point_ago({ value: bytes(v), n: String(ago) }); }
function cpuPoint(v: number, ago: number) { return m.status_point_ago({ value: pct(v), n: String(ago) }); }

/** Meia-noite local do dia do retrato; sem data legível, a de agora. */
export function dayStartOf(iso: string): number {
  const ms = Date.parse(iso);
  const d = new Date(Number.isNaN(ms) ? Date.now() : ms);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

const MARK = 14;
const KIND_WEIGHT: Record<StatusExit['kind'], number> = { crash: 2, update: 1, requested: 0 };

/** As oito meias-noites locais que limitam os sete dias até `today`, por calendário: um dia com troca de horário
 *  não tem 24 h. */
export function weekBounds(today: number): number[] {
  return Array.from({ length: 8 }, (_, i) => {
    const d = new Date(today);
    d.setDate(d.getDate() - 6 + i);
    d.setHours(0, 0, 0, 0);
    return d.getTime();
  });
}

/** Em que dia da linha cai o instante; `-1` fora dos sete dias. */
export function dayIndex(bounds: number[], ts: number): number {
  for (let i = 0; i < 7; i++) if (ts >= bounds[i] && ts < bounds[i + 1]) return i;
  return -1;
}

/** Marcadores do mesmo dia que cairiam um sobre o outro viram um alvo só, na ordem do tempo. */
function groupExits(items: StatusExit[], bounds: number[], at: (ts: number) => number): StatusExit[][] {
  const sorted = [...items].sort((p, q) => Date.parse(p.ts) - Date.parse(q.ts));
  const groups: { day: number; x: number; items: StatusExit[] }[] = [];
  for (const e of sorted) {
    const ts = Date.parse(e.ts);
    const day = dayIndex(bounds, ts);
    const x = at(ts);
    const prev = groups[groups.length - 1];
    if (prev && prev.day === day && x - prev.x < MARK) prev.items.push(e);
    else groups.push({ day, x, items: [e] });
  }
  return groups.map((g) => g.items);
}

// `today` vem do retrato (`dayStartOf`): em `memo`, a janela vira de dia com o próximo retrato, não só quando as saídas mudam.
export const DaysCard = memo(function DaysCard({ exits, update, today, flash, onLayout }: { exits?: StatusExitsBlock; update?: StatusUpdateBlock; today: number } & Place) {
  return <Block title={m.status_days_title()} hint={daysHint(exits, today)} flash={flash} onLayout={onLayout}>
    <DaysBody exits={exits} update={update} today={today} />
  </Block>;
});

// A janela do servidor é móvel (168 h) e a linha começa à meia-noite: o que fica antes não é desenhado nem contado.
const weekExits = (exits: StatusExitsBlock | undefined, bounds: number[]) => (exits?.items ?? []).filter((e) => dayIndex(bounds, Date.parse(e.ts)) >= 0);

function daysHint(exits: StatusExitsBlock | undefined, today: number): string | undefined {
  if (!exits) return undefined;
  const items = weekExits(exits, weekBounds(today));
  const crashes = items.filter((e) => e.kind === 'crash').length;
  const updates = items.filter((e) => e.kind === 'update').length;
  return [
    crashes === 0 ? m.status_days_none() : crashes === 1 ? m.status_days_crashes_one() : m.status_days_crashes({ count: String(crashes) }),
    ...(updates === 0 ? [] : [updates === 1 ? m.status_days_updates_one() : m.status_days_updates({ count: String(updates) })]),
  ].join(' · ');
}

/** Linha dos 7 dias com as quedas e atualizações, e a atualização embaixo. */
function DaysBody({ exits, update, today }: { exits?: StatusExitsBlock; update?: StatusUpdateBlock; today: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(300);
  // O `ts` de uma saída do alvo escolhido: o retrato seguinte pode trazer outra lista e o índice mudaria de dono.
  const [picked, setPicked] = useState<string | null>(null);
  const bounds = weekBounds(today);
  const items = weekExits(exits, bounds);
  const days = bounds.slice(0, 7).map((b) => new Date(b));
  const at = (ts: number) => {
    const i = dayIndex(bounds, ts);
    return (i < 0 ? 0 : (i + (ts - bounds[i]) / (bounds[i + 1] - bounds[i])) / 7) * width;
  };
  const groups = groupExits(items, bounds, at);
  const colorOf = (e: StatusExit) => e.kind === 'crash' ? theme.tokens.status.error : e.kind === 'update' ? c.accent : c.faint;
  const details = new Map(items.map((e) => [e, exitDetail(e)]));
  const labelOf = (e: StatusExit) => `${exitKindText(e.kind)} · ${when(e.ts)}${details.get(e) ? ` · ${details.get(e)}` : ''}`;
  const sel = picked !== null ? groups.find((g) => g.some((e) => e.ts === picked)) : undefined;
  return <>
    {exits ? <>
      <View onLayout={(e) => setWidth(Math.max(1, e.nativeEvent.layout.width))} style={{ height: 52 }}>
        <View style={{ position: 'absolute', left: 0, right: 0, top: 14, height: 2, borderRadius: 1, backgroundColor: c.borderStrong }} />
        {days.map((d, i) => <View key={i} style={{ position: 'absolute', left: i / 7 * width, width: width / 7, top: 26, alignItems: 'center' }}>
          <Text numberOfLines={1} style={{ color: c.faint, fontSize: theme.base.text.xxxs }}>
            {`${d.toLocaleDateString(intlLocale(), { weekday: 'short' }).replace(/\.$/, '')} ${d.getDate()}`}
          </Text>
        </View>)}
        {days.slice(1).map((_, i) => <View key={`t${i}`} style={{ position: 'absolute', left: (i + 1) / 7 * width, top: 10, width: 1, height: 10, backgroundColor: c.border }} />)}
        {groups.map((g) => {
          const head = g[0];
          const chosen = sel === g;
          const single = g.length === 1;
          // Vários no mesmo ponto: o alvo leva a cor do mais grave e a contagem, e abre a lista do dia.
          const worst = g.reduce((w, e) => KIND_WEIGHT[e.kind] > KIND_WEIGHT[w.kind] ? e : w, head);
          const size = single ? MARK : MARK + 6;
          return <Pressable key={head.ts} accessibilityRole="button" accessibilityLabel={g.map(labelOf).join('; ')} accessibilityState={{ selected: chosen }}
            hitSlop={SPACE[4]} onPress={() => { haptic.selection(); setPicked(chosen ? null : head.ts); }}
            style={{ position: 'absolute', left: at(Date.parse(head.ts)) - size / 2, top: 15 - size / 2, width: size, height: size,
              alignItems: 'center', justifyContent: 'center',
              ...(single ? null : { borderRadius: RADIUS.full, backgroundColor: colorOf(worst), borderWidth: chosen ? 2 : 0, borderColor: c.text }) }}>
            {single
              ? <View style={{ width: head.kind === 'update' ? 10 : 12, height: head.kind === 'update' ? 10 : 12, backgroundColor: colorOf(head),
                borderRadius: head.kind === 'update' ? 2 : RADIUS.full, borderWidth: chosen ? 2 : 0, borderColor: c.text,
                transform: head.kind === 'update' ? [{ rotate: '45deg' }] : undefined }} />
              : <Text style={{ color: INK.onAccent, fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold }}>{String(g.length)}</Text>}
          </Pressable>;
        })}
      </View>
      <Legend items={[
        { label: m.status_exit_crash(), color: theme.tokens.status.error, shape: 'dot' },
        { label: m.status_exit_update(), color: c.accent, shape: 'diamond' },
        ...(items.some((e) => e.kind === 'requested') ? [{ label: m.status_exit_requested(), color: c.faint, shape: 'dot' as const }] : []),
      ]} />
      {sel ? <View style={{ gap: SPACE[3], padding: SPACE[3], borderRadius: RADIUS.sm, backgroundColor: c.hover }}>
        {sel.map((e, n) => <View key={`${e.ts}:${n}`} style={{ gap: SPACE[1] }}>
          <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{`${exitKindText(e.kind)} · ${when(e.ts)}`}</Text>
          {details.get(e) ? <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{details.get(e)}</Text> : null}
          {e.error_lines.map((line, i) => <Mono key={i} color={c.muted}>{line}</Mono>)}
        </View>)}
      </View> : null}
    </> : null}
    {update ? <UpdateRow update={update} divider={!!exits} /> : null}
  </>;
}

function UpdateRow({ update, divider }: { update: StatusUpdateBlock; divider: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const upd = updateLines(update);
  return <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingTop: SPACE[2], borderTopWidth: divider ? 1 : 0, borderTopColor: c.border }}>
    <View style={{ width: 28, height: 28, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: c.accentDim }}>
      <Icon name="ArrowUp" size={15} color={c.accentText} />
    </View>
    <View style={{ flex: 1, minWidth: 0 }}>
      <Text style={{ color: c.text, fontSize: theme.base.text.xs }}>{upd.title}</Text>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{upd.detail}</Text>
    </View>
  </View>;
}

function machineTag(mc: StatusMachine): string {
  if (mc.this_machine) return m.status_machines_this();
  if (mc.lan) return m.status_machines_lan();
  return mc.app ? platformName(mc.app.platform) : '';
}

function MachineCard({ mc }: { mc: StatusMachine }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const dot = mc.state === 'ok' ? theme.tokens.status.success : mc.state === 'down' ? theme.tokens.status.warning : c.faint;
  const state = mc.state === 'down' ? (mc.down_since ? m.status_machines_down_for({ time: since(mc.down_since) }) : m.status_machines_down())
    : mc.state === 'unknown' ? m.status_machines_unknown() : mc.latency_ms === undefined ? m.status_machines_up() : undefined;
  const tag = machineTag(mc);
  return <View style={{ padding: SPACE[3], gap: SPACE[1.5], borderRadius: RADIUS.md, borderWidth: 1, borderColor: c.border }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
      <View style={{ width: 8, height: 8, borderRadius: RADIUS.full, backgroundColor: dot }} />
      <Text numberOfLines={1} style={{ flexShrink: 1, color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{mc.label}</Text>
      {tag ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{tag}</Text> : null}
      <View style={{ flex: 1 }} />
      {state ? <Text style={{ color: mc.state === 'down' ? theme.tokens.status.warning : c.muted, fontSize: theme.base.text.xxs }}>{state}</Text>
        : <><Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_machines_latency({ ms: String(mc.latency_ms) })}</Text><Signal ms={mc.latency_ms!} /></>}
    </View>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
      <Icon name="Server" size={13} color={c.faint} />
      <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_machines_server()}</Text>
      <Mono>{mc.server_version ?? '—'}</Mono>
      {mc.outdated ? <Text style={{ color: theme.tokens.status.warning, fontSize: theme.base.text.xxxs, paddingHorizontal: SPACE[1.5], borderRadius: RADIUS.full, backgroundColor: withAlpha(theme.tokens.status.warning, 0.16) }}>{m.status_machines_outdated()}</Text> : null}
    </View>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
      <Icon name="Monitor" size={13} color={c.faint} />
      {mc.app ? <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>
        {`${m.status_machines_app()} `}<Text style={{ color: c.text }}>{`${bytes(mc.app.rss_bytes)} · ${pct(mc.app.cpu_pct)} · ${mc.app.version}`}</Text>
      </Text> : <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_machines_no_app()}</Text>}
    </View>
  </View>;
}

export const MachinesCard = memo(function MachinesCard({ machines, flash, onLayout }: { machines: StatusMachine[] } & Place) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Block title={m.status_machines_title()} hint={m.status_machines_hint()} flash={flash} onLayout={onLayout}>
    <View style={{ gap: SPACE[2] }}>{machines.map((mc) => <MachineCard key={mc.id} mc={mc} />)}</View>
    {machines.every((mc) => mc.this_machine) ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_machines_only_this()}</Text> : null}
  </Block>;
});

export const SessionsCard = memo(function SessionsCard({ sessions, flash, onLayout }: { sessions: StatusSessionsBlock } & Place) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useChartColors();
  const [mode, setMode] = useState<'provider' | 'process'>('provider');
  const dead = sessions.dead;
  // Caída não conta em `open`: uma única sessão caída daria só o vazio, sem o aviso dela.
  const chips = dead.length || sessions.asleep || sessions.queued ? <Chips>
    {dead.length ? <Chip tone="bad" text={dead.length === 1 ? m.status_sessions_dead_one({ name: dead[0].name })
      : m.status_sessions_dead({ count: String(dead.length), names: dead.map((d) => d.name).join(', ') })} /> : null}
    {sessions.asleep ? <Chip text={sessions.asleep === 1 ? m.status_sessions_asleep_one() : m.status_sessions_asleep({ count: String(sessions.asleep) })} /> : null}
    {sessions.queued ? <Chip text={sessions.oldest_queued_secs !== undefined
      ? m.status_sessions_queued_for({ count: String(sessions.queued), time: duration(sessions.oldest_queued_secs * 1000) })
      : m.status_sessions_queued({ count: String(sessions.queued) })} /> : null}
  </Chips> : null;
  if (sessions.open === 0) {
    return <Block title={m.status_sessions_title()} hint={m.status_sessions_none_hint()} flash={flash} onLayout={onLayout}>
      <View style={{ height: 6, borderRadius: RADIUS.full, backgroundColor: c.hover }} />
      <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_sessions_none()}</Text>
      {chips}
    </Block>;
  }
  const both = sessions.by_provider.length > 0 && sessions.by_process.length > 0;
  const list: StatusUsage[] = mode === 'process' && sessions.by_process.length ? sessions.by_process : sessions.by_provider.length ? sessions.by_provider : sessions.by_process;
  const nameOf = list === sessions.by_process ? processName : (key: string) => providerName(key as Provider);
  const total = sessions.by_provider.reduce((sum, u) => sum + (u.rss_bytes ?? 0), 0);
  const memory = total > 0 ? bytes(total) : '—';
  const hint = sessions.open === 1 ? m.status_sessions_hint_one({ memory }) : m.status_sessions_hint({ count: String(sessions.open), memory });
  const items = list.map((u, i) => ({ label: nameOf(u.key), value: u.rss_bytes ?? 0, color: colors[i % colors.length], detail: u.rss_bytes !== undefined ? bytes(u.rss_bytes) : '—', count: u.count }));
  return <Block title={m.status_sessions_title()} hint={hint} flash={flash} onLayout={onLayout}
    right={both ? <Segmented label={m.status_sessions_split()} value={mode} onChange={(k) => setMode(k as 'provider' | 'process')}
      options={[{ key: 'provider', label: m.status_sessions_by_provider() }, { key: 'process', label: m.status_sessions_by_process() }]} /> : undefined}>
    <SegBar label={m.status_sessions_title()} items={items} />
    <Legend items={items.map((it) => ({ label: it.label, color: it.color, extra: `${it.count} · ${it.detail}` }))} />
    {chips}
  </Block>;
});

function hourOf(iso: string) {
  return `${String(new Date(iso).getHours()).padStart(2, '0')}h`;
}

export const SlowCard = memo(function SlowCard({ slow, flash, onLayout }: { slow: StatusSlowBlock } & Place) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const nSlow = slow.hours.reduce((sum, h) => sum + h.slow, 0);
  const nErr = slow.hours.reduce((sum, h) => sum + h.errors, 0);
  const hours: HourColumn[] = slow.hours.map((h) => ({ key: h.hour_start, hour: hourOf(h.hour_start), slow: h.slow, errors: h.errors }));
  const top = Math.max(1, ...slow.top_routes.map((r) => r.count));
  return <Block title={m.status_slow_title()} hint={m.status_slow_hint({ slow: String(nSlow), errors: String(nErr) })} flash={flash} onLayout={onLayout}>
    <HourColumns hours={hours} label={m.status_slow_chart()}
      describe={(h) => m.status_slow_hour({ hour: h.hour, slow: String(h.slow), errors: String(h.errors) })} />
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: SPACE[3] }}>
      <Legend items={[{ label: m.status_slow_legend_slow(), color: theme.tokens.status.warning }, { label: m.status_slow_legend_errors(), color: theme.tokens.status.error }]} />
      {slow.watchdog.length ? <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
        <Icon name="TriangleAlert" size={12} color={c.muted} />
        <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>
          {slow.watchdog.length === 1 ? m.status_slow_watchdog_one() : m.status_slow_watchdog({ count: String(slow.watchdog.length) })}
        </Text>
      </View> : null}
    </View>
    {slow.top_routes.length ? <View style={{ gap: SPACE[1.5] }}>
      {slow.top_routes.map((r) => {
        const failed = r.last_code >= 500;
        const value = failed || r.worst_ms === undefined ? String(r.last_code) : m.status_seconds({ n: num(r.worst_ms / 1000, 1) });
        return <View key={r.route} accessible accessibilityLabel={`${r.route}: ${r.count} · ${value}`} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
          <View style={{ flex: 1, minWidth: 0 }}><Mono>{r.route}</Mono></View>
          <View style={{ width: 4 + r.count / top * 72, height: 6, borderRadius: RADIUS.full, backgroundColor: failed ? theme.tokens.status.error : theme.tokens.status.warning }} />
          <Text style={{ minWidth: 44, flexShrink: 0, textAlign: 'right', color: c.muted, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{value}</Text>
        </View>;
      })}
    </View> : null}
  </Block>;
});

export const HostCard = memo(function HostCard({ host, flash, onLayout }: { host: StatusHostBlock } & Place) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const colors = useChartColors();
  const hint = host.load ? m.status_host_hint({ load: num(host.load[0], 2), cpus: String(host.cpus) }) : m.status_host_hint_cpus({ cpus: String(host.cpus) });
  const meters: { name: string; used: number; total: number }[] = [
    { name: m.status_server_memory(), used: host.mem_total - host.mem_available, total: host.mem_total },
    ...(host.swap_total > 0 ? [{ name: m.status_host_swap(), used: host.swap_used, total: host.swap_total }] : []),
    { name: m.status_host_disk(), used: host.disk_home.used, total: host.disk_home.total },
    ...(host.disk_tmp ? [{ name: m.status_host_tmp(), used: host.disk_tmp.used, total: host.disk_tmp.total }] : []),
  ];
  const hangar = host.dir_hangar.bytes;
  const build = host.dir_build_cache.bytes;
  const used = host.disk_home.used;
  const free = Math.max(0, host.disk_home.total - used);
  // O tamanho das pastas pode ter até uma hora e o disco é de agora: as fatias nunca passam do usado, senão a
  // composição soma mais que o disco e o livre encolhe.
  const hangarShare = Math.min(hangar ?? 0, used);
  const buildShare = Math.min(build ?? 0, used - hangarShare);
  const other = used - hangarShare - buildShare;
  // Pasta ainda sem medida: o saldo a inclui, então não é "Outros" e encolheria quando a conta terminasse (como no nativo).
  const pending = (hangar === undefined && host.dir_hangar.computing) || (build === undefined && host.dir_build_cache.computing);
  const parts: { label: string; value: number | undefined; share: number; computing?: boolean; color: string }[] = [
    { label: m.status_host_dir_hangar(), value: hangar, share: hangarShare, computing: host.dir_hangar.computing, color: colors[0] },
    { label: m.status_host_dir_build(), value: build, share: buildShare, computing: host.dir_build_cache.computing, color: colors[1] },
    { label: pending ? m.native_status_disk_unclassified() : m.status_host_other(), value: other, share: other, color: colors[5] },
    { label: m.status_host_free(), value: free, share: free, color: c.hover },
  ];
  const disk = parts.map(({ label, value, share, computing, color }) => ({ label, color, value: share,
    detail: value !== undefined ? bytes(value) : computing ? m.status_host_computing() : '—' }));
  return <Block title={m.status_host_title()} hint={hint} flash={flash} onLayout={onLayout}>
    <View>{meters.map((mt) => <Meter key={mt.name} {...mt} />)}</View>
    <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_host_disk_use()}</Text>
    <Composition label={m.status_host_disk_use()} items={disk} />
    <Legend items={disk.map((d) => ({ label: d.label, color: d.color, extra: d.detail }))} />
  </Block>;
});

function Tile({ icon, color, title, value }: { icon: IconName; color: string; title: string; value: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View accessible accessibilityLabel={`${title}: ${value}`} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3], padding: SPACE[3], borderRadius: RADIUS.md, borderWidth: 1, borderColor: c.border }}>
    <View style={{ width: 32, height: 32, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.16) }}>
      <Icon name={icon} size={16} color={color} />
    </View>
    <View style={{ flex: 1, minWidth: 0 }}>
      <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{title}</Text>
      <Text style={{ color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium }}>{value}</Text>
    </View>
  </View>;
}

/** Passo da ligação embaixo do Connect: a linha "Ligando: <passo>…" com a barra do download, ou o erro e onde parou. */
function ConnectStageLine({ stage }: { stage: StatusConnectStage }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const view = connectStageView(stage);
  if (view.kind === 'ready') return null;
  if (view.kind === 'failed') return <View style={{ gap: SPACE[0.5], paddingHorizontal: SPACE[3] }}>
    <Text accessibilityLiveRegion="polite" style={{ color: theme.tokens.status.error, fontSize: theme.base.text.xs }}>{view.text}</Text>
    {view.at ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{view.at}</Text> : null}
  </View>;
  const progress = view.progress;
  return <View style={{ gap: SPACE[1], paddingHorizontal: SPACE[3] }}>
    <Text accessibilityLiveRegion="polite" style={{ color: c.muted, fontSize: theme.base.text.xs }}>{view.text}</Text>
    {progress ? <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
      <View accessibilityRole="progressbar" accessibilityLabel={view.text} accessibilityValue={{ min: 0, max: 100, now: Math.round(progress.fraction * 100), text: progress.text }}
        style={{ flex: 1, minWidth: 48, height: 6, borderRadius: RADIUS.full, overflow: 'hidden', backgroundColor: withAlpha(c.accent, 0.18) }}>
        <GrowFill percent={progress.fraction * 100} color={c.accent} height={6} />
      </View>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{progress.text}</Text>
    </View> : null}
  </View>;
}

export const OutsideCard = memo(function OutsideCard({ outside, leftovers, flash, onLayout }: { outside?: StatusOutsideBlock; leftovers?: StatusLeftoversBlock } & Place) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const good = theme.tokens.status.success;
  const warn = theme.tokens.status.warning;
  const connect = outside?.connect;
  // A mesma regra do aviso `connect_failed`: com os dois processos de pé o erro é passageiro. A ligação que parou
  // num passo é falha mesmo assim (certificado, conferência de fora), como no nativo.
  const failed = (!!connect?.error && !(connect.enabled && connect.running)) || connect?.stage?.step === 'failed';
  const tmux = leftovers?.tmux_orphans;
  const cano = leftovers?.cano_orphans;
  return <Block title={m.status_outside_title()} flash={flash} onLayout={onLayout}>
    <View style={{ gap: SPACE[2] }}>
      {connect ? <Tile icon="Globe" title={m.status_outside_connect()}
        color={failed ? theme.tokens.status.error : !connect.enabled ? c.faint : connect.running ? good : warn}
        value={failed ? m.status_connect_failed() : !connect.enabled ? m.status_off() : connect.running ? m.status_on() : m.status_connect_not_running()} /> : null}
      {connect?.stage ? <ConnectStageLine stage={connect.stage} /> : null}
      {outside?.funnel !== undefined ? <Tile icon="Network" title={m.status_outside_funnel()} color={outside.funnel ? good : c.faint}
        value={outside.funnel ? m.status_on() : m.status_off()} /> : null}
      {outside?.keyring_locked !== undefined ? <Tile icon="KeyRound" title={m.status_outside_keyring()} color={outside.keyring_locked ? warn : good}
        value={outside.keyring_locked ? m.status_keyring_locked() : m.status_keyring_unlocked()} /> : null}
    </View>
    {tmux !== undefined || cano !== undefined ? <Chips>
      {tmux !== undefined ? tmux.length ? <Chip icon="Recycle" text={m.status_leftover_tmux({ count: String(tmux.length), names: tmux.join(', ') })} />
        : <Chip icon="Check" tone="ok" text={m.status_leftover_tmux_none()} /> : null}
      {cano !== undefined ? cano ? <Chip icon="Recycle" text={cano === 1 ? m.status_leftover_cano_one() : m.status_leftover_cano({ count: String(cano) })} />
        : <Chip icon="Check" tone="ok" text={m.status_leftover_cano_none()} /> : null}
    </Chips> : null}
  </Block>;
});

/** Duas colunas de tabela à direita: valor alinhado e em algarismos de largura fixa. */
function Num({ children, color, strong }: { children: string; color?: string; strong?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Text numberOfLines={1} style={{ minWidth: 64, textAlign: 'right', color: color ?? c.text, fontSize: theme.base.text.xs,
    fontWeight: strong ? theme.base.weight.semibold : theme.base.weight.normal, fontVariant: ['tabular-nums'] }}>{children}</Text>;
}

/** O PC agora: anel de fora memória, de dentro CPU, as três faixas em cada um; embaixo, os 7 dias. */
export const PcCard = memo(function PcCard({ host, pc, exits, update, today, machine, flash, onLayout }: {
  host: StatusHostBlock; pc: StatusPcBlock; exits?: StatusExitsBlock; update?: StatusUpdateBlock; today: number;
  /** Outra máquina: o nome dela no lugar de "Este PC". */
  machine?: string;
} & Place) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const bands = bandsOf({ host, pc });
  if (!bands) return null;
  const shares = { hangar: pc.hangar, agents: pc.agents, rest: pc.rest };
  const used = host.mem_total - host.mem_available;
  const memPct = host.mem_total > 0 ? used / host.mem_total * 100 : 0;
  const label = BANDS.map((b) => `${bandName(b)}: ${bytes(shares[b].rss_bytes)}, ${pct(shares[b].cpu_pct)}`).join(' · ');
  const title = machine ? m.status_pc_title_of({ machine }) : m.status_pc_title();
  return <Block title={title} hint={m.status_pc_live()} dot={theme.tokens.status.success} flash={flash} onLayout={onLayout}>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: SPACE[4] }}>
      <View accessible accessibilityRole="image" accessibilityLabel={`${title}: ${num(memPct)} % ${m.status_pc_memory()} · ${label}`}
        style={{ width: 150, height: 150, alignSelf: 'center' }}>
        <Svg width={150} height={150}>
          <RingArcs cx={75} r={66} width={13} parts={bandParts(bands.mem, colors)} />
          <RingArcs cx={75} r={48} width={13} parts={bandParts(bands.cpu, colors)} />
        </Svg>
        <View style={{ position: 'absolute', top: 0, bottom: 0, left: 0, right: 0, alignItems: 'center', justifyContent: 'center' }}>
          <Text style={{ color: c.text, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{`${num(memPct)} %`}</Text>
          <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_pc_memory()}</Text>
        </View>
      </View>
      <View style={{ flex: 1, minWidth: 220, gap: SPACE[1.5] }}>
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
          <View style={{ width: 10 }} />
          <Text style={{ flex: 1, color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_pc_band()}</Text>
          <Num color={c.faint}>{m.status_server_memory()}</Num>
          <Num color={c.faint}>{m.status_server_cpu()}</Num>
        </View>
        {BANDS.map((b) => <View key={b} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
          <View style={{ width: 10, height: 10, borderRadius: RADIUS.xs, backgroundColor: colors[b] }} />
          <Text numberOfLines={1} style={{ flex: 1, color: c.text, fontSize: theme.base.text.sm }}>{bandName(b)}</Text>
          <Num>{bytes(shares[b].rss_bytes)}</Num>
          <Num>{pct(shares[b].cpu_pct)}</Num>
        </View>)}
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2] }}>
          <View style={{ width: 10 }} />
          <Text style={{ flex: 1, color: c.muted, fontSize: theme.base.text.sm }}>{m.status_host_free()}</Text>
          <Num color={c.muted}>{bytes(host.mem_available)}</Num>
          <Num color={c.muted}>{host.cpu_pct === undefined ? '—' : pct(Math.max(0, 100 - host.cpu_pct))}</Num>
        </View>
        <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_pc_rings()}</Text>
      </View>
    </View>
    {exits || update ? <View style={{ gap: SPACE[2], paddingTop: SPACE[3], borderTopWidth: 1, borderTopColor: c.border }}>
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'space-between', gap: SPACE[2] }}>
        <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>{m.status_days_title()}</Text>
        {exits ? <Text style={{ color: c.faint, fontSize: theme.base.text.xs }}>{daysHint(exits, today)}</Text> : null}
      </View>
      <DaysBody exits={exits} update={update} today={today} />
    </View> : null}
  </Block>;
});

/** Sessões abertas por tipo: rosca com terminal, sem terminal e dormindo. */
export const SessionsKindCard = memo(function SessionsKindCard({ items }: { items: StatusSessionUse[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const series = useSeriesColors();
  const rest = useBandColors().rest;
  const total = items.length;
  const kinds = [
    { label: m.status_kind_terminal(), n: items.filter((s) => !s.asleep && !s.headless).length, color: series.accent },
    { label: m.status_kind_headless(), n: items.filter((s) => !s.asleep && s.headless).length, color: series.green },
    { label: m.status_kind_asleep(), n: items.filter((s) => s.asleep).length, color: rest },
  ];
  return <Block title={m.status_kind_title()} hint={m.status_kind_hint()}>
    <View accessible accessibilityLabel={`${m.status_kind_title()}: ${total} · ${kinds.map((k) => `${k.label} ${k.n}`).join(' · ')}`}
      style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[4] }}>
      <Svg width={86} height={86}>
        <RingArcs cx={43} r={34} width={12} parts={kinds.map((k) => ({ value: total ? k.n / total : 0, color: k.color }))} />
      </Svg>
      <View style={{ gap: SPACE[1] }}>
        <Text style={{ color: c.text, fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, fontVariant: ['tabular-nums'] }}>{String(total)}</Text>
        {kinds.map((k) => <View key={k.label} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
          <View style={{ width: 10, height: 10, borderRadius: RADIUS.xs, backgroundColor: k.color }} />
          <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>{k.label}</Text>
          <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{String(k.n)}</Text>
        </View>)}
      </View>
    </View>
  </Block>;
});

const PART_ICON: Record<string, IconName> = { server: 'Server', app: 'Monitor', cano: 'Plug', tmux: 'Terminal', helpers: 'Workflow' };

function PartRow({ part, color }: { part: StatusPart; color: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { name, sub } = partName(part);
  const cpu = part.cpu_pct === undefined ? '—' : m.status_part_cpu({ value: pct(part.cpu_pct) });
  return <View accessible accessibilityLabel={`${name}: ${bytes(part.rss_bytes)} · ${cpu}`} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
    <View style={{ width: 30, height: 30, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.2) }}>
      <Icon name={PART_ICON[part.key] ?? 'Box'} size={15} color={color} />
    </View>
    <View style={{ flex: 1, minWidth: 0 }}>
      <Text numberOfLines={1} style={{ color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{name}</Text>
      {sub ? <Text numberOfLines={1} style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{sub}</Text> : null}
    </View>
    <MiniSpark values={part.cpu_series ?? []} color={color} width={64} height={28} />
    <View style={{ alignItems: 'flex-end', minWidth: 84 }}>
      <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{bytes(part.rss_bytes)}</Text>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{cpu}</Text>
    </View>
  </View>;
}

/** O Hangar em si: servidor, app, canos, tmux e auxiliares, cada um com a CPU da última hora. */
export const HangarPartsCard = memo(function HangarPartsCard({ pc, flash, onLayout }: { pc: StatusPcBlock } & Place) {
  const series = useSeriesColors();
  // As cores do nativo (`model::part_row`): servidor no destaque, app âmbar, canos verde, o resto neutro.
  const colorOf = (key: string) => key === 'server' ? series.accent : key === 'app' ? series.amber : key === 'cano' ? series.green : series.muted;
  return <Block title={m.status_parts_title()} hint={`${bytes(pc.hangar.rss_bytes)} · ${pct(pc.hangar.cpu_pct)}`} flash={flash} onLayout={onLayout}>
    <View style={{ gap: SPACE[3] }}>
      {pc.hangar_parts.map((p) => <PartRow key={p.key} part={p} color={colorOf(p.key)} />)}
    </View>
  </Block>;
});

const FIVE_MIN = 20;

/** CPU do PC ao vivo, empilhada pelas três faixas (porcentagem da máquina). */
export const CpuLiveCard = memo(function CpuLiveCard({ history }: { history: StatusBandPoint[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const [range, setRange] = useState<'5m' | '1h'>('5m');
  const [width, setWidth] = useState(300);
  const height = 120;
  const points = range === '5m' ? history.slice(-FIVE_MIN) : history;
  const last = history[history.length - 1];
  const tabs = <Segmented label={m.status_cpu_range()} value={range} onChange={(k) => setRange(k as '5m' | '1h')}
    options={[{ key: '5m', label: m.status_cpu_5min() }, { key: '1h', label: m.status_cpu_1h() }]} />;
  const legend = <Legend items={BANDS.map((b) => ({ label: bandName(b), color: colors[b], extra: last ? pct(last[b]) : undefined }))} />;
  if (points.length < 2) {
    return <Block title={m.status_cpu_title()} right={tabs}>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xs }}>{m.status_cpu_collecting()}</Text>
      {legend}
    </Block>;
  }
  const stack = points.map((p) => [p.hangar, p.hangar + p.agents, p.hangar + p.agents + p.rest]);
  const max = Math.min(100, Math.max(25, ...stack.map((s) => s[2] * 1.15)));
  const x = (i: number) => i / (points.length - 1) * width;
  const y = (v: number) => height - Math.min(1, v / max) * height;
  const line = (k: number) => stack.map((s, i) => `${x(i)},${y(s[k])}`).join(' ');
  const a11y = last ? m.status_cpu_chart({ hangar: pct(last.hangar), agents: pct(last.agents), rest: pct(last.rest) }) : m.status_cpu_title();
  return <Block title={m.status_cpu_title()} right={tabs}>
    <View accessible accessibilityRole="image" accessibilityLabel={a11y} onLayout={(e) => setWidth(Math.max(1, e.nativeEvent.layout.width))} style={{ height }}>
      <Svg width={width} height={height}>
        {[0.25, 0.5, 0.75].map((f) => <Line key={f} x1={0} x2={width} y1={height * f} y2={height * f} stroke={c.border} strokeWidth={1} strokeDasharray="3 5" />)}
        {[2, 1, 0].map((k) => [
          <Polygon key={`a${k}`} points={`0,${height} ${line(k)} ${width},${height}`} fill={colors[BANDS[k]]} fillOpacity={0.55} />,
          <Polyline key={`l${k}`} points={line(k)} fill="none" stroke={colors[BANDS[k]]} strokeWidth={1.5} />,
        ])}
      </Svg>
      <Text style={{ position: 'absolute', top: 0, right: 0, color: c.faint, fontSize: theme.base.text.xxxs }}>{pct(max)}</Text>
    </View>
    {legend}
  </Block>;
});

/** Onde está a memória: três colunas do tamanho de cada faixa, com as partes de cada uma. */
export const MemoryCard = memo(function MemoryCard({ groups, used, total }: { groups: MemoryGroup[]; used: number; total: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const sum = groups.reduce((s, g) => s + g.bytes, 0) || 1;
  // Cada célula pede 32 pt: a coluna com mais células define a altura das três.
  const most = Math.max(1, ...groups.map((g) => g.cells.length));
  const height = Math.max(160, most * 32 + (most - 1) * SPACE[1]);
  return <Block title={m.status_memory_title()} hint={m.status_memory_hint({ used: bytes(used), total: bytes(total) })}>
    <View style={{ flexDirection: 'row', gap: SPACE[1.5] }}>
      {groups.map((g) => {
        const cells = g.cells.length ? g.cells : [{ label: bandName(g.band), bytes: g.bytes }];
        const solid = g.band !== 'rest';
        return <View key={g.band} style={{ flex: Math.max(0.2, g.bytes / sum), minWidth: 0, gap: SPACE[1] }}>
          <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
            <View style={{ width: 8, height: 8, borderRadius: RADIUS.xs, backgroundColor: colors[g.band] }} />
            <Text numberOfLines={1} style={{ flexShrink: 1, color: c.muted, fontSize: theme.base.text.xxs }}>{`${bandName(g.band)} · ${bytes(g.bytes)}`}</Text>
          </View>
          <View style={{ height, gap: SPACE[1] }}>
            {cells.map((cell, i) => <View key={`${cell.label}:${i}`} accessible accessibilityLabel={`${bandName(g.band)}: ${cell.label}, ${bytes(cell.bytes)}`}
              style={{ flexGrow: Math.max(cell.bytes, 1), flexShrink: 1, flexBasis: 0, minHeight: 32, overflow: 'hidden', borderRadius: RADIUS.sm,
                paddingHorizontal: SPACE[1.5], paddingVertical: SPACE[1],
                backgroundColor: solid ? shade(colors[g.band], 1 - i * 0.14) : withAlpha(c.text, Math.max(0.06, 0.22 - i * 0.04)) }}>
              <Text numberOfLines={1} style={{ color: solid ? INK.onAccent : c.text, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold }}>{cell.label}</Text>
              <Text numberOfLines={1} style={{ color: solid ? INK.onAccent : c.muted, fontSize: theme.base.text.xxxs }}>{bytes(cell.bytes)}</Text>
            </View>)}
          </View>
        </View>;
      })}
    </View>
  </Block>;
});

/** Sem `onOpen` (sessão de outra máquina), a linha só informa. */
const SessionLine = memo(function SessionLine({ s, onOpen }: { s: StatusSessionUse; onOpen?: (name: string) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const hot = isHot(s);
  const state = stateText(s);
  const dot = s.asleep ? c.borderStrong : s.state === 'working' ? theme.tokens.status.success : s.state === 'awaiting_input' ? theme.tokens.status.warning : c.faint;
  const kind = `${providerName(s.provider as Provider)} · ${s.headless ? m.status_kind_headless() : m.status_table_terminal()}`;
  const age = since(s.created_at);
  const cpu = pct(s.cpu_pct);
  const memory = bytes(s.rss_bytes);
  return <Pressable disabled={!onOpen} accessibilityRole={onOpen ? 'button' : undefined} accessibilityLabel={m.status_table_row({ name: s.name, kind, state, cpu, memory, age })}
    onPress={() => { haptic.selection(); onOpen?.(s.name); }}
    style={({ pressed }) => ({ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingVertical: SPACE[2], paddingHorizontal: SPACE[2],
      borderRadius: RADIUS.sm, borderLeftWidth: 3, borderLeftColor: hot ? theme.tokens.status.warning : 'transparent', backgroundColor: pressed ? c.hover : 'transparent' })}>
    <View style={{ flex: 1, minWidth: 0, gap: SPACE[0.5] }}>
      <Text numberOfLines={1} style={{ color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{s.name}</Text>
      <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
        <View style={{ width: 7, height: 7, borderRadius: RADIUS.full, backgroundColor: dot }} />
        <Text numberOfLines={1} style={{ flexShrink: 1, color: c.muted, fontSize: theme.base.text.xxs }}>{`${state} · ${kind} · ${m.status_table_open_for({ time: age })}`}</Text>
      </View>
    </View>
    <MiniSpark values={s.cpu_series} color={hot ? theme.tokens.status.warning : colors.agents} width={56} height={22} />
    <View style={{ alignItems: 'flex-end', minWidth: 64 }}>
      <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{cpu}</Text>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{memory}</Text>
    </View>
  </Pressable>;
});

/** As sessões uma a uma: ordenar por CPU, memória ou tempo aberto e filtrar por tipo; o toque abre a conversa. */
export const SessionTableCard = memo(function SessionTableCard({ sessions, serverId, flash, onLayout }: { sessions: StatusSessionsBlock; serverId?: string } & Place) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const [filter, setFilter] = useState<SessionFilter>('all');
  const [sort, setSort] = useState<SessionSort>('cpu');
  const items = sessions.items ?? [];
  const rows = sessionRows(items, sort, filter);
  const open = useCallback((name: string) => {
    if (serverId) router.push(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}` as never);
  }, [router, serverId]);
  const memory = bytes(items.reduce((sum, s) => sum + (s.rss_bytes ?? 0), 0));
  const hint = items.length === 0 ? m.status_sessions_none_hint() : items.length === 1 ? m.status_sessions_hint_one({ memory }) : m.status_sessions_hint({ count: String(items.length), memory });
  const dead = sessions.dead;
  return <Block title={m.status_sessions_title()} hint={hint} flash={flash} onLayout={onLayout}>
    {dead.length || sessions.queued ? <Chips>
      {dead.length ? <Chip tone="bad" text={dead.length === 1 ? m.status_sessions_dead_one({ name: dead[0].name })
        : m.status_sessions_dead({ count: String(dead.length), names: dead.map((d) => d.name).join(', ') })} /> : null}
      {sessions.queued ? <Chip text={sessions.oldest_queued_secs !== undefined
        ? m.status_sessions_queued_for({ count: String(sessions.queued), time: duration(sessions.oldest_queued_secs * 1000) })
        : m.status_sessions_queued({ count: String(sessions.queued) })} /> : null}
    </Chips> : null}
    {items.length === 0 ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_sessions_none()}</Text> : <>
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[2] }}>
        <Segmented label={m.status_table_filter()} value={filter} onChange={(k) => setFilter(k as SessionFilter)}
          options={[{ key: 'all', label: m.status_table_all() }, { key: 'terminal', label: m.status_table_with_terminal() }, { key: 'headless', label: m.status_table_without_terminal() }]} />
        <Segmented label={m.status_table_sort()} value={sort} onChange={(k) => setSort(k as SessionSort)}
          options={[{ key: 'cpu', label: m.status_server_cpu() }, { key: 'memory', label: m.status_server_memory() }, { key: 'age', label: m.status_table_sort_age() }]} />
      </View>
      {rows.length ? <View>{rows.map((s) => <SessionLine key={s.name} s={s} onOpen={serverId ? open : undefined} />)}</View>
        : <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_table_empty()}</Text>}
    </>}
  </Block>;
});
