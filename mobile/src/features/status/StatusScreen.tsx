import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { BackHandler, Pressable, ScrollView, Text, View, useWindowDimensions } from 'react-native';
import { Stack, useFocusEffect, useLocalSearchParams, useRouter } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import * as Clipboard from 'expo-clipboard';
import { useUnistyles } from 'react-native-unistyles';
import { healthOf, railMachines, type StatusAttentionTarget, type StatusFailure, type StatusSnapshot } from '@hangar/core';
import { Screen } from '../../ui/Screen';
import { InfoNotice } from '../config/InfoNotice';
import { useSettingsColors, withAlpha } from '../config/colors';
import { useTourAnchor } from '../tour/TourAnchor';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { RADIUS, SPACE } from '../../theme/scale';
import { ActionButton, GroupTable, StatusRefresh } from './StatusParts';
import { CpuLiveCard, DaysCard, dayStartOf, HangarPartsCard, HealthCard, HostCard, MachinesCard, MemoryCard, OutsideCard, PcCard, ServerTiles,
  SessionsCard, SessionsKindCard, SessionTableCard, SlowCard } from './StatusBlocks';
import { bandsOf, bytes, duration, memoryGroups, pct, type SessionFilter, type SessionSort } from './format';
import { STATUS_PREVIEW, useDownServerIds, usePreviewPeers, useServersStatus, useStatus, useStatusServers } from './useStatus';
import { railItems, useServerRailItems, type RailItem } from './machines';
import { MachineRail } from './MachineRail';
import * as m from '@hangar/core/src/paraglide/messages';

type Tab = 'overview' | 'sessions' | 'diagnostics';
type Detail = Exclude<StatusAttentionTarget, 'sessions'> | 'memory' | 'alerts';
const DETAILS: Detail[] = ['server', 'exits', 'machines', 'slow', 'host', 'outside', 'memory', 'alerts'];

function useStatusControls(serverId?: string, machine?: string) {
  const [range, setRange] = useState<'5m' | '1h'>('5m');
  const [filter, setFilter] = useState<SessionFilter>('all');
  const [sort, setSort] = useState<SessionSort>('cpu');
  useEffect(() => {
    setRange('5m');
    setFilter('all');
    setSort('cpu');
  }, [serverId, machine]);
  return { range, setRange, filter, setFilter, sort, setSort };
}

