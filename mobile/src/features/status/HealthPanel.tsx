import { ScrollView, Pressable, Text, View } from 'react-native';
import Svg, { Polyline } from 'react-native-svg';
import { usePathname, useRouter } from 'expo-router';
import { useUnistyles } from 'react-native-unistyles';
import { healthOf, isCurrentProblem, providerName, type Provider, type StatusAttentionTarget, type StatusMachine, type StatusSnapshot } from '@hangar/core';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { RADIUS, SPACE } from '../../theme/scale';
import { ActionButton, Legend, MiniSpark, RingArcs, useBandColors, useGlowColors } from './StatusParts';
import { attentionText, BANDS, bandName, bytes, CONNECT_ROUTE, duration, healthTitle, num, opensConnect, pct, since, topSessions } from './format';
import type { StatusView } from './useStatus';
import * as m from '@hangar/core/src/paraglide/messages';

const STATUS = '/config/status';

/** Anel de nota do cabeçalho, com o número, o visto ou o "!" no meio. */
function Score({ value, color, mark }: { value: number; color: string; mark: string }) {
  const { theme } = useUnistyles();
  return <View style={{ width: 54, height: 54, alignItems: 'center', justifyContent: 'center' }}>
    <View style={{ position: 'absolute' }}>
      <Svg width={54} height={54}><RingArcs cx={27} r={23} width={5} parts={[{ value, color }]} /></Svg>
    </View>
    <Text style={{ color, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.bold }}>{mark}</Text>
  </View>;
}

