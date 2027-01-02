import { useContext, useMemo, useState, type ReactNode, type Ref } from 'react';
import { Pressable, Text, View, type ScrollView, type ScrollViewProps } from 'react-native';
import { useReducedMotion, type SharedValue } from 'react-native-reanimated';
import { KeyboardAwareScrollView, type KeyboardAwareScrollViewRef } from 'react-native-keyboard-controller';
import { useIsFocused, useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { disconnectOutsideApp, mainMachineGate, mainMachineHost, type OutsideAppKind, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { haptic } from '../../ui/haptics';
import { useNow } from '../../ui/useNow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useSettingsColors } from '../config/colors';
import { InfoNotice } from '../config/InfoNotice';
import { keptGet, serverScope, useKept } from '../config/keptState';
import { Pagina } from '../config/Pagina';
import { SectionCard } from '../config/SectionCard';
import { MachineGroup, MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { MainButton } from '../mainMachine/Buttons';
import { Glow } from '../mainMachine/MainMachineGate';
import { STAGE_HEIGHT, useClock } from '../mainMachine/Stage';
import { openMainMachine, useMainMachine, useMainMachineFollow } from '../mainMachine/store';
import { AppCard } from './AppCard';
import { AppLogo } from './AppLogo';
import { AppsStage } from './AppsStage';
import { ConnectOverlay } from './ConnectOverlay';
import { ConnectedPill } from './ConnectRows';
import { appLines, connectedName, shownApp, usedText, whereText, type AppLine } from './model';
import { DisconnectSheet, StrayApps } from './StrayApps';
import { useOutsideApps, useStrayApps } from './store';

// O botão do recado fica abaixo do campo e também precisa escapar do teclado.
const BELOW_FIELD = 72;
const NoteScroll = ({ ref, ...props }: ScrollViewProps & { ref?: Ref<ScrollView> }) =>
  <KeyboardAwareScrollView {...props} ref={ref as Ref<KeyboardAwareScrollViewRef>} bottomOffset={BELOW_FIELD} disableScrollOnKeyboardHide />;
/** O palco da página divide a tela com a lista. */
const INTRO_SCALE = 0.8;
const NONE: readonly OutsideAppKind[] = [];
/** De quanto em quanto tempo se confere qual é a principal e se ela responde. */
const HOST_READ_MS = 5_000;

/** Os apps entram pela máquina principal, qualquer que seja a ativa na tela. */
export default function OutsideAppsScreen() {
  const router = useRouter();
  const focused = useIsFocused();
  const away = useContext(WorkingMarkPaused);
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const remembered = useMainMachine((s) => s.remembered);
  useMainMachineFollow(focused && !away, HOST_READ_MS);
  const host = useMemo(() => mainMachineHost(servers, reads, remembered), [servers, reads, remembered]);
  const machines = useMemo(() => mainMachineGate(servers, reads, remembered).machines, [servers, reads, remembered]);
  const server = 'server' in host ? host.server : null;
  const settled = server !== null || host.state === 'missing';
  // Só a que já respondeu: antes disso, outro endereço da própria principal passaria por outra máquina.
  const others = useMemo(() => (settled ? servers.filter((one) => one.id !== server?.id && machines.some((machine) => machine.server === one.id && machine.status === 'on')) : []),
    [settled, server, servers, machines]);
  const { strays, forget } = useStrayApps(others, server?.id ?? '');
  const left = <StrayApps strays={strays} onGone={forget} />;

  if (server) return <OutsideApps key={serverScope(server)} server={server} off={host.state === 'off'} many={machines.length > 1} strays={left} />;
  if (!machines.length) return <Pagina><InfoNotice text={m.outside_apps_load_failed()} /></Pagina>;
  if (host.state === 'reading') return <Pagina><InfoNotice text={m.comum_carregando()} /></Pagina>;
  if (host.state === 'missing') return <Pagina><Notice error text={m.outside_apps_host_missing()} />{left}</Pagina>;
  // Sem nenhuma que possa ser a principal, a pergunta se fecharia sozinha: Máquinas diz o que falta em cada uma.
  const choose = () => { haptic.selection(); if (machines.some((machine) => machine.choosable)) openMainMachine(); else router.push('/config/maquinas' as never); };
  return <Pagina>
    <SectionCard icon="Monitor" title={m.outside_apps_host_choose_title()} subtitle={m.outside_apps_host_choose_body()} tone="warning">
      <View style={styles.card}><MainButton compact label={m.outside_apps_host_choose()} look="accent" onPress={choose} /></View>
    </SectionCard>
  </Pagina>;
}

/** `off`: a máquina dos apps não responde. `many`: há outras, e vale dizer por qual eles passam. */
function OutsideApps({ server, off, many, strays }: { server: Server; off: boolean; many: boolean; strays: ReactNode }) {
  const router = useRouter();
  const c = useSettingsColors();
  const focused = useIsFocused();
  const away = useContext(WorkingMarkPaused);
  const still = useReducedMotion();
  const live = focused && !away;
  const [connecting, setConnecting] = useState<OutsideAppKind | null>(null);
  // Com a ligação aberta, uma falta de resposta não a derruba: ela mesma avisa.
  const gone = off && connecting === null;
  const { k, view, failure, refresh, retry } = useOutsideApps(server, live && !gone);
  const [picked, setPicked] = useKept<string | null>(k('picked'), null);
  const [leaving, setLeaving] = useKept<string | null>(k('leaving'), null);
  const [error, setError] = useKept(k('error'), '');
  const [asked, setAsked] = useState<{ id: string; name: string } | null>(null);
  const [asking, setAsking] = useState(false);
  const clock = useClock(!still && live && connecting === null);
  const now = useNow(live, 30_000);
  const lines = useMemo(() => (view ? appLines(view) : []), [view]);

  const disconnect = async () => {
    if (!asked || keptGet<string | null>(k('leaving'), null) !== null) return;
    haptic.selection(); setAsking(false); setError(''); setLeaving(asked.id);
    try {
      await disconnectOutsideApp(server, asked.id);
      haptic.success();
      // A falha desta releitura não é a do corte: a espera por mudança lê de novo sozinha.
      await refresh().catch(() => {});
    } catch { haptic.error(); setError(m.outside_apps_action_failed()); } finally { setLeaving(null); }
  };
  const again = <MachineGroup><MachineRow title={m.outside_apps_retry()} action onPress={retry} /></MachineGroup>;

  if (gone) return <Pagina><Notice error text={m.outside_apps_host_off({ machine: server.label })} />{strays}</Pagina>;
  if (failure === 'outdated') return <Pagina><InfoNotice text={m.outside_apps_outdated({ machine: server.label })} />{again}{strays}</Pagina>;
  if (!view) return <Pagina>{failure ? <><Notice error text={m.outside_apps_load_failed()} />{again}</> : <InfoNotice text={m.comum_carregando()} />}{strays}</Pagina>;

  const shown = shownApp(view, picked);
  const empty = !view.apps.length;
  const through = many ? <Text style={[styles.host, { color: c.muted }]}>{m.outside_apps_host({ machine: server.label })}</Text> : null;
  const tap = (line: AppLine) => {
    haptic.selection();
    if (line.app) setPicked(line.app.id); else setConnecting(line.entry.kind);
  };
  return <Pagina Scroll={NoteScroll}>
    {failure ? <Notice error text={m.outside_apps_load_failed()} /> : null}
    {view.fault ? <Notice error text={m.outside_apps_fault()} /> : null}
    <Notice error text={error} />
    {empty ? <><Intro clock={clock} />{through}</> : null}
    {!view.address ? <SectionCard icon="Cloud" title={m.outside_apps_need_connect_title()} subtitle={m.outside_apps_need_connect_body({ machine: server.label })} tone="warning">
      <View style={styles.card}><MainButton compact label={m.outside_apps_need_connect_open()} look="accent" onPress={() => { haptic.selection(); router.push('/connect' as never); }} /></View>
    </SectionCard> : null}
    <SectionCard>
      <View style={styles.list}>
        {lines.map((line) => <Line key={line.key} line={line} now={now} selected={!!line.app && line.app.id === shown?.id} intro={empty} disabled={!line.app && view.fault} onPress={() => tap(line)} />)}
      </View>
    </SectionCard>
    {empty ? null : through}
    {strays}
    {shown ? <AppCard key={shown.id} server={server} app={shown} k={k} rev={view.rev} live={live && connecting === null} leaving={leaving === shown.id}
      onDisconnect={() => { haptic.selection(); setAsked({ id: shown.id, name: connectedName(shown) }); setAsking(true); }} /> : null}
    <DisconnectSheet name={asked && asked.name} open={asking} onClose={() => setAsking(false)} onConfirm={() => { void disconnect(); }} />
    {connecting ? <ConnectOverlay server={server} view={view} failure={failure} first={connecting} refresh={refresh}
      onClose={(connected) => { if (connected) setPicked(connected); setConnecting(null); }} /> : null}
  </Pagina>;
}

/** Sem nenhum app: a mesma apresentação da tela de conectar. */
function Intro({ clock }: { clock: SharedValue<number> }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(0);
  const inner = width / INTRO_SCALE;
  return <View onLayout={(event) => setWidth(event.nativeEvent.layout.width)}>
    <View pointerEvents="none" style={styles.glow}><Glow clock={clock} color={theme.tokens.accent.base} /></View>
    <View style={styles.introStage}>
      {width ? <View style={[styles.scaled, { left: (width - inner) / 2, transform: [{ scale: INTRO_SCALE }] }]}>
        <AppsStage chosen={null} name="" status="" connected={NONE} phase="choose" waiting={false} beats={0} width={inner} clock={clock} />
      </View> : null}
    </View>
    <Text accessibilityRole="header" style={[styles.introTitle, { color: c.text }]}>{m.outside_apps_intro_title()}</Text>
    <Text style={[styles.introBody, { color: c.muted }]}>{m.outside_apps_intro_body()}</Text>
  </View>;
}

/** Um app da lista: o conectado abre o cartão dele; o outro, a tela de conectar. `intro`: diz onde cada um funciona. */
function Line({ line, now, selected, intro, disabled, onPress }: { line: AppLine; now: number; selected: boolean; intro: boolean; disabled: boolean; onPress: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { app, entry, name } = line;
  const text = app ? usedText(app, now) : intro ? whereText(entry.kind) : m.outside_apps_connect();
  return <Pressable accessibilityRole="button" accessibilityLabel={app ? name : m.outside_apps_connect_app({ app: name })} accessibilityValue={{ text: app ? `${m.outside_apps_connected()}. ${text}` : text }}
    accessibilityState={{ selected, disabled }} disabled={disabled} onPress={onPress}
    style={({ pressed }) => [styles.line, selected && { backgroundColor: c.accentDim }, pressed && { backgroundColor: c.hover }, disabled && styles.dim]}>
    <View style={[styles.logo, entry.kind === 'other' && { backgroundColor: theme.tokens.fillSubtle }]}>
      <AppLogo kind={entry.kind} size={entry.kind === 'other' ? 28 : 38} />
      <View style={[styles.dot, { backgroundColor: app ? theme.tokens.status.success : c.faint, borderColor: theme.tokens.bg.surface }]} />
    </View>
    <View style={styles.texts}>
      <Text style={[styles.name, { color: c.text }]}>{name}</Text>
      <Text style={[styles.small, { color: c.muted }]}>{text}</Text>
    </View>
    {app ? <ConnectedPill /> : intro ? <Text style={[styles.connect, { color: c.accentText }]}>{m.outside_apps_connect()}</Text> : null}
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  card: { flexDirection: 'row', paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[4] },
  list: { padding: theme.base.space[1.5] },
  line: { minHeight: 62, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[2], borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  logo: { width: 38, height: 38, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  dot: { position: 'absolute', right: -3, bottom: -3, width: 12, height: 12, borderWidth: 2, borderRadius: theme.base.radius.full },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  connect: { paddingRight: theme.base.space[1], fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  dim: { opacity: 0.5 },
  glow: { position: 'absolute', top: -130, left: -theme.base.space[3], right: -theme.base.space[3], height: 430 },
  introStage: { height: STAGE_HEIGHT * INTRO_SCALE },
  scaled: { position: 'absolute', top: 0, transformOrigin: 'top' },
  introTitle: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, letterSpacing: -0.44, textAlign: 'center' },
  introBody: { marginTop: theme.base.space[1], marginBottom: theme.base.space[2], fontSize: theme.base.text.sm, lineHeight: 20, textAlign: 'center' },
  host: { fontSize: theme.base.text.xs, lineHeight: 18, textAlign: 'center' },
}));
