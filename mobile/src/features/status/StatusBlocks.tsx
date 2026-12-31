import { memo, useCallback, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Svg, { Circle, Line, Polygon, Polyline } from 'react-native-svg';
import { useRouter } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import { connectStageView, fitBands, intlLocale, type StatusHealth, providerName, type Provider, type StatusAttention, type StatusAttentionTarget, type StatusConnectStage, type StatusExit, type StatusExitsBlock, type StatusHostBlock,
  type StatusLeftoversBlock, type StatusMachine, type StatusOutsideBlock, type StatusPoint, type StatusServerBlock, type StatusSessionsBlock,
  type StatusSlowBlock, type StatusUpdateBlock, type StatusUsage, type StatusBandPoint, type StatusPcBlock, type StatusPart, type StatusSessionUse } from '@hangar/core';
import type { RailItem } from './machines';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { GrowFill, Segmented } from '../usage/CostsVisuals';
import { Composition, useChartColors } from '../usage/ReportUI';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { Block, SessionLine, Chip, Chips, HourColumns, Legend, Meter, MiniSpark, Mono, RingArcs, SegBar, Signal, Sparkline, bandParts, useBandColors, useSeriesColors, type HourColumn } from './StatusParts';
import { attentionText, healthTitle, BANDS, bandName, bandsOf, bytes, duration, exitDetail, exitKindText, num, partName, pct, platformName, processName,
  sessionRows, since, updateLines, when, type MemoryGroup, type SessionFilter, type SessionSort } from './format';
import * as m from '@hangar/core/src/paraglide/messages';

export const HealthCard = memo(function HealthCard({ attention, server, health, expanded = true, onJump }: {
  attention: StatusAttention[]; server?: StatusServerBlock; health?: StatusHealth; expanded?: boolean; onJump: (target: StatusAttentionTarget | 'alerts') => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const ok = health ? !health.bad : !attention.length;
  const tone = ok ? theme.tokens.status.success : health?.bad ? theme.tokens.status.error : theme.tokens.status.warning;
  const count = attention.length === 1 ? m.status_health_attention_one() : m.status_health_attention({ count: String(attention.length) });
  const title = ok ? m.status_health_ok() : health ? healthTitle(health) : count;
  const alerts = health && !health.bad ? health.warn === 1 ? m.status_pop_soft_one() : m.status_pop_soft({ count: String(health.warn) }) : count;
  const seen = new Map<string, number>();
  return <View style={{ padding: SPACE[3], gap: SPACE[2], backgroundColor: c.inset, borderRadius: RADIUS.md, borderColor: c.border, borderWidth: 1 }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
      <View style={{ width: 33, height: 33, borderRadius: RADIUS.full, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(tone, 0.18) }}>
        <Icon name={ok ? 'Check' : 'TriangleAlert'} size={18} color={tone} />
      </View>
      <View style={{ flex: 1, minWidth: 0, gap: SPACE[0.5] }}>
        <Text accessibilityRole="header" style={{ color: c.text, ...theme.type.control }}>{title}</Text>
        {server ? <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>
          {m.status_health_sub({ uptime: since(server.started_at), version: server.version })}
        </Text> : null}
      </View>
    </View>
    {!attention.length ? null : !expanded ? <Pressable accessibilityRole="button" accessibilityLabel={alerts} onPress={() => { haptic.selection(); onJump('alerts'); }}
      style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[2], borderTopWidth: 1, borderTopColor: c.border, marginBottom: -SPACE[2] }}>
      <Icon name="TriangleAlert" size={15} color={theme.tokens.status.warning} />
      <Text style={{ flex: 1, color: theme.tokens.status.warning, ...theme.type.meta }}>{alerts}</Text>
      <Icon name="ChevronRight" size={14} color={theme.tokens.status.warning} />
    </Pressable> : <View style={{ gap: SPACE[1] }}>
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

export const ServerTiles = memo(function ServerTiles({ server }: { server: StatusServerBlock }) {
  const colors = useChartColors();
  const memAvg = server.rss_avg_bytes !== undefined ? m.status_server_avg({ value: bytes(server.rss_avg_bytes) }) : undefined;
  const cpuAvg = server.cpu_avg_pct !== undefined ? m.status_server_avg({ value: pct(server.cpu_avg_pct) }) : undefined;
  return <View style={{ flexDirection: 'row', gap: SPACE[2] }}>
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
export const DaysCard = memo(function DaysCard({ exits, update, today, flash }: { exits?: StatusExitsBlock; update?: StatusUpdateBlock; today: number; flash?: boolean }) {
  const c = useSettingsColors();
  return <View style={flash ? { borderWidth: 1, borderColor: c.accent, borderRadius: RADIUS.md, padding: SPACE[1] } : undefined}>
  <Block title={m.status_days_title()} hint={daysHint(exits, today)}>
    <DaysBody exits={exits} update={update} today={today} />
  </Block></View>;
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
              : <Text style={{ color: worst.kind === 'update' ? theme.ink.onAction : theme.ink.onStatus, fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold }}>{String(g.length)}</Text>}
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
      <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{mc.label}</Text>
      {tag ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{tag}</Text> : null}
      {state ? <Text style={{ color: mc.state === 'down' ? theme.tokens.status.warning : c.muted, fontSize: theme.base.text.xxs }}>{state}</Text>
        : <><Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_machines_latency({ ms: String(mc.latency_ms) })}</Text><Signal ms={mc.latency_ms!} /></>}
    </View>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: SPACE[1.5] }}>
      <Icon name="Server" size={13} color={c.faint} />
      <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_machines_server()}</Text>
      <Mono>{mc.server_version ?? '—'}</Mono>
      {mc.outdated ? <Text style={{ color: theme.tokens.status.warning, fontSize: theme.base.text.xxxs, paddingHorizontal: SPACE[1.5], borderRadius: RADIUS.full, backgroundColor: withAlpha(theme.tokens.status.warning, 0.16) }}>{m.status_machines_outdated()}</Text> : null}
    </View>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
      <Icon name="Monitor" size={13} color={c.faint} />
      {mc.app ? <Text style={{ flex: 1, color: c.muted, fontSize: theme.base.text.xxs }}>
        {`${m.status_machines_app()} `}<Text style={{ color: c.text }}>{`${bytes(mc.app.rss_bytes)} · ${pct(mc.app.cpu_pct)} · ${mc.app.version}`}</Text>
      </Text> : <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_machines_no_app()}</Text>}
    </View>
  </View>;
}

export const MachinesCard = memo(function MachinesCard({ machines, selectable, onSelect }: { machines: StatusMachine[]; selectable: RailItem[] | null; onSelect: (id: string) => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Block title={m.status_machines_title()} hint={m.status_machines_hint()}>
    <View style={{ gap: SPACE[2] }}>{machines.map((mc) => {
      // Associa apenas pela identidade estável da máquina, nunca pelo rótulo editável/duplicável.
      const target = selectable?.find((item) => item.id === mc.id)
        ?? selectable?.find((item) => item.snap?.machines?.find((entry) => entry.this_machine)?.id === mc.id);
      return target
        ? <Pressable key={mc.id} accessibilityRole="button" onPress={() => { haptic.selection(); onSelect(target.id); }}><MachineCard mc={mc} /></Pressable>
        : <MachineCard key={mc.id} mc={mc} />;
    })}</View>
    {machines.every((mc) => mc.this_machine) ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_machines_only_this()}</Text> : null}
  </Block>;
});

export const SessionsCard = memo(function SessionsCard({ sessions }: { sessions: StatusSessionsBlock }) {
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
    return <Block title={m.status_sessions_title()} hint={m.status_sessions_none_hint()}>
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
  return <Block title={m.status_sessions_title()} hint={hint}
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

export const SlowCard = memo(function SlowCard({ slow }: { slow: StatusSlowBlock }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const nSlow = slow.hours.reduce((sum, h) => sum + h.slow, 0);
  const nErr = slow.hours.reduce((sum, h) => sum + h.errors, 0);
  const hours: HourColumn[] = slow.hours.map((h) => ({ key: h.hour_start, hour: hourOf(h.hour_start), slow: h.slow, errors: h.errors }));
  const top = Math.max(1, ...slow.top_routes.map((r) => r.count));
  return <Block title={m.status_slow_title()} hint={m.status_slow_hint({ slow: String(nSlow), errors: String(nErr) })}>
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

export const HostCard = memo(function HostCard({ host }: { host: StatusHostBlock }) {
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
  return <Block title={m.status_host_title()} hint={hint}>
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

export const OutsideCard = memo(function OutsideCard({ outside, leftovers }: { outside?: StatusOutsideBlock; leftovers?: StatusLeftoversBlock }) {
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
  return <Block title={m.status_outside_title()}>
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

/** Anel de fora para memória, de dentro para CPU. O valor ao lado é o total do PC. */
export const PcCard = memo(function PcCard({ host, pc }: { host: StatusHostBlock; pc: StatusPcBlock }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const bands = bandsOf({ host, pc });
  if (!bands) return null;
  const used = host.mem_total - host.mem_available;
  const reading = (name: string, value: string, hint: string) => <View accessible>
    <View style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: SPACE[1] }}>
      <Text style={{ color: c.text, fontSize: theme.base.text.xxs }}>{name}</Text>
      <Text style={{ color: c.text, fontVariant: ['tabular-nums'], ...theme.type.heading }}>{value}</Text>
    </View>
    <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{hint}</Text>
  </View>;
  return <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
    <View accessible accessibilityRole="image" accessibilityLabel={m.status_pc_rings()} style={{ width: '38%', maxWidth: 150, aspectRatio: 1, alignItems: 'center', justifyContent: 'center' }}>
      <Svg width="100%" height="100%" viewBox="0 0 150 150">
        <RingArcs cx={75} r={65} width={14} parts={bandParts(bands.mem, colors)} />
        <RingArcs cx={75} r={45} width={14} parts={bandParts(bands.cpu, colors)} />
      </Svg>
      <View style={{ position: 'absolute' }}><Icon name="Activity" size={24} color={c.muted} /></View>
    </View>
    <View style={{ flex: 1, minWidth: 0, gap: SPACE[2] }}>
      {reading(m.status_server_memory(), `${num(used / host.mem_total * 100)}%`, m.status_memory_hint({ used: bytes(used), total: bytes(host.mem_total) }))}
      {reading(m.status_cpu_now(), pct(host.cpu_pct), m.status_host_hint_cpus({ cpus: String(host.cpus) }))}
    </View>
  </View>;
});

export const SessionsKindCard = memo(function SessionsKindCard({ items }: { items: StatusSessionUse[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const series = useSeriesColors();
  const rest = useBandColors().rest;
  const kinds = [
    { label: m.status_kind_terminal(), n: items.filter((s) => !s.asleep && !s.headless).length, color: series.accent },
    { label: m.status_kind_headless(), n: items.filter((s) => !s.asleep && s.headless).length, color: series.green },
    { label: m.status_kind_asleep(), n: items.filter((s) => s.asleep).length, color: rest },
  ];
  return <View style={{ gap: SPACE[2], backgroundColor: c.inset, padding: SPACE[3], borderRadius: RADIUS.md }}>
    <Text style={{ color: c.text, ...theme.type.control }}>{m.status_kind_title()} · {items.length}</Text>
    <View style={{ flexDirection: 'row', overflow: 'hidden', borderRadius: RADIUS.full, height: 8 }}>
      {kinds.map((k) => <View key={k.label} style={{ flex: k.n, backgroundColor: k.color }} />)}
    </View>
    <Legend items={kinds.map((k) => ({ label: k.label, color: k.color, extra: String(k.n) }))} />
  </View>;
});

const PART_ICON: Record<string, IconName> = { server: 'Server', app: 'Monitor', cano: 'Plug', tmux: 'Terminal', helpers: 'Workflow' };

function PartRow({ part, color }: { part: StatusPart; color: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { name, sub } = partName(part);
  const cpu = part.cpu_pct === undefined ? '—' : m.status_part_cpu({ value: pct(part.cpu_pct) });
  return <View accessible accessibilityLabel={`${name}: ${bytes(part.rss_bytes)} · ${cpu}`} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
    <View style={{ width: 24, height: 30, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.2) }}>
      <Icon name={PART_ICON[part.key] ?? 'Box'} size={15} color={color} />
    </View>
    <View style={{ flex: 1, minWidth: 0 }}>
      <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{name}</Text>
      {sub ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxxs }}>{sub}</Text> : null}
    </View>
    <View style={{ width: '20%' }}><MiniSpark values={part.cpu_series ?? []} color={color} width={64} height={28} stretch /></View>
    <View style={{ alignItems: 'flex-end', width: '32%' }}>
      <Text style={{ color: c.text, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{bytes(part.rss_bytes)}</Text>
      <Text style={{ color: c.muted, textAlign: 'right', fontSize: theme.base.text.xxxs, fontVariant: ['tabular-nums'] }}>{cpu}</Text>
    </View>
  </View>;
}

/** O Hangar em si: servidor, app, canos, tmux e auxiliares, cada um com a CPU da última hora. */
export const HangarPartsCard = memo(function HangarPartsCard({ pc }: { pc: StatusPcBlock }) {
  const series = useSeriesColors();
  // As cores do nativo (`model::part_row`): servidor no destaque, app âmbar, canos verde, o resto neutro.
  const colorOf = (key: string) => key === 'server' ? series.accent : key === 'app' ? series.amber : key === 'cano' ? series.green : series.muted;
  return <Block title={m.status_parts_title()} hint={`${bytes(pc.hangar.rss_bytes)} · ${pct(pc.hangar.cpu_pct)}`}>
    <View style={{ gap: SPACE[3] }}>
      {pc.hangar_parts.map((p) => <PartRow key={p.key} part={p} color={colorOf(p.key)} />)}
    </View>
  </Block>;
});

// Uma rodada perdida deixa um espaço no gráfico. A folga acomoda a variação do relógio de coleta.
const MAX_SAMPLE_GAP_MS = 15_000 * 1.5;

/** CPU do PC ao vivo, empilhada pelas três faixas (porcentagem da máquina). */
export const CpuLiveCard = memo(function CpuLiveCard({ history, generatedAt, range, onRange }: {
  history: StatusBandPoint[]; generatedAt: string; range: '5m' | '1h'; onRange: (range: '5m' | '1h') => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const [width, setWidth] = useState(300);
  const height = 96;
  const span = range === '5m' ? 300_000 : 3_600_000;
  const start = Date.parse(generatedAt) - span;
  const points = history.map((p) => ({ ...p, t: Date.parse(p.ts) - start }))
    .filter((p) => p.t >= 0 && p.t <= span);
  const last = points.at(-1);
  const tabs = <Segmented label={m.status_cpu_range()} value={range} onChange={(k) => onRange(k as '5m' | '1h')}
    options={[{ key: '5m', label: m.status_cpu_5min() }, { key: '1h', label: m.status_cpu_1h() }]} />;
  const legend = <Legend items={BANDS.map((b) => ({ label: bandName(b), color: colors[b], extra: last ? pct(last[b]) : undefined }))} />;
  if (points.length < 2) {
    return <Block title={m.status_cpu_groups()} right={tabs}>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xs }}>{m.status_cpu_collecting()}</Text>
      {legend}
    </Block>;
  }
  const max = Math.min(100, Math.max(25, ...points.map((p) => (p.hangar + p.agents + p.rest) * 1.15)));
  const runs: { x: number; stack: number[] }[][] = [];
  for (const [i, p] of points.entries()) {
    if (!i || p.t - points[i - 1].t > MAX_SAMPLE_GAP_MS || p.t <= points[i - 1].t) runs.push([]);
    runs[runs.length - 1].push({ x: p.t / span * width, stack: [p.hangar, p.hangar + p.agents, p.hangar + p.agents + p.rest] });
  }
  const y = (v: number) => height - Math.min(1, v / max) * height;
  const a11y = last ? m.status_cpu_chart({ hangar: pct(last.hangar), agents: pct(last.agents), rest: pct(last.rest) }) : m.status_cpu_groups();
  return <Block title={m.status_cpu_groups()} right={tabs}>
    <View accessible accessibilityRole="image" accessibilityLabel={a11y} onLayout={(e) => setWidth(Math.max(1, e.nativeEvent.layout.width))} style={{ height }}>
      <Svg width={width} height={height}>
        {[0.25, 0.5, 0.75].map((f) => <Line key={f} x1={0} x2={width} y1={height * f} y2={height * f} stroke={c.border} strokeWidth={1} strokeDasharray="3 5" />)}
        {runs.map((run, i) => [2, 1, 0].map((k) => {
          const first = run[0];
          const color = colors[BANDS[k]];
          if (run.length === 1) return <Circle key={`${i}:${k}`} cx={first.x} cy={y(first.stack[k])} r={2} fill={color} />;
          const line = run.map((p) => `${p.x},${y(p.stack[k])}`).join(' ');
          return [
            <Polygon key={`a${i}:${k}`} points={`${first.x},${height} ${line} ${run[run.length - 1].x},${height}`} fill={color} fillOpacity={0.55} />,
            <Polyline key={`l${i}:${k}`} points={line} fill="none" stroke={color} strokeWidth={1.5} />,
          ];
        }))}
      </Svg>
      <Text style={{ position: 'absolute', top: 0, right: 0, color: c.faint, fontSize: theme.base.text.xxxs }}>{pct(max)}</Text>
    </View>
    <View style={{ flexDirection: 'row', justifyContent: 'space-between' }}>
      <Text style={{ color: c.muted, fontSize: theme.base.text.xxxs }}>{range === '5m' ? m.status_cpu_5min() : m.status_axis_hour_ago()}</Text>
      <Text style={{ color: c.muted, fontSize: theme.base.text.xxxs }}>{m.status_axis_now()}</Text>
    </View>
  </Block>;
});

/** No celular, a barra mantém as proporções e a lista dá espaço aos nomes completos. */
export const MemoryCard = memo(function MemoryCard({ groups, used, total }: { groups: MemoryGroup[]; used: number; total: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useBandColors();
  const shares = total > 0 ? fitBands(groups.map((g) => g.bytes / total)) : null;
  const row = (label: string, amount: number, color?: string) => <View accessible style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], minHeight: 28 }}>
    {color ? <View style={{ width: 9, height: 9, borderRadius: RADIUS.xs, backgroundColor: color }} /> : null}
    <Text style={{ flex: 1, fontSize: theme.base.text.xs, color: color ? c.text : c.muted, fontWeight: color ? theme.base.weight.semibold : theme.base.weight.normal }}>{label}</Text>
    <Text style={{ fontVariant: ['tabular-nums'], color: c.text, fontSize: theme.base.text.xs }}>{bytes(amount)}</Text>
  </View>;
  return <Block title={m.status_memory_title()} hint={total > 0 ? m.status_memory_hint({ used: bytes(used), total: bytes(total) }) : undefined}>
    {shares ? <View style={{ flexDirection: 'row', height: 9, overflow: 'hidden', borderRadius: RADIUS.full, backgroundColor: c.border }}>
      {groups.map((g, i) => <View key={g.band} style={{ width: `${shares[i] * 100}%`, backgroundColor: colors[g.band] }} />)}
    </View> : null}
    {groups.map((g) => <View key={g.band} style={{ paddingVertical: SPACE[1], borderBottomWidth: 1, borderBottomColor: c.border }}>
      {row(bandName(g.band), g.bytes, colors[g.band])}
      <View style={{ paddingLeft: SPACE[4] }}>
        {g.cells.map((cell, i) => <View key={`${cell.label}:${i}`}>{row(cell.label, cell.bytes)}</View>)}
      </View>
    </View>)}
  </Block>;
});

type SessionControlsProps = {
  filter: SessionFilter; sort: SessionSort; onFilter: (key: SessionFilter) => void; onSort: (key: SessionSort) => void;
};

function SessionControls({ filter, sort, onFilter, onSort }: SessionControlsProps) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [menu, setMenu] = useState<'filter' | 'sort'>();
  const filters = { all: m.status_table_all(), terminal: m.status_table_with_terminal(), headless: m.status_table_without_terminal() };
  const orders = { cpu: m.status_server_cpu(), memory: m.status_server_memory(), age: m.status_table_sort_age() };
  const trigger = (id: 'filter' | 'sort', label: string, value: string) => <Pressable accessibilityRole="button" accessibilityLabel={label}
    accessibilityState={{ expanded: menu === id }} accessibilityValue={{ text: value }} onPress={() => { haptic.selection(); setMenu(menu === id ? undefined : id); }}
    style={{ flex: 1, minWidth: 100, gap: SPACE[1] }}>
    <Text style={{ color: c.muted, fontSize: theme.base.text.xxxs }}>{label}</Text>
    <View style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1], paddingHorizontal: SPACE[2],
      backgroundColor: menu === id ? c.accentDim : c.inset, borderColor: c.border, borderWidth: 1, borderRadius: RADIUS.sm }}>
      <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium }}>{value}</Text>
      <Icon name="ChevronDown" size={13} color={c.muted} />
    </View>
  </Pressable>;
  const options = <K extends string>(labels: Record<K, string>, current: K, choose: (value: K) => void) => (Object.keys(labels) as K[]).map((key) =>
    <Pressable key={key} accessibilityRole="radio" accessibilityLabel={labels[key]} accessibilityState={{ checked: key === current }}
      onPress={() => { haptic.selection(); choose(key); setMenu(undefined); }}
      style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', paddingHorizontal: SPACE[3], gap: SPACE[1] }}>
      <Text style={{ flex: 1, color: c.text, ...theme.type.meta }}>{labels[key]}</Text>
      {key === current ? <Icon name="Check" size={16} color={c.accentText} /> : null}
    </Pressable>);
  return <>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[2] }}>
      {trigger('filter', m.status_table_filter(), filters[filter])}
      {trigger('sort', m.status_table_sort(), orders[sort])}
    </View>
    {menu ? <View accessibilityRole="radiogroup" style={{ backgroundColor: c.inset, borderRadius: RADIUS.sm }}>
      {menu === 'filter' ? options(filters, filter, onFilter) : options(orders, sort, onSort)}
    </View> : null}
  </>;
}