export default function StatusScreen() {
  const [focused, setFocused] = useState(false);
  useFocusEffect(useCallback(() => { setFocused(true); return () => setFocused(false); }, []));
  const { machine, jump } = useLocalSearchParams<{ machine?: string; jump?: string }>();
  const servers = useStatusServers();
  const previewMode = STATUS_PREVIEW && servers.length === 0;
  const activeServer = servers[0];
  const chosen = machine ? servers.find((s) => s.id === machine) : undefined;
  const selectedServer = chosen ?? activeServer;
  const { view, retry, serverId } = useStatus('screen', focused, selectedServer?.id);
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const header = useHeaderHeight();
  const router = useRouter();
  const downIds = useDownServerIds(servers);
  const otherOnline = useMemo(() => servers.filter((s) => s.id !== selectedServer?.id && !downIds.has(s.id)), [servers, selectedServer?.id, downIds]);
  const { peers: otherPeers } = useServersStatus(otherOnline, { mode: 'icon', every: 25_000, active: focused && !previewMode });
  const serverItems = useServerRailItems(servers, activeServer?.id, selectedServer?.id, view, otherPeers, downIds);
  const previewIds = useMemo(
    () => (previewMode && view.kind === 'ok' ? railMachines(view.snap)?.filter((mc) => !mc.this_machine && mc.state === 'ok').map((mc) => mc.id) ?? [] : []),
    [previewMode, view],
  );
  const { peers: previewPeers, reload: reloadPreview } = usePreviewPeers(previewIds, { every: 25_000, active: focused && previewMode });
  const previewItems = useMemo(() => (previewMode && view.kind === 'ok' ? railItems(view.snap, previewPeers) : null), [previewMode, view, previewPeers]);
  const items = previewMode ? previewItems : serverItems;
  const localId = previewMode ? previewItems?.find((it) => it.local)?.id : activeServer?.id;
  const remotePreview = previewMode && machine ? previewItems?.find((it) => it.id === machine && !it.local) : undefined;
  const shown = remotePreview ? remotePreview.snap : view.kind === 'ok' ? view.snap : undefined;
  const selected = previewMode ? (remotePreview?.id ?? localId) : selectedServer?.id;
  const label = remotePreview?.label ?? selectedServer?.label ?? (view.kind === 'none' ? '' : view.label);
  const onRetry = remotePreview ? () => reloadPreview(remotePreview.id) : retry;
  const isOther = !!selectedServer && selectedServer.id !== activeServer?.id;
  const controls = useStatusControls(serverId, selected);
  const [tab, setTab] = useState<Tab>('overview');
  const [details, setDetails] = useState<(Detail | 'sessions')[]>([]);
  const detail = details.at(-1);
  const activeTab = detail === 'sessions' ? 'sessions' : tab;
  const tabs = useTourAnchor(focused && shown ? 'status-tabs' : null);
  const rail = useTourAnchor(focused && items ? 'status-machines' : null);
  const offset = useRef(0);
  const alertsOffset = useRef(0);
  const changeTab = (next: Tab) => { offset.current = 0; setTab(next); setDetails([]); };
  const open = (target: Detail | 'sessions') => {
    if (target === 'sessions' && detail !== 'alerts') return changeTab('sessions');
    if (target === 'alerts') alertsOffset.current = 0;
    if (target !== detail) setDetails((path) => [...path, target]);
  };
  const back = useCallback(() => setDetails((path) => path.slice(0, -1)), []);
  const select = useCallback((id: string) => {
    offset.current = 0;
    setDetails([]);
    router.setParams({ machine: id === localId ? undefined : id, jump: undefined });
  }, [router, localId]);
  // A máquina pode ter saído da lista entre abrir o resumo e chegar à tela.
  useEffect(() => {
    if (machine && servers.length > 0 && !chosen) router.setParams({ machine: undefined, jump: undefined });
    else if (previewMode && machine && previewItems && !remotePreview) router.setParams({ machine: undefined, jump: undefined });
  }, [machine, servers.length, chosen, previewMode, previewItems, remotePreview, router]);
  useEffect(() => {
    if (!jump || !shown) return;
    offset.current = 0;
    setTab(jump === 'sessions' ? 'sessions' : 'overview');
    alertsOffset.current = 0;
    setDetails(DETAILS.filter((key) => key === jump));
    router.setParams({ jump: undefined });
  }, [jump, shown, router]);
  useFocusEffect(useCallback(() => {
    if (!detail) return;
    const sub = BackHandler.addEventListener('hardwareBackPress', () => { back(); return true; });
    return () => sub.remove();
  }, [detail, back]));

  const busy = remotePreview ? !!remotePreview.refreshing : view.kind === 'ok' && view.refreshing;
  const staleRead = remotePreview ? !!remotePreview.staleRead : view.kind === 'ok' && !!view.failure;
  const refreshFailed = remotePreview ? !!remotePreview.refreshFailed : view.kind === 'ok' && !!view.refreshFailed;
  const count = shown?.sessions?.open;
  const options = { overview: m.status_tab_overview(), sessions: m.status_sessions_title(), diagnostics: m.status_tab_diagnostics() };
  const title = <Text style={{ flexShrink: 1, color: c.text, ...theme.type.control }}>{label}</Text>;
  return <Screen edges={['bottom', 'left', 'right']}>
    <Stack.Screen options={{ title: m.status_title(), headerRight: () => shown && focused
      ? <StatusRefresh generatedAt={shown.generated_at} busy={busy} onPress={onRetry} /> : null }} />
    <View style={{ flex: 1, marginTop: header }}>
      {shown ? <View ref={tabs.ref} onLayout={tabs.onLayout} collapsable={false} accessibilityRole="tablist"
        style={{ flexDirection: 'row', borderBottomWidth: 1, borderBottomColor: c.border }}>
        {(Object.keys(options) as Tab[]).map((key) => <Pressable key={key} accessibilityRole="tab" accessibilityLabel={options[key]}
          accessibilityState={{ selected: key === activeTab }} accessibilityValue={key === 'sessions' && count !== undefined ? { text: String(count) } : undefined}
          onPress={() => { haptic.selection(); changeTab(key); }}
          style={{ flex: 1, minHeight: 44, flexDirection: 'row', justifyContent: 'center', alignItems: 'center', gap: SPACE[1], borderBottomWidth: 3,
            borderBottomColor: activeTab === key ? c.accent : 'transparent' }}>
          <Text style={{ flexShrink: 1, color: key === activeTab ? c.accentText : c.muted, fontSize: theme.base.text.xs,
            fontWeight: key === activeTab ? theme.base.weight.bold : theme.base.weight.medium }}>{options[key]}</Text>
          {key === 'sessions' && count !== undefined ? <Text style={{ color: c.text, fontSize: theme.base.text.xxxs, backgroundColor: c.hover,
            paddingHorizontal: SPACE[1], borderRadius: RADIUS.sm }}>{String(count)}</Text> : null}
        </Pressable>)}
      </View> : null}
      <View style={{ flex: 1, flexDirection: 'row' }}>
        {items && selected ? <View ref={rail.ref} onLayout={rail.onLayout} collapsable={false}>
          <MachineRail items={items} selected={selected} onSelect={select} />
        </View> : null}
        <View style={{ flex: 1, minWidth: 0 }}>
          {shown ? <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[2], paddingHorizontal: SPACE[3], minHeight: 44 }}>
            {shown.machines?.length ? <Pressable accessibilityRole="button" accessibilityLabel={label}
              onPress={() => { haptic.selection(); open('machines'); }}
              style={{ flex: 1, minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: SPACE[1] }}>
              {title}<Icon name="ChevronDown" size={14} color={c.muted} />
            </Pressable> : title}
            {!staleRead && !busy ? <Text style={{ color: theme.tokens.status.success, fontSize: theme.base.text.xxxs }}>{m.status_pc_live()}</Text> : null}
          </View> : null}
          <PageScroll key={`${selected}:${detail ?? tab}`} position={detail === 'alerts' ? alertsOffset : detail ? undefined : offset} inset={!shown}>
            {view.kind === 'none' ? <InfoNotice text={m.maquinas_vazio()} />
              : view.kind === 'down' ? <Down label={view.label} since={view.since} onRetry={onRetry} />
              : view.kind === 'error' ? (isOther && !view.refreshFailed ? <Unread onRetry={onRetry} /> : <Failed label={view.label} failure={view.failure} onRetry={onRetry} />)
              : remotePreview?.unreachable ? <Down label={remotePreview.label} onRetry={onRetry} />
              : remotePreview?.failed ? <Unread onRetry={onRetry} />
              : shown ? <>
                {refreshFailed ? <InfoNotice text={m.status_error_title()} /> : null}
                {detail ? <Pressable accessibilityRole="button" accessibilityLabel={m.native_settings_back()} onPress={back}
                  style={{ flexDirection: 'row', alignItems: 'center', minHeight: 44, gap: SPACE[1] }}>
                  <Icon name="ChevronLeft" size={16} color={c.accentText} />
                  <Text style={{ color: c.accentText, ...theme.type.meta }}>{m.native_settings_back()}</Text>
                </Pressable> : null}
                <Body snap={shown} controls={controls} serverId={serverId} page={detail ?? tab} machines={items}
                  onSelect={select} onJump={open} />
              </> : <Loading />}
          </PageScroll>
        </View>
      </View>
    </View>
  </Screen>;
}