function Header({ score, title, sub }: { score: { value: number; color: string; mark: string }; title: string; sub?: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
    <Score {...score} />
    <View style={{ flex: 1, minWidth: 0 }}>
      <Text accessibilityRole="header" style={{ color: c.text, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold }}>{title}</Text>
      {sub ? <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>{sub}</Text> : null}
    </View>
  </View>;
}

/** Barra das três faixas do mock: fina, com um respiro entre as faixas. */
function BandBar({ label, items, total }: { label: string; items: { label: string; value: number; color: string; detail: string }[]; total: number }) {
  const c = useSettingsColors();
  return <View accessible accessibilityRole="image" accessibilityLabel={`${label}: ${items.map((it) => `${it.label} ${it.detail}`).join(' · ')}`}
    style={{ flexDirection: 'row', gap: SPACE[0.5], height: 9, borderRadius: RADIUS.full, overflow: 'hidden', backgroundColor: withAlpha(c.text, 0.07) }}>
    {items.filter((it) => it.value > 0).map((it) => <View key={it.label}
      style={{ width: `${total > 0 ? Math.min(100, it.value / total * 100) : 0}%`, height: 9, backgroundColor: it.color }} />)}
  </View>;
}

/** Bloco de memória ou CPU do PC: valor, barra nas três faixas e o valor de cada uma. */
function Tile({ title, sub, value, note, items, total }: { title: string; sub: string; value: string; note: string; total: number; items: { label: string; value: number; color: string; detail: string }[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={{ gap: SPACE[1.5], padding: SPACE[3], borderRadius: RADIUS.md, borderWidth: 1, borderColor: c.border, backgroundColor: withAlpha(c.text, 0.04) }}>
    <View style={{ flexDirection: 'row', justifyContent: 'space-between', gap: SPACE[2] }}>
      <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{title}</Text>
      <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{sub}</Text>
    </View>
    <Text style={{ color: c.text, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] }}>
      {value} <Text style={{ color: c.muted, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.normal }}>{note}</Text>
    </Text>
    <BandBar label={title} items={items} total={total} />
    <Legend items={items.map((it) => ({ label: it.label, color: it.color, extra: it.detail }))} />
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

/** O resumo do retrato: avisos sérios, memória e CPU do PC por faixa, sessões que mais gastam e máquinas. */
function Summary({ snap, serverId, go, openStatus }: {
  snap: StatusSnapshot; serverId?: string; go: (path: string) => void; openStatus: (target?: StatusAttentionTarget) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const colors = useBandColors();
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
  const shares = pc ? { hangar: pc.hangar, agents: pc.agents, rest: pc.rest } : null;
  const used = host ? host.mem_total - host.mem_available : 0;
  const top = topSessions(snap.sessions?.items);
  return <>
    <Header score={{ value: health.bad > 0 || hot ? 0.6 : 1, color: tone, mark: health.bad > 0 ? String(health.bad) : hot ? '!' : '✓' }} title={title} sub={sub} />
    {serious.map((a, i) => {
      const text = attentionText(a);
      return <View key={`${a.code}:${i}`} style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingLeft: SPACE[2],
        borderRadius: RADIUS.sm, borderWidth: 1, borderColor: withAlpha(theme.tokens.status.error, 0.35), backgroundColor: withAlpha(theme.tokens.status.error, 0.12) }}>
        <Icon name="TriangleAlert" size={15} color={theme.tokens.status.error} />
        <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.xs }}>{text}</Text>
        <Pressable accessibilityRole="button" accessibilityLabel={`${opensConnect(a) ? m.status_open_connect() : m.status_pop_view()}: ${text}`} onPress={() => { haptic.selection(); if (opensConnect(a)) go(CONNECT_ROUTE); else openStatus(a.target); }}
          style={{ minHeight: 44, justifyContent: 'center', paddingHorizontal: SPACE[3] }}>
          <Text style={{ color: theme.tokens.status.error, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold }}>{opensConnect(a) ? m.status_open_connect() : m.status_pop_view()}</Text>
        </Pressable>
      </View>;
    })}
    {host ? <View style={{ gap: SPACE[2] }}>
      <Tile title={m.status_pop_memory()} sub={m.status_memory_of({ total: bytes(host.mem_total) })} value={bytes(used)} total={host.mem_total}
        note={m.status_pop_memory_used({ pct: num(host.mem_total > 0 ? used / host.mem_total * 100 : 0) })}
        items={shares ? BANDS.map((b) => ({ label: bandName(b), value: shares[b].rss_bytes, color: colors[b], detail: bytes(shares[b].rss_bytes) }))
          : [{ label: m.status_band_rest(), value: used, color: colors.rest, detail: bytes(used) }]} />
      <Tile title={m.status_pop_cpu()} sub={m.status_host_hint_cpus({ cpus: String(host.cpus) })} value={pct(host.cpu_pct)} note={m.status_pop_cpu_now()} total={100}
        items={shares ? BANDS.map((b) => ({ label: bandName(b), value: shares[b].cpu_pct ?? 0, color: colors[b], detail: pct(shares[b].cpu_pct) }))
          : [{ label: m.status_band_rest(), value: host.cpu_pct ?? 0, color: colors.rest, detail: pct(host.cpu_pct) }]} />
    </View> : null}
    {top.length ? <View style={{ gap: SPACE[0.5] }}>
      <View style={{ flexDirection: 'row', justifyContent: 'space-between' }}>
        <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_pop_top()}</Text>
        <Text style={{ color: c.muted, fontSize: theme.base.text.xxs }}>{m.status_server_cpu()}</Text>
      </View>
      {top.map((s) => { const tone = (s.cpu_pct ?? 0) > 50 ? theme.tokens.status.warning : colors.agents; return <Pressable key={s.name} accessibilityRole="button" accessibilityLabel={`${s.name}, ${pct(s.cpu_pct)}`}
        onPress={() => { haptic.selection(); if (serverId) go(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(s.name)}`); }}
        style={({ pressed }) => ({ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingHorizontal: SPACE[1.5],
          borderRadius: RADIUS.sm, backgroundColor: pressed ? c.hover : 'transparent' })}>
        <Text numberOfLines={1} style={{ flex: 1, color: c.text, fontSize: theme.base.text.xs }}>
          {s.name} <Text style={{ color: c.faint, fontSize: theme.base.text.xxs }}>{providerName(s.provider as Provider)}</Text>
        </Text>
        <MiniSpark values={s.cpu_series} color={tone} width={58} height={18} max={100} />
        <View style={{ width: 70, alignItems: 'flex-end', gap: SPACE[0.5] }}>
          <Text style={{ color: c.text, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] }}>{pct(s.cpu_pct)}</Text>
          <View style={{ alignSelf: 'stretch', height: 5, borderRadius: RADIUS.full, overflow: 'hidden', backgroundColor: withAlpha(c.text, 0.08) }}>
            <View style={{ width: `${Math.max(0, Math.min(100, s.cpu_pct ?? 0))}%`, height: 5, borderRadius: RADIUS.full, backgroundColor: tone }} />
          </View>
        </View>
      </Pressable>; })}
    </View> : null}
    {snap.machines?.length ? <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[1.5] }}>
      {snap.machines.map((mc) => <MachinePill key={mc.id} mc={mc} />)}
    </View> : null}
    {health.warn > 0 ? <Pressable accessibilityRole="button" onPress={() => { haptic.selection(); openStatus(); }}
      style={{ minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1.5] }}>
      <View style={{ width: 6, height: 6, borderRadius: RADIUS.full, backgroundColor: theme.tokens.status.warning }} />
      <Text style={{ color: c.muted, fontSize: theme.base.text.xs }}>{health.warn === 1 ? m.status_pop_soft_one() : m.status_pop_soft({ count: String(health.warn) })}</Text>
    </Pressable> : null}
  </>;
}

/** A linha do monitor cardíaco do mock, parada: o servidor não dá sinal. */
function Flatline({ color }: { color: string }) {
  return <View style={{ height: 46, borderRadius: RADIUS.md, overflow: 'hidden', backgroundColor: withAlpha(color, 0.08) }}>
    <Svg width="100%" height={46} viewBox="0 0 300 46" preserveAspectRatio="none">
      <Polyline points="0,30 110,30 118,30 124,16 130,30 300,30" fill="none" stroke={color} strokeWidth={2} strokeLinejoin="round" />
    </Svg>
  </View>;
}

/**
 * Painel do ícone: o resumo do Status num toque, preso ao ícone. O celular não reinicia servidor.
 * `onNavigate` roda ao sair do painel para outra tela (a gaveta que o contém se fecha).
 */
export function HealthPanel({ open, anchor, view, serverId, onRetry, onClose, onNavigate }: {
  open: boolean; anchor: View | null; view: StatusView; serverId?: string; onRetry: () => void; onClose: () => void; onNavigate?: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const pathname = usePathname();
  const leave = () => { onClose(); onNavigate?.(); };
  const go = (path: string) => { leave(); router.push(path as never); };
  // Com a tela de Status já aberta, o pedido vai a ela em vez de empilhar outra.
  const openStatus = (target?: StatusAttentionTarget) => {
    if (pathname !== STATUS) { go(target ? `${STATUS}?jump=${target}` : STATUS); return; }
    leave();
    if (target) router.setParams({ jump: target });
  };
  const error = theme.tokens.status.error;
  return <AnchoredPanel open={open} anchor={anchor} placement="below" onClose={onClose} label={m.status_icon_label()} closeLabel={m.status_pop_close()}
    radius={RADIUS.md} padding={SPACE[4]} maxHeightRatio={0.8}>
    <ScrollView contentContainerStyle={{ gap: SPACE[3] }}>
      {view.kind === 'ok' ? <Summary snap={view.snap} serverId={serverId} go={go} openStatus={openStatus} />
        : view.kind === 'down' ? <>
          <Header score={{ value: 1, color: error, mark: '!' }} title={m.status_down_title({ server: view.label })}
            sub={view.since !== undefined ? m.status_pop_down_for({ time: duration(Date.now() - view.since) }) : undefined} />
          <Flatline color={error} />
          <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], padding: SPACE[2], borderRadius: RADIUS.sm,
            borderWidth: 1, borderColor: withAlpha(error, 0.35), backgroundColor: withAlpha(error, 0.14) }}>
            <View style={{ width: 24, height: 24, borderRadius: RADIUS.sm, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(error, 0.3) }}>
              <Text style={{ color: error, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold }}>!</Text>
            </View>
            <Text style={{ flex: 1, color: c.text, fontSize: theme.base.text.xs }}>{m.status_down_body()}</Text>
          </View>
        </>
        // Leitura que falhou sozinha não é ação da pessoa: sem o amarelo de aviso, só o texto e o "Tentar de novo".
        : view.kind === 'error' ? <Header score={{ value: 0, color: c.faint, mark: '…' }} title={m.status_error_title()} sub={view.label} />
        : view.kind === 'loading' ? <Header score={{ value: 0, color: c.faint, mark: '…' }} title={m.status_loading()} sub={view.label} /> : null}
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'flex-end', gap: SPACE[2] }}>
        {view.kind === 'down' || view.kind === 'error'
          ? <ActionButton icon="RefreshCw" label={m.status_retry()} onPress={onRetry} />
          : <ActionButton primary icon="Activity" label={m.status_pop_open()} onPress={() => openStatus()} />}
      </View>
    </ScrollView>
  </AnchoredPanel>;
}