/** As sessões uma a uma: ordenar por CPU, memória ou tempo aberto e filtrar por tipo; o toque abre a conversa. */
export const SessionTableCard = memo(function SessionTableCard({ sessions, serverId, ...controls }: { sessions: StatusSessionsBlock; serverId?: string } & SessionControlsProps) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const items = sessions.items ?? [];
  const rows = sessionRows(items, controls.sort, controls.filter);
  const open = useCallback((name: string) => {
    if (serverId) router.push(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}` as never);
  }, [router, serverId]);
  const memory = bytes(items.reduce((sum, s) => sum + (s.rss_bytes ?? 0), 0));
  const hint = items.length === 0 ? m.status_sessions_none_hint() : items.length === 1 ? m.status_sessions_hint_one({ memory }) : m.status_sessions_hint({ count: String(items.length), memory });
  const dead = sessions.dead;
  return <Block title={m.status_sessions_title()} hint={hint}>
    {dead.length || sessions.queued ? <Chips>
      {dead.length ? <Chip tone="bad" text={dead.length === 1 ? m.status_sessions_dead_one({ name: dead[0].name })
        : m.status_sessions_dead({ count: String(dead.length), names: dead.map((d) => d.name).join(', ') })} /> : null}
      {sessions.queued ? <Chip text={sessions.oldest_queued_secs !== undefined
        ? m.status_sessions_queued_for({ count: String(sessions.queued), time: duration(sessions.oldest_queued_secs * 1000) })
        : m.status_sessions_queued({ count: String(sessions.queued) })} /> : null}
    </Chips> : null}
    {items.length === 0 ? <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_sessions_none()}</Text> : <>
      <SessionControls {...controls} />
      <View style={{ flexDirection: 'row', justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <Text style={{ color: c.muted, ...theme.type.caption }}>{m.status_count_of({ shown: String(rows.length), total: String(items.length) })}</Text>
        <Text style={{ color: c.muted, ...theme.type.caption }}>{m.status_one_core_hint()}</Text>
      </View>
      {rows.length ? <View>{rows.map((s) => <SessionLine key={s.name} s={s} onOpen={serverId ? open : undefined} />)}</View>
        : <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{m.status_table_empty()}</Text>}
    </>}
  </Block>;
});
