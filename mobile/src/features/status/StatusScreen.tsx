import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from 'react';
import { Platform, ScrollView, Text, View, useWindowDimensions, type LayoutChangeEvent } from 'react-native';
import { Stack, useFocusEffect, useLocalSearchParams, useRouter } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import * as Clipboard from 'expo-clipboard';
import { useUnistyles } from 'react-native-unistyles';
import { peerIds, railMachines, type StatusAttentionTarget, type StatusFailure, type StatusSnapshot } from '@hangar/core';
import { Pagina } from '../config/Pagina';
import { InfoNotice } from '../config/InfoNotice';
import { useSettingsColors, withAlpha } from '../config/colors';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { RADIUS, SPACE } from '../../theme/scale';
import { ActionButton } from './StatusParts';
import { CpuLiveCard, DaysCard, dayStartOf, HangarPartsCard, HealthCard, HostCard, MachinesCard, MemoryCard, OutsideCard, PcCard, ServerTiles,
  SessionsCard, SessionsKindCard, SessionTableCard, SlowCard, type Place } from './StatusBlocks';
import { bandsOf, duration, memoryGroups } from './format';
import { usePeerStatus, useStatus } from './useStatus';
import { useRailItems } from './machines';
import { MachineChips } from './MachineRail';
import * as m from '@hangar/core/src/paraglide/messages';

const TARGETS: StatusAttentionTarget[] = ['server', 'exits', 'machines', 'sessions', 'slow', 'host', 'outside'];
// Largura em que a tela passa a duas colunas (tablet).
const WIDE = 900;

export default function StatusScreen() {
  // A conexão só fica aberta com a tela em foco.
  const [focused, setFocused] = useState(false);
  useFocusEffect(useCallback(() => { setFocused(true); return () => setFocused(false); }, []));
  // A máquina mostrada vem do pedido (`machine`): o painel do ícone abre direto nela, e as pílulas só trocam o pedido.
  const { machine } = useLocalSearchParams<{ machine?: string }>();
  // Com outra máquina na tela, a daqui só alimenta a pílula: basta o retrato leve.
  const { view, retry, serverId, server, live } = useStatus(machine ? 'icon' : 'screen', focused);
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const scroll = useRef<ScrollView | null>(null);
  const snap = view.kind === 'ok' ? view.snap : undefined;
  const chosen = railMachines(snap)?.find((mc) => mc.id === machine && !mc.this_machine);
  const machines = snap?.machines;
  const others = useMemo(() => peerIds(machines).filter((id) => id !== chosen?.id), [machines, chosen?.id]);
  const full = useMemo(() => (chosen?.state === 'ok' ? [chosen.id] : []), [chosen?.state, chosen?.id]);
  // As pílulas leem as outras leves a cada 25 s; a escolhida vem completa a cada 5 s.
  const { peers: light } = usePeerStatus(server, others, { light: true, every: 25_000, active: focused && !!live });
  const { peers: fullPeers, reload } = usePeerStatus(server, full, { light: false, every: 5_000, active: focused && !!live });
  const merged = useMemo(() => ({ ...light, ...fullPeers }), [light, fullPeers]);
  const items = useRailItems(snap, merged);
  const remote = chosen ? items?.find((it) => it.id === chosen.id) : undefined;
  const local = items?.find((it) => it.local);
  const localId = local?.id;
  // Máquina do pedido que saiu da lista: volta a esta, e a leitura daqui volta a ser completa.
  useEffect(() => { if (machine && snap && !chosen) router.setParams({ machine: undefined }); }, [machine, snap, chosen, router]);
  const select = useCallback((id: string) => router.setParams({ machine: id === localId ? undefined : id }), [router, localId]);
  return <Pagina scrollRef={scroll}>
    <Stack.Screen options={{ title: m.status_title() }} />
    {view.kind === 'none' ? <InfoNotice text={m.maquinas_vazio()} /> : <>
      {items && local ? <MachineChips items={items} selected={remote?.id ?? local.id} onSelect={select} /> : null}
      <Text numberOfLines={1} style={{ color: c.faint, fontSize: theme.base.text.xs, marginBottom: -SPACE[2] }}>{remote?.label ?? view.label}</Text>
      {remote ? remote.snap ? <Body key={remote.id} snap={remote.snap} scroll={scroll} machine={remote.label} />
        : remote.unreachable ? <Unreachable label={remote.label} /> : remote.failed ? <Unread onRetry={() => reload(remote.id)} /> : <Loading />
        : view.kind === 'loading' ? <Loading /> : view.kind === 'down' ? <Down label={view.label} since={view.since} onRetry={retry} />
        : view.kind === 'error' ? <Failed label={view.label} failure={view.failure} onRetry={retry} /> : <Body key="local" snap={view.snap} scroll={scroll} serverId={serverId} />}
    </>}
  </Pagina>;
}