/** O iOS reaplica contentOffset se ele mudar durante a rolagem. */
function PageScroll({ position, inset, children }: { position?: { current: number }; inset: boolean; children: ReactNode }) {
  const [initial] = useState(() => ({ x: 0, y: position?.current ?? 0 }));
  return <ScrollView contentInsetAdjustmentBehavior="never" contentOffset={initial}
    onScroll={position ? (e) => { position.current = Math.max(0, e.nativeEvent.contentOffset.y); } : undefined} scrollEventThrottle={50}
    contentContainerStyle={{ gap: SPACE[3], paddingHorizontal: SPACE[3], paddingBottom: SPACE[8], paddingTop: inset ? SPACE[3] : 0 }}>
    {children}
  </ScrollView>;
}

function Link({ title, hint, onPress }: { title: string; hint?: string; onPress: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Pressable accessibilityRole="button" accessibilityLabel={title} accessibilityValue={hint ? { text: hint } : undefined}
    onPress={() => { haptic.selection(); onPress(); }} style={({ pressed }) => ({ flexDirection: 'row', alignItems: 'center',
      minHeight: 48, paddingVertical: SPACE[2], gap: SPACE[2], borderBottomWidth: 1, borderBottomColor: c.border, backgroundColor: pressed ? c.hover : 'transparent' })}>
    <View style={{ flex: 1, gap: SPACE[0.5] }}>
      <Text style={{ fontWeight: theme.base.weight.semibold, fontSize: theme.base.text.xs, color: c.text }}>{title}</Text>
      {hint ? <Text style={{ ...theme.type.caption, color: c.muted }}>{hint}</Text> : null}
    </View>
    <Icon name="ChevronRight" size={16} color={c.muted} />
  </Pressable>;
}

function Body({ snap, controls, serverId, page, machines, onSelect, onJump }: {
  controls: ReturnType<typeof useStatusControls>;
  snap: StatusSnapshot; serverId?: string; page: Tab | Detail; machines: RailItem[] | null;
  onSelect: (id: string) => void; onJump: (target: Detail | 'sessions') => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const wide = useWindowDimensions().width >= 900;
  const { host, pc, server, sessions, exits, update, slow, outside, leftovers } = snap;
  const empty = <Text style={{ ...theme.type.meta, color: c.muted }}>{m.status_no_reading()}</Text>;
  const days = exits || update ? <DaysCard exits={exits} update={update} today={dayStartOf(snap.generated_at)} /> : null;
  const parts = pc ? <HangarPartsCard pc={pc} /> : server ? <ServerTiles server={server} /> : null;
  const health = <HealthCard attention={snap.attention} server={server} health={healthOf(snap)} expanded={page === 'alerts'} onJump={onJump} />;
  const pair = (a: ReactNode, b: ReactNode) => wide && a && b ? <View style={{ flexDirection: 'row', gap: SPACE[4] }}>
    <View style={{ flex: 1, gap: SPACE[3] }}>{a}</View><View style={{ flex: 1, gap: SPACE[3] }}>{b}</View>
  </View> : <>{a}{b}</>;

  if (page === 'alerts') return health;
  if (page === 'exits') return days ?? empty;
  if (page === 'server') return parts ?? empty;
  if (page === 'slow') return slow ? <SlowCard slow={slow} /> : empty;
  if (page === 'host') return host ? <HostCard host={host} /> : empty;
  if (page === 'outside') return outside || leftovers ? <OutsideCard outside={outside} leftovers={leftovers} /> : empty;
  if (page === 'machines') return snap.machines?.length ? <MachinesCard machines={snap.machines} selectable={machines} onSelect={onSelect} /> : empty;
  if (page === 'memory') {
    const groups = memoryGroups(snap);
    return groups && host ? <>
      <MemoryCard groups={groups} used={host.mem_total - host.mem_available} total={host.mem_total} />
      {parts}
      {sessions ? <Link title={m.status_sessions_title()} onPress={() => onJump('sessions')} /> : null}
    </> : empty;
  }
  if (page === 'sessions') return sessions ? sessions.items ? <>
    {sessions.items.length ? <SessionsKindCard items={sessions.items} /> : null}
    <SessionTableCard sessions={sessions} serverId={serverId} filter={controls.filter} sort={controls.sort}
      onFilter={controls.setFilter} onSort={controls.setSort} />
  </> : <SessionsCard sessions={sessions} /> : empty;

  const shared = <>
    {parts ? <Link title={m.status_parts_title()} hint={pc ? `${bytes(pc.hangar.rss_bytes)} · ${pct(pc.hangar.cpu_pct)}` : undefined} onPress={() => onJump('server')} /> : null}
    {snap.machines?.length ? <Link title={m.status_machines_title()} hint={m.status_machines_hint()} onPress={() => onJump('machines')} /> : null}
  </>;
  if (page === 'diagnostics') return pair(<>{health}{days}</>, <View>
    {shared}
    {slow ? <Link title={m.status_slow_title()} hint={m.status_slow_hint({
      slow: String(slow.hours.reduce((n, h) => n + h.slow, 0)), errors: String(slow.hours.reduce((n, h) => n + h.errors, 0)),
    })} onPress={() => onJump('slow')} /> : null}
    {host ? <Link title={m.status_host_resources()} hint={m.status_host_disk_use()} onPress={() => onJump('host')} /> : null}
    {outside || leftovers ? <Link title={m.status_outside_title()} onPress={() => onJump('outside')} /> : null}
  </View>);
  const grouped = !!pc && !!host && !!bandsOf({ host, pc });
  return pair(<>
    {health}
    {grouped ? <PcCard host={host} pc={pc} /> : server ? <ServerTiles server={server} /> : null}
    {pc ? <CpuLiveCard range={controls.range} onRange={controls.setRange} generatedAt={snap.generated_at} history={pc.cpu_history ?? []} /> : null}
  </>, <>
    {grouped ? <GroupTable host={host} pc={pc} /> : null}
    <View>
      {pc && host ? <Link title={m.status_memory_title()} hint={grouped ? m.status_memory_hint({ used: bytes(host.mem_total - host.mem_available), total: bytes(host.mem_total) }) : undefined} onPress={() => onJump('memory')} /> : null}
      {shared}
    </View>
  </>);
}

function Loading() {
  const c = useSettingsColors();
  const bone = (h: number, w: number | `${number}%` = '100%') => <View style={{ height: h, width: w, borderRadius: RADIUS.sm, backgroundColor: c.hover }} />;
  const card = (h: number, key: number) => <View key={key} style={{ padding: SPACE[4], gap: SPACE[3], borderRadius: RADIUS.lg, backgroundColor: c.inset }}>{bone(12, 120)}{bone(h)}</View>;
  return <View accessible accessibilityRole="progressbar" accessibilityLabel={m.status_loading()} style={{ gap: SPACE[4] }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3], padding: SPACE[4], borderRadius: RADIUS.lg, backgroundColor: c.inset }}>
      <View style={{ width: 52, height: 52, borderRadius: RADIUS.full, backgroundColor: c.hover }} />
      <View style={{ flex: 1, gap: SPACE[2] }}>{bone(16, 160)}{bone(11, 200)}</View>
    </View>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[4], padding: SPACE[4], borderRadius: RADIUS.lg, backgroundColor: c.inset }}>
      <View style={{ width: 150, height: 150, borderRadius: RADIUS.full, borderWidth: 13, borderColor: c.hover }} />
      <View style={{ flex: 1, gap: SPACE[2] }}>{bone(11, 80)}{bone(14)}{bone(14)}{bone(14)}</View>
    </View>
    {[86, 120, 160].map(card)}
  </View>;
}

