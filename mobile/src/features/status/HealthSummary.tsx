import { useCallback } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useUnistyles } from 'react-native-unistyles';
import { healthOf, isCurrentProblem, type StatusAttentionTarget, type StatusMachine, type StatusSnapshot } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { GroupTable, SessionLine, Track, useGlowColors } from './StatusParts';
import { attentionText, bytes, healthTitle, num, pct, since, topSessions } from './format';
import * as m from '@hangar/core/src/paraglide/messages';

export function Header({ color, mark, title, sub }: { color: string; mark?: string; title: string; sub?: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
    <View style={{ width: 35, height: 35, borderRadius: RADIUS.full, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(color, 0.12) }}>
      {!mark ? <Icon name="Check" size={22} color={color} /> : <Text style={{ color: color, ...theme.type.heading }}>{mark}</Text>}
    </View>
    <View style={{ flex: 1, minWidth: 0 }}>
      <Text accessibilityRole="header" style={{ color: c.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold }}>{title}</Text>
      {sub ? <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>{sub}</Text> : null}
    </View>
  </View>;
}

function Metric({ cpu, title, value, detail, usage }: { cpu?: boolean; title: string; value: string; detail: string; usage: number }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const tone = cpu ? c.dark ? '#5cd6cc' : '#007c85' : c.accentText;
  return <View accessible style={{ flex: 1, minWidth: 0, paddingHorizontal: SPACE[2], gap: SPACE[1], borderLeftWidth: cpu ? 1 : 0, borderLeftColor: c.border }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
      <Icon name={cpu ? 'Cpu' : 'MemoryStick'} size={16} color={tone} />
      <Text style={{ flexShrink: 1, color: c.text, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium }}>{title}</Text>
    </View>
    <Text numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.65} style={{ color: c.text, fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>{value}</Text>
    <Text style={{ flexGrow: 1, color: c.muted, fontSize: theme.base.text.xxxs }}>{detail}</Text>
    <Track value={usage} color={tone} />
  </View>;
}

function MachinePill({ mc }: { mc: StatusMachine }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const dot = mc.state === 'ok' ? theme.tokens.status.success : mc.state === 'down' ? theme.tokens.status.warning : c.faint;
  const extra = mc.state === 'down' ? (mc.down_since ? m.status_machines_down_for({ time: since(mc.down_since) }) : m.status_machines_down())
    : mc.latency_ms !== undefined ? m.status_machines_latency({ ms: String(mc.latency_ms) }) : '';
  return <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5], paddingHorizontal: SPACE[2], paddingVertical: SPACE[1],
    borderRadius: RADIUS.full, backgroundColor: withAlpha(c.text, 0.05) }}>
    <View style={{ width: 7, height: 7, borderRadius: RADIUS.full, backgroundColor: dot }} />
    <Text style={{ color: c.text, fontSize: theme.base.text.xxs }}>{extra ? `${mc.label} · ${extra}` : mc.label}</Text>
  </View>;
}

/**
 * O resumo do retrato: avisos sérios, memória e CPU do PC por faixa, sessões que mais gastam e máquinas (sem o trilho).
 * Sem `serverId` (retrato de outra máquina), as sessões só informam: o aparelho pode não alcançar aquele servidor.
 */
export function Summary({ snap, serverId, pills, go, openStatus }: {
  snap: StatusSnapshot; serverId?: string; pills: boolean; go: (path: string) => void; openStatus: (target?: StatusAttentionTarget) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const glowColors = useGlowColors();
  const health = healthOf(snap);
  const { host, pc, server } = snap;
  // A queda do servidor que já passou fica só na tela de Status.
  const serious = snap.attention.filter(isCurrentProblem);
  const hot = health.glow === 'warn';
  const tone = glowColors[health.glow];
  const title = healthTitle(health);
  const open = snap.sessions?.open;
  const sessions = open !== undefined ? m.status_pop_sessions({ count: String(open) }) : undefined;
  const sub = server ? [m.status_pop_up({ uptime: since(server.started_at) }), sessions].filter(Boolean).join(' · ') : sessions;
  const used = host ? host.mem_total - host.mem_available : 0;
  const memPct = host && host.mem_total > 0 ? used / host.mem_total * 100 : 0;
  const openSession = useCallback((name: string) => { if (serverId) go(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}`); }, [go, serverId]);
  const top = topSessions(snap.sessions?.items);
  return <>
    <Header color={tone} mark={health.bad > 0 ? String(health.bad) : hot ? '!' : undefined} title={title} sub={sub} />
    {serious.map((a, i) => {
      const text = attentionText(a);
      return <View key={`${a.code}:${i}`} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingLeft: SPACE[2],
        borderRadius: RADIUS.sm, borderWidth: 1, borderColor: withAlpha(theme.tokens.status.error, 0.35), backgroundColor: withAlpha(theme.tokens.status.error, 0.12) }}>
        <Icon name="TriangleAlert" size={15} color={theme.tokens.status.error} />
        <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.xs }}>{text}</Text>
        <Pressable accessibilityRole="button" accessibilityLabel={`${m.status_pop_view()}: ${text}`} onPress={() => { haptic.selection(); openStatus(a.target); }}
          style={{ minHeight: 44, justifyContent: 'center', paddingHorizontal: SPACE[3] }}>
          <Text style={{ color: theme.tokens.status.error, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{m.status_pop_view()}</Text>
        </Pressable>
      </View>;
    })}
    {host ? <View>
      <View style={{ flexDirection: 'row', borderWidth: 1, borderColor: c.border, borderRadius: RADIUS.md, paddingVertical: SPACE[2], backgroundColor: withAlpha(c.text, 0.04) }}>
        <Metric title={m.status_server_memory()} value={host.mem_total > 0 ? `${num(memPct)}%` : '—'} usage={memPct}
          detail={m.status_memory_hint({ used: bytes(used), total: bytes(host.mem_total) })} />
        <Metric cpu title={m.status_cpu_now()} value={pct(host.cpu_pct)} usage={host.cpu_pct ?? 0} detail={m.status_host_hint_cpus({ cpus: String(host.cpus) })} />
      </View>
      {pc && host.mem_total > 0 ? <GroupTable compact host={host} pc={pc} /> : null}
    </View> : null}
    {snap.sessions?.items || open === 0 ? <View style={{ paddingTop: SPACE[2], borderTopWidth: 1, borderTopColor: c.border }}>
      <View style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: SPACE[1], marginBottom: SPACE[1] }}>
        <Text accessibilityRole="header" style={{ color: c.text, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold }}>{m.status_sessions_cpu()}</Text>
        <Text style={{ color: c.muted, fontSize: theme.base.text.xxxs }}>{m.status_one_core_hint()}</Text>
      </View>
      {top.length ? top.map((s) => <SessionLine key={s.name} s={s} compact onOpen={serverId ? openSession : undefined} />)
        : <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>{open === 0 ? m.status_sessions_none() : m.status_no_reading()}</Text>}
    </View> : null}
    {pills && snap.machines?.length ? <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[1.5] }}>
      {snap.machines.map((mc) => <MachinePill key={mc.id} mc={mc} />)}
    </View> : null}
  </>;
}