function Body({ snap, scroll, serverId, machine }: { snap: StatusSnapshot; scroll: RefObject<ScrollView | null>; serverId?: string; machine?: string }) {
  const header = useHeaderHeight();
  const router = useRouter();
  const wide = useWindowDimensions().width >= WIDE;
  // "Ver no Status" do painel do ícone chega com o bloco do aviso.
  const { jump: asked } = useLocalSearchParams<{ jump?: string }>();
  // Posição de cada bloco dentro da linha dele e de cada linha na rolagem (duas colunas no tablet).
  const places = useRef<Partial<Record<StatusAttentionTarget, { y: number; row?: string }>>>({});
  const rows = useRef<Record<string, number>>({});
  const [flash, setFlash] = useState<StatusAttentionTarget | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);
  // Uma função por alvo e linha, a mesma em todo retrato: os cartões em `memo` não redesenham por ela.
  const placers = useRef<Record<string, (y: number) => void>>({});
  const rowPlacers = useRef<Record<string, (e: LayoutChangeEvent) => void>>({});
  const place = (target: StatusAttentionTarget, row?: string) =>
    (placers.current[`${target}:${row ?? ''}`] ??= (y: number) => { places.current[target] = { y, row }; });
  const placeRow = (row: string) => (rowPlacers.current[row] ??= (e) => { rows.current[row] = e.nativeEvent.layout.y; });
  const jump = useCallback((target: StatusAttentionTarget) => {
    const at = places.current[target];
    if (!at) return;
    const y = at.y + (at.row ? rows.current[at.row] ?? 0 : 0);
    // No iOS o recuo do cabeçalho é do próprio ScrollView: o deslocamento zero fica embaixo dele.
    const top = Platform.OS === 'ios' ? header : 0;
    scroll.current?.scrollTo({ y: Math.max(-top, y - top - SPACE[3]), animated: true });
    setFlash(target);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => setFlash(null), 1200);
  }, [header, scroll]);
  useEffect(() => {
    const target = TARGETS.find((t) => t === asked);
    if (!target) return;
    // Espera os blocos medirem antes de rolar. O pedido só sai depois do pulo: tirá-lo antes muda
    // `asked` e a limpeza deste efeito cancelaria o pulo.
    const t = setTimeout(() => { jump(target); router.setParams({ jump: undefined }); }, 350);
    return () => clearTimeout(t);
  }, [asked, jump, router]);
  const at = (target: StatusAttentionTarget, row?: string): Place => ({ flash: flash === target, onLayout: place(target, row) });
  // No tablet, duas colunas lado a lado; no celular, uma embaixo da outra. `row` só vem quando a linha existe.
  const pair = (row: string | undefined, left: ReactNode, right: ReactNode, ratio = 1) => row
    ? <View onLayout={placeRow(row)} style={{ flexDirection: 'row', alignItems: 'flex-start', gap: SPACE[4] }}>
      <View style={{ flex: ratio, minWidth: 0, gap: SPACE[4] }}>{left}</View>
      <View style={{ flex: 1, minWidth: 0, gap: SPACE[4] }}>{right}</View>
    </View>
    : <>{left}{right}</>;
  const today = dayStartOf(snap.generated_at);
  const { host, pc, sessions } = snap;
  const items = sessions?.items;
  const groups = memoryGroups(snap);
  // A linha decidida antes dos blocos: quem está nela mede a posição dentro dela, quem não está, na rolagem.
  const pcRow = wide && (items || pc) ? 'pc' : undefined;
  const cpuRow = wide && pc && snap.machines ? 'cpu' : undefined;
  // Servidor antigo (sem faixas ou sem a lista de sessões): os blocos de antes no lugar dos novos.
  // Sem memória total (mem_total 0) não há faixas: os blocos de antes.
  const pcBlock = host && pc && bandsOf({ host, pc }) ? <PcCard host={host} pc={pc} exits={snap.exits} update={snap.update} today={today} machine={machine} {...at('exits', pcRow)} />
    : <>
      {snap.server ? <ServerTiles server={snap.server} onLayout={place('server', pcRow)} /> : null}
      {snap.exits || snap.update ? <DaysCard exits={snap.exits} update={snap.update} today={today} {...at('exits', pcRow)} /> : null}
    </>;
  const side = items || pc ? <>
    {items ? <SessionsKindCard items={items} /> : null}
    {pc ? <HangarPartsCard pc={pc} {...at('server', pcRow)} /> : null}
  </> : null;
  return <>
    <HealthCard attention={snap.attention} server={snap.server} onJump={jump} />
    {pair(pcRow, pcBlock, side)}
    {pair(cpuRow, pc ? <CpuLiveCard history={pc.cpu_history ?? []} /> : null,
      snap.machines ? <MachinesCard machines={snap.machines} {...at('machines', cpuRow)} /> : null, 2)}
    {groups && host ? <MemoryCard groups={groups} used={host.mem_total - host.mem_available} total={host.mem_total} /> : null}
    {sessions ? items ? <SessionTableCard sessions={sessions} serverId={serverId} {...at('sessions')} /> : <SessionsCard sessions={sessions} {...at('sessions')} /> : null}
    {snap.slow ? <SlowCard slow={snap.slow} {...at('slow')} /> : null}
    {host ? <HostCard host={host} {...at('host')} /> : null}
    {snap.outside || snap.leftovers ? <OutsideCard outside={snap.outside} leftovers={snap.leftovers} {...at('outside')} /> : null}
  </>;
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

/** Outra máquina que a lista desta marca fora do ar: o que fazer é com ela, não com o aparelho. */
function Unreachable({ label }: { label: string }) {
  const c = useSettingsColors();
  return <StateCard tone={c.muted} icon="X" title={m.mobile_status_machine_unreachable({ name: label })} body={m.mobile_status_machine_unreachable_body({ name: label })}>{null}</StateCard>;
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