/** Cartão grande de estado: ícone na cor do tom, título, texto e as ações. */
function StateCard({ tone, icon, title, body, children }: { tone: string; icon: 'TriangleAlert' | 'X'; title: string; body: string; children: ReactNode }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View accessibilityRole="alert" style={{ padding: SPACE[4], gap: SPACE[3], borderRadius: RADIUS.lg, backgroundColor: c.inset }}>
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: SPACE[3] }}>
      <View style={{ width: 52, height: 52, borderRadius: RADIUS.full, alignItems: 'center', justifyContent: 'center', backgroundColor: withAlpha(tone, 0.18) }}>
        <Icon name={icon} size={24} color={tone} />
      </View>
      <Text accessibilityRole="header" style={{ flex: 1, color: c.text, ...theme.type.heading }}>{title}</Text>
    </View>
    <Text style={{ color: c.muted, fontSize: theme.base.text.sm }}>{body}</Text>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: SPACE[2] }}>{children}</View>
  </View>;
}

function Failed({ label, failure, onRetry }: { label: string; failure: StatusFailure; onRetry: () => void }) {
  const { theme } = useUnistyles();
  // O 409 de identidade vem depois de a rota ser decidida: é o endereço que não provou ser a máquina, não um HTTP do servidor.
  const body = failure.reason === 'server_identity_unconfirmed' ? m.mobile_machines_identity_unconfirmed()
    : failure.code === 404 ? m.status_error_outdated({ server: label })
    : failure.code ? m.status_error_http({ server: label, code: String(failure.code) }) : m.status_error_other({ server: label });
  const copy = () => { void Clipboard.setStringAsync(`${label} /api/status: ${failure.detail}`).then(() => toast.ok(m.status_copied())); };
  return <StateCard tone={theme.tokens.status.warning} icon="TriangleAlert" title={m.status_error_title()} body={body}>
    <ActionButton icon="RefreshCw" label={m.status_retry()} onPress={onRetry} />
    <ActionButton icon="Copy" label={m.status_copy_detail()} onPress={copy} />
  </StateCard>;
}

/** Leitura automática de outra máquina que falhou: acompanhamento, não alarme; só o texto neutro e o "Tentar de novo". */
function Unread({ onRetry }: { onRetry: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={{ padding: SPACE[4], gap: SPACE[3], borderRadius: RADIUS.lg, backgroundColor: c.inset }}>
    <Text style={{ color: c.muted, fontSize: theme.base.text.sm }}>{m.status_error_title()}</Text>
    <View style={{ flexDirection: 'row' }}><ActionButton icon="RefreshCw" label={m.status_retry()} onPress={onRetry} /></View>
  </View>;
}

/** Servidor parado: o celular não sobe nada, só diz onde resolver. */
function Down({ label, since, onRetry }: { label: string; since?: number; onRetry: () => void }) {
  const { theme } = useUnistyles();
  const body = since !== undefined ? m.status_down_since({ time: duration(Date.now() - since) }) : m.status_down_body();
  return <StateCard tone={theme.tokens.status.error} icon="X" title={m.status_down_title({ server: label })} body={body}>
    <ActionButton icon="RefreshCw" label={m.status_retry()} onPress={onRetry} />
  </StateCard>;
}
