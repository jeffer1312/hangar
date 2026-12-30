import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  ActivityIndicator, Pressable, Text, TextInput, View, useWindowDimensions, type LayoutChangeEvent, type NativeScrollEvent, type NativeSyntheticEvent,
} from 'react-native';
import { Image } from 'expo-image';
import { MenuView } from '@react-native-menu/menu';
import { LinearGradient } from 'expo-linear-gradient';
import Animated, { FadeOut, LinearTransition, withTiming, type EntryExitAnimationFunction } from 'react-native-reanimated';
import Svg, { Defs, RadialGradient, Rect, Stop } from 'react-native-svg';
import { useIsFocused, useRouter } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import {
  assistantBetaMachine, assistantSettingsBody, deleteAssistantNote, discoverAssistant, errorText, getAssistant, getAssistantOverview,
  getAssistantSlackChannels, IGNORED_ITEM_MAX, IGNORED_MAX, MAX_INSTRUCTIONS, PENDING_AFTER_HOURS, putAssistantSettings, WATCHED_MAX,
  type AssistantSlackChannel,
  runAssistant, validDreamHour, type AssistantDiscovery, type AssistantEffort, type AssistantIntegration, type AssistantIntegrationLogo, type AssistantNote,
  type AssistantOverview, type AssistantPlace, type AssistantSettings, type AssistantSettingsInput, type Server, type AssistantEngineSlot,
} from '@hangar/core';
import { EnginesSection } from './EnginesCard';
import { WhatsappAgentRow } from './WhatsappAgentRow';
import { Pagina } from '../config/Pagina';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { withAlpha } from '../config/colors';
import { LOGOS } from './AssistantApps';
import { AssistantMark } from './AssistantMark';
import { AssistantVideo } from './AssistantVideo';
import {
  Button, Collapse, Disclosure, HoldButton, Marquee, PageCard, PingRing, Reveal, SavedIndicator, Shimmer, Spark, Tap, Toggle, useCountUp, usePalette,
  type Palette, type SaveState,
} from './AssistantPageParts';
import { errorCode, errorStatus, formatBudget, markAssistantRunning, refreshAssistantBeta, useAssistantLive } from './model';
import {
  WEEK_ORDER, activityLine, activityTime, daysText, machineIcon, moveAssistant, nextRunPhrase, turnOffAssistant, turnOnAssistant,
  unreachableMachines, weekStat, weekdayName,
} from './page';
import * as m from '@hangar/core/src/paraglide/messages';

type Load =
  | { kind: 'loading' }
  | { kind: 'error'; text: string }
  | { kind: 'none' }
  | { kind: 'ready'; found: AssistantDiscovery; place: AssistantPlace };
type Overview = { kind: 'loading' } | { kind: 'old' } | { kind: 'error'; text: string } | { kind: 'ok'; data: AssistantOverview };
type Scope = 'master' | 'how' | 'notes' | 'machine' | 'apps' | 'watch' | 'channels' | 'when' | 'model';

const MODELS = [
  { id: 'sonnet', label: 'Sonnet', hint: m.assistant_page_model_sonnet },
  { id: 'opus', label: 'Opus', hint: m.assistant_page_model_opus },
  { id: 'haiku', label: 'Haiku', hint: m.assistant_page_model_haiku },
];
const EXAMPLES = [m.assistant_page_ex_short, m.assistant_page_ex_urgent, m.assistant_page_ex_random];
const BASE_RULES = [m.assistant_page_base_1, m.assistant_page_base_2, m.assistant_page_base_3, m.assistant_page_base_4];
// A vitrine do que dá para conectar; nomes de marca não se traduzem, a Agenda sim.
const CATALOG: { name: () => string; logo?: AssistantIntegrationLogo; glyph?: string }[] = [
  { name: () => 'Slack', logo: 'slack' }, { name: () => 'Gmail', logo: 'gmail' }, { name: m.assistant_page_gcal_name, logo: 'googlecalendar' },
  { name: () => 'GitHub', glyph: '⌥' }, { name: () => 'Linear', glyph: '◐' }, { name: () => 'Notion', glyph: 'N' }, { name: () => 'Jira', glyph: '◆' },
  { name: () => 'Sentry', glyph: '⚑' }, { name: () => 'Figma', glyph: '✦' }, { name: () => 'WhatsApp', glyph: '✆' },
];
const FEATURED: Record<AssistantIntegrationLogo, () => string> = {
  slack: m.assistant_page_app_slack, gmail: m.assistant_page_app_gmail, googlecalendar: m.assistant_page_app_gcal,
};
const HANGAR = 'Hangar';
const HANGAR_GLYPH = '⌘';
const SAVED_MS = 1600;
const DEBOUNCE_MS = 700;

const pick = (from: AssistantSettings, patch: AssistantSettingsInput) =>
  Object.fromEntries(Object.keys(patch).map((k) => [k, from[k as keyof AssistantSettings]])) as Partial<AssistantSettings>;
const lowerFirst = (s: string) => s.charAt(0).toLowerCase() + s.slice(1);

// Etiqueta e horário entram crescendo de 0,9 e aparecendo; saem do mesmo jeito, mais rápido.
const popIn: EntryExitAnimationFunction = () => {
  'worklet';
  return { initialValues: { opacity: 0, transform: [{ scale: 0.9 }] },
    animations: { opacity: withTiming(1, { duration: 220 }), transform: [{ scale: withTiming(1, { duration: 220 }) }] } };
};
const popOut: EntryExitAnimationFunction = () => {
  'worklet';
  return { initialValues: { opacity: 1, transform: [{ scale: 1 }] },
    animations: { opacity: withTiming(0, { duration: 120 }), transform: [{ scale: withTiming(0.9, { duration: 120 }) }] } };
};
const dropIn: EntryExitAnimationFunction = () => {
  'worklet';
  return { initialValues: { opacity: 0, transform: [{ translateY: -6 }] },
    animations: { opacity: withTiming(1, { duration: 350 }), transform: [{ translateY: withTiming(0, { duration: 350 }) }] } };
};

/** Configurações › Assistente: um interruptor para todas as máquinas, o que ele faz na semana e tudo o que ele segue,
 *  gravando sozinho. Lê e grava na máquina dona (sem dona, na que receberia o interruptor). */
export function AssistantPage() {
  const router = useRouter();
  const focused = useIsFocused();
  const servers = useServers((s) => s.servers);
  const [load, setLoad] = useState<Load>({ kind: 'loading' });
  const [settings, setSettings] = useState<AssistantSettings | null>(null);
  const [overview, setOverview] = useState<Overview>({ kind: 'loading' });
  const [errors, setErrors] = useState<Partial<Record<Scope, string>>>({});
  const setError = useCallback((scope: Scope, text: string) => setErrors((e) => ({ ...e, [scope]: text })), []);
  const place = load.kind === 'ready' ? load.place : null;
  const placeRef = useRef(place);
  placeRef.current = place;
  const loadRef = useRef(load);
  loadRef.current = load;
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  // O evento `assistant` e a contagem de sessões vêm do stream da lista: com a página aberta ele fica ligado.
  useEffect(() => useSessions.getState().retain(), []);

  const loadGen = useRef(0);
  const discover = useCallback(async (quiet: boolean) => {
    const gen = ++loadGen.current;
    if (!quiet) setLoad({ kind: 'loading' });
    const state = useServers.getState();
    try {
      const found = await discoverAssistant(state.servers);
      if (gen !== loadGen.current) return;
      let target: AssistantPlace | null;
      try { target = found.owner ?? assistantBetaMachine(found, state.activeId); }
      catch {
        if (quiet) setError('master', m.assistant_status_stale());
        else setLoad({ kind: 'error', text: m.assistant_error_unreachable({ machines: unreachableMachines(found) }) });
        return;
      }
      if (!target) { setLoad({ kind: 'none' }); return; }
      setSettings(target.status.settings);
      setLoad({ kind: 'ready', found, place: target });
    } catch (e) {
      if (gen !== loadGen.current) return;
      if (quiet) setError('master', errorText(e));
      else setLoad({ kind: 'error', text: errorText(e) });
    }
  }, [setError]);
  const loadedOnce = useRef(false);
  useEffect(() => {
    void discover(loadedOnce.current);
    loadedOnce.current = true;
  }, [servers, discover]);

  const placeId = place?.server.id;
  // A resposta (ou a falha) de uma leitura que já não é a última, ou de outra máquina, não entra: a semana de A não
  // aparece com o nome de B.
  const overviewGen = useRef(0);
  const loadOverview = useCallback(async () => {
    const at = placeRef.current;
    if (!at) return null;
    const gen = ++overviewGen.current;
    const current = () => gen === overviewGen.current && placeRef.current?.server.id === at.server.id;
    try {
      const data = await getAssistantOverview(at.server);
      if (!current()) return null;
      setOverview({ kind: 'ok', data });
      return data;
    } catch (e) {
      if (current()) setOverview(errorStatus(e) === 404 ? { kind: 'old' } : { kind: 'error', text: errorText(e) });
      return null;
    }
  }, []);
  useEffect(() => { if (placeId) { setOverview({ kind: 'loading' }); void loadOverview(); } }, [placeId, loadOverview]);

  // A volta das integrações (Conectar) relê: o app conectado aparece na lista.
  const integrationsOpened = useRef(false);
  const wasFocused = useRef(focused);
  useEffect(() => {
    const back = focused && !wasFocused.current;
    wasFocused.current = focused;
    if (back && integrationsOpened.current) { integrationsOpened.current = false; void discover(true); }
  }, [focused, discover]);
  const openIntegrations = () => {
    const at = placeRef.current;
    if (at && useServers.getState().activeId !== at.server.id) useServers.getState().setActive(at.server.id);
    integrationsOpened.current = true;
    router.push('/config/integrations' as never);
  };
  const openChat = () => router.navigate('/assistant' as never);

  // Gravações em fila: a resposta de cada uma traz só os campos que ela mandou, sem desfazer o que veio antes, e a mais nova
  // do mesmo campo chega por último. O indicador "Salvando/Salvo" é só das instruções; as outras seções avisam por toast.
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const [save, setSave] = useState<{ state: SaveState; text: string }>({ state: 'idle', text: '' });
  const savedTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const editSeq = useRef(0);
  const lastEdit = useRef<Record<string, number>>({});
  const showSave = useCallback((state: SaveState, text = '') => {
    if (savedTimer.current) clearTimeout(savedTimer.current);
    setSave({ state, text });
    if (state === 'saved') savedTimer.current = setTimeout(() => setSave({ state: 'idle', text: '' }), SAVED_MS);
  }, []);
  useEffect(() => () => { if (savedTimer.current) clearTimeout(savedTimer.current); }, []);
  // O que a máquina tem gravado, base do corpo inteiro na anterior à API 48: o da página na dona, senão o da descoberta.
  const storedAt = useCallback((id: string): AssistantSettings | null => {
    if (placeRef.current?.server.id === id) return settingsRef.current;
    const l = loadRef.current;
    return l.kind === 'ready' ? l.found.answers.find((a) => a.server.id === id)?.status?.settings ?? null : null;
  }, []);
  const persist = useCallback((patch: AssistantSettingsInput | (() => AssistantSettingsInput), scope: Scope, opts: PersistOpts = {}) => {
    const server = opts.server ?? placeRef.current?.server;
    if (!server) return Promise.resolve(false);
    // Uma edição do mesmo campo que entrou na fila depois desta já está na tela: a resposta desta não a desfaz.
    const seq = ++editSeq.current;
    const keys = typeof patch === 'function' ? [] : Object.keys(patch);
    for (const k of keys) lastEdit.current[k] = seq;
    const later = (k: string) => (lastEdit.current[k] ?? seq) > seq;
    setError(scope, '');
    if (opts.indicator) showSave('saving');
    const run = async () => {
      try {
        const stored = storedAt(server.id);
        const body = typeof patch === 'function' ? patch() : patch;
        const next = await putAssistantSettings(server, stored ? assistantSettingsBody(stored, body) : body);
        const saved = pick(next, body);
        // A próxima da fila monta o corpo antes do render: a base precisa já trazer esta gravação.
        if (placeRef.current?.server.id === server.id && settingsRef.current) settingsRef.current = { ...settingsRef.current, ...saved };
        const shown = Object.fromEntries(Object.entries(saved).filter(([k]) => !later(k)));
        setSettings((s) => (s ? { ...s, ...shown } : s));
        if (opts.indicator) showSave('saved');
        if (opts.ok) toast.ok(opts.ok);
        return true;
      } catch (e) {
        if (!keys.some(later)) opts.revert?.();
        const text = m.assistant_page_save_failed({ error: errorText(e) });
        haptic.error();
        setError(scope, text);
        if (opts.indicator) showSave('error', text);
        if (opts.away) toast.erro(text);
        return false;
      }
    };
    const done = queue.current.then(run);
    queue.current = done;
    return done;
  }, [setError, showSave, storedAt]);

  // A próxima rodada muda com horário e dia: relê o estado sem mexer no que está sendo editado.
  const refreshStatus = useCallback(async () => {
    const at = placeRef.current;
    if (!at) return null;
    try {
      const status = await getAssistant(at.server);
      setLoad((l) => (l.kind === 'ready' && l.place.server.id === at.server.id ? { ...l, place: { ...l.place, status } } : l));
      return status;
    } catch { setError('master', m.assistant_status_stale()); return null; }
  }, [setError]);

  // Interruptor único.
  const [masterBusy, setMasterBusy] = useState(false);
  const [optimistic, setOptimistic] = useState<boolean | null>(null);
  const toggleMaster = async (next: boolean) => {
    if (load.kind !== 'ready' || masterBusy) return;
    setOptimistic(next); setMasterBusy(true); setError('master', '');
    // A descoberta é de quando a página leu; o que a página gravou desde então na máquina dela vale mais.
    const found = withSettings(load.found, load.place.server.id, settings);
    try {
      if (next) await turnOnAssistant(assistantBetaMachine(found, useServers.getState().activeId));
      else await turnOffAssistant(found);
      toast.ok(next ? m.assistant_page_master_on() : m.assistant_page_master_off());
    } catch (e) { haptic.error(); setError('master', errorText(e)); }
    await discover(true);
    setOptimistic(null); setMasterBusy(false);
    void refreshAssistantBeta(useServers.getState().servers, useServers.getState().activeId);
  };

  // Rodar agora: gira até o evento ao vivo da máquina dizer que a rodada acabou. Antes do primeiro evento vale o estado lido.
  const [runBusy, setRunBusy] = useState(false);
  const liveRunning = useAssistantLive((s) => (placeId ? s.byServer[placeId]?.running : undefined));
  const liveReading = useAssistantLive((s) => (placeId ? s.byServer[placeId]?.reading ?? null : null));
  const roundRunning = liveRunning ?? !!place?.status.running;
  const running = runBusy || roundRunning;
  const run = async () => {
    if (!place || running) return;
    setRunBusy(true); setError('master', '');
    const seen = useAssistantLive.getState().byServer[place.server.id];
    try { await runAssistant(place.server); markAssistantRunning(place.server.id, seen); }
    catch (e) { haptic.error(); setError('master', errorText(e)); }
    finally { setRunBusy(false); }
  };
  // Só a rodada que a máquina rodou termina com a atividade relida; o pedido recusado não.
  const wasRunning = useRef(roundRunning);
  useEffect(() => {
    const ended = wasRunning.current && !roundRunning;
    wasRunning.current = roundRunning;
    if (!ended) return;
    void loadOverview().then((data) => {
      if (data) toast.ok(data.activity[0]?.posted === false ? m.assistant_page_round_done_quiet() : m.assistant_page_round_done());
    });
  }, [roundRunning, loadOverview]);

  // Partes que só animam à vista: o topo e a faixa de logos.
  const { height: viewport } = useWindowDimensions();
  const ranges = useRef<Record<'head' | 'column' | 'apps', [number, number]>>({ head: [0, 0], column: [0, 0], apps: [0, 0] });
  const scrollY = useRef(0);
  const [visible, setVisible] = useState({ head: true, apps: false });
  const recompute = useCallback(() => {
    const y = scrollY.current;
    const r = ranges.current;
    const sees = (top: number, bottom: number) => bottom > y && top < y + viewport;
    const apps = sees(r.column[0] + r.apps[0], r.column[0] + r.apps[1]);
    const head = sees(r.head[0], r.head[1]) || r.head[1] === 0;
    setVisible((v) => (v.head === head && v.apps === apps ? v : { head, apps }));
  }, [viewport]);
  const measure = (key: 'head' | 'column' | 'apps') => (e: LayoutChangeEvent) => {
    const { y, height } = e.nativeEvent.layout;
    ranges.current[key] = [y, y + height];
    recompute();
  };
  const onScroll = (e: NativeSyntheticEvent<NativeScrollEvent>) => { scrollY.current = e.nativeEvent.contentOffset.y; recompute(); };

  if (load.kind === 'loading') return <Pagina><Centered><ActivityIndicator /><Muted>{m.assistant_loading()}</Muted></Centered></Pagina>;
  if (load.kind === 'error') return <Pagina><Centered><ErrorText text={load.text} />
    <Button label={m.assistant_retry()} onPress={() => void discover(false)} /></Centered></Pagina>;
  if (load.kind === 'none' || !settings) return <Pagina><Centered><Muted>{m.assistant_page_none()}</Muted></Centered></Pagina>;

  const { found } = load;
  const at = load.place;
  const on = optimistic ?? !!found.owner;
  const ready = overview.kind === 'ok';
  const active = focused && on;
  return (
    <Pagina onScroll={onScroll}>
      <View onLayout={measure('head')}>
        <Reveal>
          <Head place={at} reading={liveReading} on={on} busy={masterBusy} running={running} animate={active && visible.head}
            error={errors.master ?? ''} onToggle={(v) => void toggleMaster(v)} onRun={() => void run()} onOpen={openChat} />
        </Reveal>
      </View>
      <Reveal delay={60}>
        <Dim on={on}><Stats overview={overview} ready={ready} /></Dim>
      </Reveal>
      {/* Fora do esmaecido: o tutorial de configurar serve justamente com o Assistente desligado. */}
      <Reveal delay={90}>
        <PageCard icon="CirclePlay" title={m.assistant_page_video_title()} subtitle={m.assistant_page_video_sub()}>
          <AssistantVideo />
        </PageCard>
      </Reveal>
      <View onLayout={measure('column')}>
        <Reveal delay={120}>
          <Dim on={on}>
            <View style={styles.column}>
              <HowCard place={at} settings={settings} persist={persist} save={save} showSave={showSave} error={errors.how ?? ''}
                notesError={errors.notes ?? ''} setError={setError} setSettings={setSettings} />
              <WhereCard found={found} place={at} settings={settings} error={errors.machine ?? ''} setError={setError}
                onMoved={async () => { await discover(true); void refreshAssistantBeta(useServers.getState().servers, useServers.getState().activeId); }} />
              <AppsCard place={at} settings={settings} persist={persist} setSettings={setSettings} error={errors.apps ?? ''}
                marquee={active && visible.apps} onConnect={openIntegrations} onLayout={measure('apps')} />
              <WhatsappAgentRow server={at.server} />
              {settings.watch_waiting !== undefined ? <WatchCard settings={settings} persist={persist} setSettings={setSettings}
                error={errors.watch ?? ''} setError={setError} /> : null}
              {settings.watched_channels !== undefined ? <ChannelsCard place={at} settings={settings} setSettings={setSettings}
                error={errors.channels ?? ''} setError={setError} onConnect={openIntegrations} /> : null}
              <CanCard />
              <WhenCard place={at} settings={settings} persist={persist} setSettings={setSettings} error={errors.when ?? ''}
                setError={setError} refreshStatus={refreshStatus} />
              <ModelCard owner={at.server.id} server={at.server} settings={settings} persist={persist} setSettings={setSettings} error={errors.model ?? ''} setError={setError} />
              <ActivityCard overview={overview} place={at} onAll={openChat} />
            </View>
          </Dim>
        </Reveal>
      </View>
    </Pagina>
  );
}

/** `server`: grava nessa máquina mesmo com a página já fora dela; `away`: a falha avisa por toast, porque a seção já saiu. */
type PersistOpts = { revert?: () => void; indicator?: boolean; ok?: string; server?: Server; away?: boolean };
/** `patch` como função monta o corpo na hora de gravar, depois das gravações que estavam na fila. */
type Persist = (patch: AssistantSettingsInput | (() => AssistantSettingsInput), scope: Scope, opts?: PersistOpts) => Promise<boolean>;
type SetSettings = React.Dispatch<React.SetStateAction<AssistantSettings | null>>;

function withSettings(found: AssistantDiscovery, id: string, settings: AssistantSettings | null): AssistantDiscovery {
  if (!settings) return found;
  const place = (p: AssistantPlace): AssistantPlace => (p.server.id === id ? { ...p, status: { ...p.status, settings } } : p);
  return { ...found, owner: found.owner && place(found.owner),
    answers: found.answers.map((a) => (a.status && a.server.id === id ? { ...a, status: { ...a.status, settings } } : a)) };
}

/** Desligado, o resto da página apaga e não responde ao toque. */
function Dim({ on, children }: { on: boolean; children: ReactNode }) {
  return <View style={{ opacity: on ? 1 : 0.45 }} pointerEvents={on ? 'auto' : 'none'}>{children}</View>;
}

function Head({ place, reading, on, busy, running, animate, error, onToggle, onRun, onOpen }: {
  place: AssistantPlace; reading: string | null; on: boolean; busy: boolean; running: boolean; animate: boolean; error: string;
  onToggle: (v: boolean) => void; onRun: () => void; onOpen: () => void;
}) {
  const p = usePalette();
  const live = on ? p.ok : p.ter;
  return (
    <View style={[styles.head, { borderColor: p.line }]}>
      <LinearGradient colors={[p.s2, p.s1]} style={StyleSheet.absoluteFill} />
      <Svg style={StyleSheet.absoluteFill} viewBox="0 0 100 100" preserveAspectRatio="none">
        <Defs>
          <RadialGradient id="glowTop" cx="0" cy="0" rx="120" ry="140" fx="0" fy="0" gradientUnits="userSpaceOnUse">
            <Stop offset="0" stopColor={p.acc} stopOpacity={0.16} /><Stop offset="0.55" stopColor={p.acc} stopOpacity={0} />
          </RadialGradient>
          <RadialGradient id="glowLow" cx="75" cy="125" r="45" gradientUnits="userSpaceOnUse">
            <Stop offset="0" stopColor={p.acc} stopOpacity={0.1} /><Stop offset="1" stopColor={p.acc} stopOpacity={0} />
          </RadialGradient>
        </Defs>
        <Rect x="0" y="0" width="100" height="100" fill="url(#glowTop)" />
        <Rect x="0" y="0" width="100" height="100" fill="url(#glowLow)" />
      </Svg>
      <View style={styles.headRow}>
        <View style={[styles.mark, { backgroundColor: p.accA(0.12), borderColor: p.accA(0.3), shadowColor: p.acc }]}>
          <PingRing active={on && animate && !running} />
          <View style={{ opacity: on ? 1 : 0.35 }}>
            <AssistantMark size={34} color={p.ink} inner={p.acc2} running={running} active={animate} breathe={false} halo={false} />
          </View>
        </View>
        <View style={styles.headTexts}>
          <View style={styles.meta}>
            <View style={styles.liveRow}>
              <View style={[styles.liveHalo, { backgroundColor: withAlpha(live, 0.25) }]}><View style={[styles.liveDot, { backgroundColor: live }]} /></View>
              <Text style={[styles.metaText, styles.liveText, { color: live }]}>{on ? m.assistant_page_on() : m.assistant_page_off()}</Text>
            </View>
            <Text style={[styles.metaText, { color: p.sub }]}>·</Text>
            <Text style={[styles.metaText, { color: p.sub }]}>{m.assistant_page_where({ machine: place.server.label })}</Text>
            <Text style={[styles.metaText, { color: p.sub }]}>·</Text>
            {running ? <Shimmer style={styles.metaText} text={reading ? m.assistant_page_reading({ what: reading }) : m.assistant_reading_generic()} />
              : <Text style={[styles.metaText, { color: p.sub }]}>{on ? nextRunPhrase(place.status.next_run_at) : m.assistant_page_kept()}</Text>}
          </View>
        </View>
        <Toggle value={on} disabled={busy} onChange={onToggle} label={m.assistant_page_master()} />
      </View>
      <View style={styles.acts}>
        <Button kind="ghost" label={running ? m.assistant_page_running() : m.assistant_run_now()} busy={running} disabled={!on} onPress={onRun} />
        <Button label={m.assistant_page_open_chat()} onPress={onOpen} />
      </View>
      <ErrorText text={error} />
    </View>
  );
}

function Stats({ overview, ready }: { overview: Overview; ready: boolean }) {
  const days = overview.kind === 'ok' ? overview.data.days : [];
  const rounds = weekStat(days, 'rounds', 'with_news');
  const cards = weekStat(days, 'cards', 'cards_accepted');
  const sessions = weekStat(days, 'sessions_opened');
  const cost = weekStat(days, 'cost_usd');
  const count = (n: number) => String(Math.round(n));
  return (
    <View style={styles.stats}>
      <Stat label={m.assistant_page_stat_rounds()} value={rounds.value} format={count} bars={rounds.bars} ready={ready}
        sub={m.assistant_page_stat_rounds_sub({ count: rounds.sub })} />
      <Stat label={m.assistant_page_stat_cards()} value={cards.value} format={count} bars={cards.bars} ready={ready}
        sub={m.assistant_page_stat_cards_sub({ count: cards.sub })} />
      <Stat label={m.assistant_page_stat_sessions()} value={sessions.value} format={count} bars={sessions.bars} ready={ready}
        sub={m.assistant_page_stat_sessions_sub()} />
      <Stat label={m.assistant_page_stat_cost()} value={cost.value} format={(n) => m.assistant_page_money({ value: formatBudget(n) })} bars={cost.bars}
        ready={ready} sub={m.assistant_page_stat_cost_estimate()} />
    </View>
  );
}

function Stat({ label, value, format, sub, bars, ready }: {
  label: string; value: number; format: (n: number) => string; sub: string; bars: readonly number[]; ready: boolean;
}) {
  const p = usePalette();
  const shown = useCountUp(value, ready);
  return (
    <View style={[styles.stat, { backgroundColor: p.s1, borderColor: p.line }]} accessible accessibilityLabel={`${label}: ${format(value)}, ${sub}`}>
      <Text style={[styles.statLabel, { color: p.sub }]}>{label}</Text>
      <View style={styles.statRow}>
        <View style={styles.statTexts}>
          <Text style={[styles.statValue, { color: p.ink }]} numberOfLines={1} adjustsFontSizeToFit>{ready ? format(shown) : '—'}</Text>
          <Text style={[styles.statSub, { color: p.ter }]} numberOfLines={2}>{sub}</Text>
        </View>
        <Spark bars={bars.length ? bars : [0, 0, 0, 0, 0, 0, 0]} ready={ready} />
      </View>
    </View>
  );
}

function HowCard({ place, settings, persist, save, showSave, error, notesError, setError, setSettings }: {
  place: AssistantPlace; settings: AssistantSettings; persist: Persist; save: { state: SaveState; text: string };
  showSave: (state: SaveState, text?: string) => void; error: string; notesError: string; setError: (scope: Scope, text: string) => void;
  setSettings: SetSettings;
}) {
  const p = usePalette();
  const [text, setText] = useState(settings.instructions ?? '');
  const [focus, setFocus] = useState(false);
  const dirty = useRef(false);
  const textRef = useRef(text);
  textRef.current = text;
  const serverRef = useRef(place.server);
  serverRef.current = place.server;
  // Outra máquina passou a ser a dona: o texto é o dela.
  const owner = place.server.id;
  const seen = useRef(owner);
  useEffect(() => {
    if (seen.current === owner) return;
    seen.current = owner;
    dirty.current = false;
    setText(settings.instructions ?? '');
  }, [owner, settings.instructions]);
  useEffect(() => {
    if (!dirty.current) return;
    const t = setTimeout(() => { dirty.current = false; void persist({ instructions: text }, 'how', { indicator: true }); }, DEBOUNCE_MS);
    return () => clearTimeout(t);
  }, [text, persist]);
  // Sair antes da pausa não perde o que foi escrito: grava na hora, pela mesma fila (o texto mais novo chega por último), e
  // a falha avisa por fora da página.
  useEffect(() => () => {
    if (!dirty.current) return;
    void persist({ instructions: textRef.current }, 'how', { server: serverRef.current, away: true });
  }, [persist]);
  const change = (next: string) => { dirty.current = true; setText(next); showSave('saving'); };
  const examples = EXAMPLES.map((ex) => ex()).filter((ex) => !text.includes(ex));
  const addExample = (ex: string) => { haptic.selection(); change(`${text.trim() ? `${text.trim()}\n` : ''}${ex}.`); };

  const [deleting, setDeleting] = useState<string | null>(null);
  const removeNote = async (note: AssistantNote) => {
    setDeleting(note.id); setError('notes', '');
    try {
      await deleteAssistantNote(place.server, note.id);
      setSettings((s) => (s ? { ...s, notes: s.notes.filter((n) => n.id !== note.id) } : s));
      toast.ok(m.assistant_page_note_deleted());
    } catch (e) { haptic.error(); setError('notes', errorText(e)); }
    finally { setDeleting(null); }
  };
  const indicator = save.state === 'saving' ? m.assistant_page_saving() : save.state === 'saved' ? m.assistant_page_saved()
    : save.state === 'error' ? save.text : m.assistant_page_saved_auto();
  return (
    <PageCard icon="PenLine" title={m.assistant_page_how_title()} subtitle={m.assistant_page_how_sub()}>
      <View style={[styles.focusRing, { borderColor: focus ? p.accA(0.18) : 'transparent' }]}>
        <View style={[styles.composer, { borderColor: focus ? p.acc : p.line2, backgroundColor: p.canvas }]}>
          <TextInput value={text} onChangeText={change} multiline maxLength={MAX_INSTRUCTIONS} textAlignVertical="top"
            placeholder={m.assistant_page_how_placeholder()} placeholderTextColor={p.ter} accessibilityLabel={m.assistant_page_how_label()}
            onFocus={() => setFocus(true)} onBlur={() => setFocus(false)} style={[styles.textarea, { color: p.ink }]} />
          <View style={[styles.bar, { borderTopColor: p.line }]}>
            <View style={styles.examples}>
              {examples.map((ex) => <Tap key={ex} onPress={() => addExample(ex)} label={m.assistant_page_ex_add({ text: ex })}
                style={[styles.ex, { borderColor: p.line2 }]}><Text style={[styles.exText, { color: p.sub }]}>{m.assistant_page_ex_add({ text: ex })}</Text></Tap>)}
            </View>
            <Text style={[styles.count, { color: p.ter }]}>{m.assistant_page_count({ count: text.length, max: MAX_INSTRUCTIONS })}</Text>
          </View>
        </View>
      </View>
      <View style={styles.underRow}><SavedIndicator state={save.state} text={indicator} /></View>
      {save.state === 'error' ? null : <ErrorText text={error} />}
      <Disclosure title={m.assistant_page_base_title()}>
        <View style={styles.base}>
          {BASE_RULES.map((rule, i) => <Text key={i} style={[styles.baseLine, { color: p.sub, borderLeftColor: p.line2 }]}>{rule()}</Text>)}
        </View>
      </Disclosure>
      <Disclosure title={m.assistant_page_notes_title()} initial>
        {settings.notes.length ? settings.notes.map((note) => (
          <Animated.View key={note.id} exiting={FadeOut.duration(200)} layout={LinearTransition.duration(250)} style={styles.note}>
            <Text style={[styles.noteText, { color: p.ink }]}>{note.text}</Text>
            <HoldButton label={m.assistant_page_note_hold()} a11yLabel={m.assistant_page_note_hold_label({ note: note.text })}
              disabled={deleting === note.id} onDone={() => void removeNote(note)} />
          </Animated.View>
        )) : <Text style={[styles.hint, { color: p.ter }]}>{m.assistant_page_notes_empty()}</Text>}
        <ErrorText text={notesError} />
      </Disclosure>
    </PageCard>
  );
}

function WhereCard({ found, place, settings, error, setError, onMoved }: {
  found: AssistantDiscovery; place: AssistantPlace; settings: AssistantSettings; error: string; setError: (scope: Scope, text: string) => void;
  onMoved: () => Promise<void>;
}) {
  const p = usePalette();
  const [pending, setPending] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const choose = (id: string) => {
    haptic.selection();
    setError('machine', '');
    setPending(id === place.server.id ? null : id);
  };
  const target = found.answers.find((a) => a.server.id === pending && a.status);
  const move = async () => {
    if (!target?.status) return;
    setBusy(true); setError('machine', '');
    try {
      await moveAssistant(place, settings, { server: target.server, status: target.status });
      toast.ok(m.assistant_page_moved({ machine: target.server.label }));
    } catch (e) { haptic.error(); setError('machine', errorText(e)); }
    setPending(null);
    await onMoved();
    setBusy(false);
  };
  const selected = pending ?? place.server.id;
  return (
    <PageCard icon="Monitor" title={m.assistant_page_where_title()} subtitle={m.assistant_page_where_sub()}>
      <View style={styles.machines} accessibilityRole="radiogroup" accessibilityLabel={m.assistant_settings_machine()}>
        {found.answers.map((a) => {
          const online = !!a.status;
          const host = a.status ? a.status.machine : 'error' in a ? m.assistant_page_machine_off() : m.assistant_page_machine_old();
          const here = a.server.id === place.server.id;
          const checked = a.server.id === selected;
          const apps = a.status ? a.status.integrations.filter((i) => i.status === 'connected').map((i) => i.name).slice(0, 2) : [];
          return (
            <Tap key={a.server.id} role="radio" checked={checked} disabled={!online || busy} label={a.server.label} onPress={() => choose(a.server.id)}
              style={[styles.mc, { borderColor: checked ? p.acc : p.line, backgroundColor: p.s2 }, !online && styles.off]}>
              {checked ? <View style={[StyleSheet.absoluteFill, styles.mcTint, { backgroundColor: p.accA(0.09) }]} /> : null}
              <View style={styles.mcTop}>
                <Icon name={machineIcon(a.server.label, a.status?.machine ?? '')} size={16} color={checked ? p.acc2 : p.sub} />
                <Text style={[styles.mcName, { color: p.ink }]} numberOfLines={1}>{a.server.label}</Text>
                <View style={[styles.dot, { backgroundColor: online ? p.ok : p.ter }]} />
                <View style={[styles.radio, { borderColor: checked ? p.acc : p.line2 }]}>
                  {checked ? <View style={[styles.radioIn, { backgroundColor: p.acc }]} /> : null}
                </View>
              </View>
              <Text style={[styles.host, { color: p.ter }]} numberOfLines={1}>{host}</Text>
              <View style={styles.tags}>
                {here ? <Animated.View entering={popIn}><Tag text={m.assistant_page_runs_here()} accent p={p} /></Animated.View> : null}
                {!online ? <Tag text={m.assistant_page_offline()} p={p} /> : null}
                {apps.map((name) => <Tag key={name} text={name} p={p} />)}
              </View>
            </Tap>
          );
        })}
      </View>
      <Collapse open={!!target}>
        <View style={[styles.callout, { borderColor: p.accA(0.35), backgroundColor: p.accA(0.07) }]}>
          <Text style={[styles.calloutText, { color: p.ink }]}>
            {target ? boldNames(m.assistant_page_move_question({ from: place.server.label, to: target.server.label }), [place.server.label, target.server.label]) : null}
          </Text>
          <View style={styles.calloutActs}>
            <Button kind="ghost" label={m.comum_cancelar()} disabled={busy} onPress={() => { haptic.selection(); setPending(null); }} />
            <Button kind="primary" label={m.assistant_page_move()} busy={busy} onPress={() => void move()} />
          </View>
        </View>
      </Collapse>
      <ErrorText text={error} />
    </PageCard>
  );
}

/** O texto com os nomes das máquinas em negrito, como o mock. */
function boldNames(text: string, names: readonly string[]): ReactNode[] {
  const wanted = [...new Set(names.filter(Boolean))];
  if (!wanted.length) return [text];
  const escaped = wanted.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  return text.split(new RegExp(`(${escaped.join('|')})`)).map((part, i) =>
    (wanted.includes(part) ? <Text key={i} style={styles.bold}>{part}</Text> : part));
}

function Tag({ text, accent, p }: { text: string; accent?: boolean; p: Palette }) {
  return <View style={[styles.tag, { backgroundColor: p.s3, borderColor: accent ? p.accA(0.4) : p.line }]}>
    <Text style={[styles.tagText, { color: accent ? p.acc2 : p.sub }]}>{text}</Text>
  </View>;
}

function AppsCard({ place, settings, persist, setSettings, error, marquee, onConnect, onLayout }: {
  place: AssistantPlace; settings: AssistantSettings; persist: Persist; setSettings: SetSettings; error: string; marquee: boolean;
  onConnect: () => void; onLayout: (e: LayoutChangeEvent) => void;
}) {
  const p = usePalette();
  const apps = place.status.integrations;
  const excluded = settings.excluded_integrations;
  const used = (app: AssistantIntegration) => (excluded ? !excluded.includes(app.id) : app.used !== false);
  const connected = apps.filter((a) => a.status === 'connected');
  const inUse = connected.filter(used);
  const setUse = (app: AssistantIntegration, use: boolean) => {
    const before = excluded ?? apps.filter((a) => a.used === false).map((a) => a.id);
    const next = use ? before.filter((id) => id !== app.id) : [...new Set([...before, app.id])];
    setSettings((s) => (s ? { ...s, excluded_integrations: next } : s));
    void persist({ excluded_integrations: next }, 'apps', {
      revert: () => setSettings((s) => (s ? { ...s, excluded_integrations: before } : s)),
      ok: use ? m.assistant_page_uses_on() : m.assistant_page_uses_off(),
    });
  };
  const fadeTo = p.s1.replace(/,[^,]*\)$/, ',0)');
  const listed = [...apps.filter((a) => a.status !== 'not_connected')];
  const missing = apps.filter((a) => a.status === 'not_connected');
  return (
    <PageCard icon="BookOpen" title={m.assistant_page_apps_title()} onLayout={onLayout}
      subtitle={m.assistant_page_apps_sub({ machine: place.server.label })}
      below={<View style={styles.countRow}><View style={[styles.countPill, { backgroundColor: p.s2, borderColor: p.line }]}>
        <Text style={[styles.countText, { color: p.ink }]}>{m.assistant_page_apps_count({ connected: connected.length, used: inUse.length })}</Text>
      </View></View>}>
      <Marquee running={marquee} fade={<>
        <LinearGradient pointerEvents="none" colors={[p.s1, fadeTo]} start={{ x: 0, y: 0 }} end={{ x: 1, y: 0 }} style={[styles.fade, styles.fadeLeft]} />
        <LinearGradient pointerEvents="none" colors={[fadeTo, p.s1]} start={{ x: 0, y: 0 }} end={{ x: 1, y: 0 }} style={[styles.fade, styles.fadeRight]} />
      </>}>
        {CATALOG.map((app) => <View key={app.name()} style={[styles.pill, { backgroundColor: p.s2, borderColor: p.line }]}>
          <View style={[styles.pillLogo, { backgroundColor: p.s3 }]}>
            {app.logo ? <Image source={LOGOS[app.logo]} style={styles.pillImg} contentFit="contain" accessible={false} />
              : <Text style={[styles.glyph, { color: p.ink }]}>{app.glyph}</Text>}
          </View>
          <Text style={[styles.pillText, { color: p.ink }]}>{app.name()}</Text>
        </View>)}
      </Marquee>
      <View>
        {listed.map((app, i) => <AppLine key={app.id} app={app} first={i === 0} used={used(app)} onUse={(v) => setUse(app, v)} onConnect={onConnect} p={p} />)}
        <View style={[styles.appRow, listed.length ? { borderTopWidth: 1, borderTopColor: p.line } : null]}>
          <View style={[styles.appLogo, { backgroundColor: p.s3 }]}><Text style={[styles.glyphBig, { color: p.ink }]}>{HANGAR_GLYPH}</Text></View>
          <View style={styles.appTexts}>
            <Text style={[styles.appName, { color: p.ink }]}>{HANGAR}</Text>
            <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_page_hangar_desc()}</Text>
          </View>
          <View style={styles.always}><Icon name="Check" size={13} color={p.ok} /><Text style={[styles.alwaysText, { color: p.ok }]}>{m.assistant_page_always()}</Text></View>
        </View>
        {missing.map((app) => <AppLine key={app.id} app={app} used={false} onUse={() => {}} onConnect={onConnect} p={p} />)}
      </View>
      <Tap onPress={onConnect} label={m.assistant_page_connect_other()} scale={0.98} style={[styles.addApp, { borderColor: p.line2 }]}>
        <View style={[styles.plus, { backgroundColor: p.s2 }]}><Icon name="Plus" size={18} color={p.sub} /></View>
        <View style={styles.appTexts}>
          <Text style={[styles.appName, { color: p.ink }]}>{m.assistant_page_connect_other()}</Text>
          <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_page_connect_other_sub()}</Text>
        </View>
      </Tap>
      <ErrorText text={error} />
    </PageCard>
  );
}

function AppLine({ app, first, used, onUse, onConnect, p }: {
  app: AssistantIntegration; first?: boolean; used: boolean; onUse: (v: boolean) => void; onConnect: () => void; p: Palette;
}) {
  const connected = app.status === 'connected';
  const state = !connected ? (app.status === 'auth_required' ? m.assistant_apps_login() : app.status === 'error' ? m.assistant_page_app_error()
    : app.status === 'disabled' ? m.assistant_page_app_disabled() : '')
    : used ? m.assistant_page_app_connected() : m.assistant_page_app_excluded();
  const reads = app.logo ? FEATURED[app.logo]() : '';
  // O app de destaque diz o que lê; o resto, de onde veio. Tirado daqui, os dois dizem.
  const desc = reads ? (connected && !used ? `${reads} · ${lowerFirst(state)}` : app.status === 'not_connected' || connected ? reads : `${reads} · ${lowerFirst(state)}`) : state;
  return (
    <View style={[styles.appRow, !first && { borderTopWidth: 1, borderTopColor: p.line }]}>
      <View style={[styles.appLogo, { backgroundColor: p.s3 }]}>
        {app.logo ? <Image source={LOGOS[app.logo]} style={styles.appImg} contentFit="contain" accessible={false} />
          : <Text style={[styles.glyphBig, { color: p.ink }]}>{app.name.charAt(0).toUpperCase()}</Text>}
      </View>
      <View style={styles.appTexts}>
        <Text style={[styles.appName, { color: p.ink }]} numberOfLines={1}>{app.name}</Text>
        {desc ? <Text style={[styles.appDesc, { color: p.sub }]}>{desc}</Text> : null}
      </View>
      {connected ? <>
        <Text style={[styles.usa, { color: p.ter }]}>{used ? m.assistant_page_uses() : m.assistant_page_not_uses()}</Text>
        <Toggle value={used} onChange={onUse} label={m.assistant_page_uses_label({ app: app.name })} />
      </> : <Tap onPress={onConnect} label={`${app.status === 'auth_required' ? m.assistant_apps_login() : m.assistant_apps_connect()} ${app.name}`}
          style={[styles.pillBtn, { backgroundColor: p.s2, borderColor: p.line2 }]}>
          <Text style={[styles.pillBtnText, { color: p.ink }]}>{app.status === 'auth_required' ? m.assistant_apps_login() : m.assistant_apps_connect()}</Text>
        </Tap>}
    </View>
  );
}

function CanCard() {
  const p = usePalette();
  const items = [
    { icon: 'Check' as const, title: m.assistant_page_can_ask(), body: m.assistant_page_can_ask_sub() },
    { icon: 'Diamond' as const, title: m.assistant_page_can_alone(), body: m.assistant_page_can_alone_sub() },
  ];
  return (
    <PageCard icon="Shield" title={m.assistant_page_can_title()} subtitle={m.assistant_page_can_sub()}>
      <View style={styles.perm}>
        {items.map((it) => <View key={it.title} style={[styles.pc, { backgroundColor: p.s2, borderColor: p.line }]}>
          <View style={[styles.pcIcon, { backgroundColor: p.s3 }]}><Icon name={it.icon} size={14} color={p.ink} /></View>
          <View style={styles.appTexts}>
            <Text style={[styles.pcTitle, { color: p.ink }]}>{it.title}</Text>
            <Text style={[styles.appDesc, { color: p.sub }]}>{it.body}</Text>
          </View>
        </View>)}
      </View>
    </PageCard>
  );
}

/** O que ele acompanha: os tipos de pendência, depois de quantas horas sem resposta e o que ele não lê. Servidor sem
 *  esses campos não mostra a seção: gravar um campo que ele não conhece seria recusado ou perdido. */
function WatchCard({ settings, persist, setSettings, error, setError }: {
  settings: AssistantSettings; persist: Persist; setSettings: SetSettings; error: string; setError: (scope: Scope, text: string) => void;
}) {
  const p = usePalette();
  const [draft, setDraft] = useState('');
  const save = (patch: AssistantSettingsInput) => {
    const before = pick(settings, patch);
    setSettings((s) => (s ? { ...s, ...patch } : s));
    void persist(patch, 'watch', { ok: m.assistant_page_saved(), revert: () => setSettings((s) => (s ? { ...s, ...before } : s)) });
  };
  const hours = settings.pending_after_hours ?? 4;
  const hoursText = (n: number) => (n === 1 ? m.assistant_watch_hours_one() : m.assistant_watch_hours({ n }));
  const ignored = settings.ignored;
  const full = !!ignored && ignored.length >= IGNORED_MAX;
  const add = () => {
    const value = draft.trim();
    if (!value || !ignored) return;
    setDraft(''); setError('watch', '');
    // Repetido (sem olhar maiúsculas) já está na lista: o servidor recusaria.
    if (ignored.some((x) => x.toLowerCase() === value.toLowerCase())) return;
    save({ ignored: [...ignored, value] });
  };
  const switches = [
    { key: 'watch_waiting' as const, title: m.assistant_watch_waiting(), hint: m.assistant_watch_waiting_hint() },
    { key: 'watch_promised' as const, title: m.assistant_watch_promised(), hint: m.assistant_watch_promised_hint() },
    // Servidor antigo não manda o campo e recusaria a gravação dele.
    ...(settings.watch_owed !== undefined ? [{ key: 'watch_owed' as const, title: m.assistant_watch_owed(), hint: m.assistant_watch_owed_hint() }] : []),
    { key: 'watch_hangar' as const, title: m.assistant_watch_hangar(), hint: m.assistant_watch_hangar_hint() },
  ];
  return (
    <PageCard icon="Eye" title={m.assistant_watch_title()}>
      <View>
        {switches.map((s, i) => <View key={s.key} style={[styles.appRow, i > 0 && { borderTopWidth: 1, borderTopColor: p.line }]}>
          <View style={styles.appTexts}>
            <Text style={[styles.appName, { color: p.ink }]}>{s.title}</Text>
            <Text style={[styles.appDesc, { color: p.sub }]}>{s.hint}</Text>
          </View>
          <Toggle value={settings[s.key] !== false} onChange={(v) => save({ [s.key]: v })} label={s.title} />
        </View>)}
        <View style={[styles.appRow, { borderTopWidth: 1, borderTopColor: p.line }]}>
          <View style={styles.appTexts}>
            <Text style={[styles.appName, { color: p.ink }]}>{m.assistant_watch_after()}</Text>
            <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_watch_after_hint()}</Text>
          </View>
          <MenuView title={m.assistant_watch_after()}
            actions={PENDING_AFTER_HOURS.map((n) => ({ id: String(n), title: hoursText(n), state: (n === hours ? 'on' : 'off') as 'on' | 'off' }))}
            onPressAction={({ nativeEvent }) => { const n = Number(nativeEvent.event); if (n !== hours) { haptic.selection(); save({ pending_after_hours: n }); } }}>
            {/* Sem Pressable aqui dentro: ele roubaria o toque que abre o menu nativo. */}
            {/* A margem em volta leva o toque aos 44 pt; o MenuView não repassa hitSlop. */}
            <View accessible accessibilityRole="button" accessibilityLabel={`${m.assistant_watch_after()}: ${hoursText(hours)}`} style={styles.hoursTouch}>
              <View style={[styles.pillBtn, styles.hoursPill, { backgroundColor: p.s2, borderColor: p.line2 }]}>
                <Text style={[styles.pillBtnText, { color: p.ink }]}>{hoursText(hours)}</Text>
                <Icon name="ChevronDown" size={14} color={p.sub} />
              </View>
            </View>
          </MenuView>
        </View>
        {ignored ? <View style={[styles.watchIgnore, { borderTopColor: p.line }]}>
          <View style={styles.appTexts}>
            <Text style={[styles.appName, { color: p.ink }]}>{m.assistant_watch_ignore()}</Text>
            <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_watch_ignore_hint()}</Text>
          </View>
          {ignored.length ? <View style={styles.chips}>
            {ignored.map((item) => <Animated.View key={item} entering={popIn} exiting={popOut} layout={LinearTransition.duration(180)}
              style={[styles.chip, { borderColor: p.line2, backgroundColor: p.s2 }]}>
              <Text style={[styles.chipText, { color: p.ink }]}>{item}</Text>
              <Pressable onPress={() => { haptic.selection(); save({ ignored: ignored.filter((x) => x !== item) }); }} hitSlop={10} accessibilityRole="button"
                accessibilityLabel={m.assistant_watch_ignore_remove({ name: item })} style={styles.chipX}>
                <Icon name="X" size={12} color={p.ter} />
              </Pressable>
            </Animated.View>)}
          </View> : null}
          {full ? <Text style={[styles.hint, { color: p.ter }]}>{m.assistant_watch_ignore_full({ n: IGNORED_MAX })}</Text>
            : <View style={styles.ignoreAdd}>
              <TextInput value={draft} onChangeText={setDraft} placeholder={m.assistant_watch_ignore_placeholder()} placeholderTextColor={p.ter}
                maxLength={IGNORED_ITEM_MAX} autoCapitalize="none" autoCorrect={false} returnKeyType="done" onSubmitEditing={add}
                accessibilityLabel={m.assistant_watch_ignore_placeholder()}
                style={[styles.ignoreInput, { color: p.ink, borderColor: p.line2, backgroundColor: p.canvas }]} />
              <Button label={m.assistant_watch_ignore_add()} onPress={add} disabled={!draft.trim()} />
            </View>}
        </View> : null}
      </View>
      <ErrorText text={error} />
    </PageCard>
  );
}

/** Acima disso o cartão ganha o filtro por nome. */
const CHANNEL_FILTER_FROM = 12;
type ChannelsLoad = { kind: 'loading' } | { kind: 'missing' } | { kind: 'excluded' } | { kind: 'error'; text: string }
  | { kind: 'ok'; channels: AssistantSlackChannel[]; complete: boolean; integration: string };
type Watched = NonNullable<AssistantSettings['watched_channels']>;

/** A lista que vai ao servidor: a de agora (`current`, relida) com o que esta tela marcou e desmarcou desde a última
 * resposta (`confirmed` para `wanted`). O que outro aparelho mudou no meio tempo fica. */
export const mergeChannels = (current: Watched, confirmed: Watched, wanted: Watched): Watched => {
  const has = (list: Watched, id: string) => list.some((c) => c.id === id);
  const kept = current.filter((c) => !has(confirmed, c.id) || has(wanted, c.id));
  return [...kept, ...wanted.filter((c) => !has(confirmed, c.id) && !has(kept, c.id))];
};

/** Os canais do Slack que ele lê por inteiro: a lista vem da máquina do Assistente e cada toque grava a lista toda. */
function ChannelsCard({ place, settings, setSettings, error, setError, onConnect }: {
  place: AssistantPlace; settings: AssistantSettings; setSettings: SetSettings; error: string;
  setError: (scope: Scope, text: string) => void; onConnect: () => void;
}) {
  const p = usePalette();
  const [load, setLoad] = useState<ChannelsLoad>({ kind: 'loading' });
  const [filter, setFilter] = useState('');
  const server = place.server;
  const watched = settings.watched_channels ?? [];
  const watchedRef = useRef(watched);
  watchedRef.current = watched;
  // Enquanto uma gravação dos canais está em voo: a última lista que o servidor devolveu e a da tela. Um envio por vez.
  const sync = useRef<{ confirmed: Watched; wanted: Watched } | null>(null);
  const gen = useRef(0);
  const read = useCallback(async () => {
    const mine = ++gen.current;
    setLoad({ kind: 'loading' });
    try {
      const { channels, complete, integration } = await getAssistantSlackChannels(server);
      if (mine !== gen.current) return;
      // A ordem fica a da chegada (marcados primeiro): o toque não reordena sob o dedo.
      const marked = new Set(watchedRef.current.map((c) => c.id));
      setLoad({ kind: 'ok', channels: [...channels].sort((x, y) => Number(marked.has(y.id)) - Number(marked.has(x.id))), complete: complete !== false,
        integration });
    } catch (e) {
      if (mine !== gen.current) return;
      const status = errorStatus(e);
      const code = errorCode(e);
      setLoad(status === 404 && code === 'assistant_slack_missing' ? { kind: 'missing' }
        : status === 409 && code === 'assistant_slack_excluded' ? { kind: 'excluded' } : { kind: 'error', text: errorText(e) });
    }
  }, [server]);
  // Ligar ou desligar o Slack em "Ele usa" muda a resposta: relê na troca e de novo quando a gravação volta.
  useEffect(() => { void read(); }, [read, settings.excluded_integrations]);
  // Voltando da tela de integrações (o Slack pode ter sido conectado): relê.
  const focused = useIsFocused();
  const wasFocused = useRef(focused);
  useEffect(() => {
    if (focused && !wasFocused.current) void read();
    wasFocused.current = focused;
  }, [focused, read]);
  const on = (id: string) => watched.some((c) => c.id === id);
  const show = (list: Watched) => setSettings((s) => (s ? { ...s, watched_channels: list } : s));
  // Manda a lista da tela, relendo a máquina antes: a diferença desta tela vai por cima da lista de agora. A tela mudou
  // durante o envio, manda de novo; recusado, volta à última resposta do servidor com o aviso.
  const send = async (state: { confirmed: Watched; wanted: Watched }) => {
    for (;;) {
      const wanted = state.wanted;
      try {
        const now = await getAssistant(server);
        const body = mergeChannels(now.settings.watched_channels ?? state.confirmed, state.confirmed, wanted);
        const saved = await putAssistantSettings(server, { watched_channels: body });
        state.confirmed = saved.watched_channels ?? body;
        if (state.wanted !== wanted) continue;
        sync.current = null;
        show(state.confirmed);
        toast.ok(m.assistant_page_saved());
      } catch (e) {
        sync.current = null;
        show(state.confirmed);
        haptic.error();
        setError('channels', m.assistant_page_save_failed({ error: errorText(e) }));
      }
      return;
    }
  };
  const setWatch = (channel: Watched[number], follow: boolean) => {
    // Dois toques antes do render: o segundo parte da lista do primeiro, não da que a tela ainda mostra.
    const shown = sync.current?.wanted ?? watched;
    if (follow && !shown.some((c) => c.id === channel.id) && shown.length >= WATCHED_MAX) {
      haptic.error(); setError('channels', m.assistant_channels_full({ n: WATCHED_MAX })); return;
    }
    setError('channels', '');
    const next = follow ? [...shown.filter((c) => c.id !== channel.id), channel] : shown.filter((c) => c.id !== channel.id);
    show(next);
    if (sync.current) { sync.current.wanted = next; return; }
    sync.current = { confirmed: shown, wanted: next };
    void send(sync.current);
  };
  const line = (key: string, channel: Watched[number], lock: boolean, note: string, i: number) =>
    <View key={key} style={[styles.appRow, i > 0 && { borderTopWidth: 1, borderTopColor: p.line }]}>
      <View style={styles.appTexts}>
        <View style={styles.channelName}>
          {lock ? <Icon name="Lock" size={12} color={p.sub} /> : null}
          <Text style={[styles.appName, { color: p.ink }]} numberOfLines={1}>#{channel.name}</Text>
        </View>
        {note ? <Text style={[styles.appDesc, { color: p.ter }]}>{note}</Text> : null}
      </View>
      <Toggle value={on(channel.id)} onChange={(v) => setWatch(channel, v)} label={m.assistant_channels_label({ name: channel.name })} />
    </View>;
  let body: ReactNode;
  if (load.kind === 'loading') body = <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_channels_loading()}</Text>;
  else if (load.kind === 'missing') body = <View style={styles.appRow}>
    <View style={styles.appTexts}><Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_channels_missing()}</Text></View>
    <Tap onPress={onConnect} label={m.assistant_apps_connect()} style={[styles.pillBtn, { backgroundColor: p.s2, borderColor: p.line2 }]}>
      <Text style={[styles.pillBtnText, { color: p.ink }]}>{m.assistant_apps_connect()}</Text>
    </Tap>
  </View>;
  else if (load.kind === 'excluded') body = <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_channels_excluded()}</Text>;
  else if (load.kind === 'error') body = <View style={styles.appRow}>
    <View style={styles.appTexts}><Text accessibilityRole="alert" style={[styles.appDesc, { color: p.danger }]}>{load.text}</Text></View>
    <Button label={m.assistant_retry()} onPress={() => void read()} />
  </View>;
  else {
    const query = filter.trim().toLowerCase().replace(/^#/, '');
    // O marcado que a lista não trouxe (arquivado, saiu dele, além da última página) ainda ocupa vaga: fica à vista.
    const gone = watched.filter((w) => !load.channels.some((c) => c.id === w.id));
    const listed = load.channels.filter((c) => !query || c.name.toLowerCase().includes(query));
    const rows = [
      ...gone.map((w, i) => line(`gone-${w.id}`, w, false, m.assistant_channels_not_listed(), i)),
      ...listed.map((c, i) => line(c.id, { id: c.id, name: c.name, integration: load.integration }, !!c.is_private,
        c.num_members ? m.assistant_channels_members({ n: c.num_members }) : '', gone.length + i)),
    ];
    body = <View>
      {load.complete ? null : <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_channels_partial()}</Text>}
      {load.channels.length > CHANNEL_FILTER_FROM || filter ? <TextInput value={filter} onChangeText={setFilter} placeholder={m.assistant_channels_filter()}
        placeholderTextColor={p.ter} autoCapitalize="none" autoCorrect={false} accessibilityLabel={m.assistant_channels_filter()}
        style={[styles.ignoreInput, { color: p.ink, borderColor: p.line2, backgroundColor: p.canvas }]} /> : null}
      {rows.length ? rows : <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_channels_empty()}</Text>}
    </View>;
  }
  return (
    <PageCard icon="Hash" title={m.assistant_channels_title()} subtitle={m.assistant_channels_sub()}>
      {body}
      <ErrorText text={error} />
    </PageCard>
  );
}

function WhenCard({ place, settings, persist, setSettings, error, setError, refreshStatus }: {
  place: AssistantPlace; settings: AssistantSettings; persist: Persist; setSettings: SetSettings; error: string;
  setError: (scope: Scope, text: string) => void; refreshStatus: () => Promise<unknown>;
}) {
  const p = usePalette();
  const [adding, setAdding] = useState(false);
  const [draft, setDraft] = useState('');
  const times = settings.times;
  const setTimes = (next: string[]) => {
    const before = times;
    setSettings((s) => (s ? { ...s, times: next } : s));
    void persist({ times: next }, 'when', { ok: m.assistant_page_saved(), revert: () => setSettings((s) => (s ? { ...s, times: before } : s)) })
      .then((ok) => { if (ok) void refreshStatus(); });
  };
  const addTime = () => {
    const value = draft.trim();
    if (!value) { setAdding(false); return; }
    if (!validDreamHour(value)) { haptic.error(); setError('when', m.assistant_page_time_invalid()); return; }
    setAdding(false); setDraft('');
    if (!times.includes(value)) setTimes([...times, value].sort());
  };
  const toggleDay = (day: number) => {
    const before = settings.weekdays;
    const next = before.includes(day) ? before.filter((d) => d !== day) : [...before, day].sort();
    setSettings((s) => (s ? { ...s, weekdays: next } : s));
    void persist({ weekdays: next }, 'when', { ok: m.assistant_page_saved(), revert: () => setSettings((s) => (s ? { ...s, weekdays: before } : s)) })
      .then((ok) => { if (ok) void refreshStatus(); });
  };
  const sub = times.length ? m.assistant_page_when_sub({ time: times[0], next: nextRunPhrase(place.status.next_run_at) }) : m.assistant_page_when_none();
  return (
    <PageCard icon="Clock" title={m.assistant_page_when_title()} subtitle={sub}>
      <View style={styles.chips}>
        {times.map((t, i) => <Animated.View key={t} entering={popIn} exiting={popOut} layout={LinearTransition.duration(180)}
          style={[styles.chip, { borderColor: i === 0 ? p.accA(0.55) : p.line2, backgroundColor: p.s2 }]}>
          <Text style={[styles.chipText, { color: p.ink }]}>{t}</Text>
          <Pressable onPress={() => { haptic.selection(); setTimes(times.filter((x) => x !== t)); }} hitSlop={10} accessibilityRole="button"
            accessibilityLabel={m.assistant_page_remove_time({ time: t })} style={styles.chipX}>
            <Icon name="X" size={12} color={p.ter} />
          </Pressable>
        </Animated.View>)}
        {adding ? <Animated.View entering={popIn} style={[styles.chip, styles.chipInput, { borderColor: p.acc, backgroundColor: p.s2 }]}>
          <TextInput value={draft} onChangeText={(v) => setDraft(v.replace(/[^\d:]/g, '').slice(0, 5))} autoFocus placeholder="16:00"
            placeholderTextColor={p.ter} keyboardType="numbers-and-punctuation" returnKeyType="done" onSubmitEditing={addTime} onBlur={addTime}
            accessibilityLabel={m.assistant_page_new_time()} style={[styles.timeInput, { color: p.ink }]} />
        </Animated.View>
          : <Tap onPress={() => { haptic.selection(); setError('when', ''); setAdding(true); }} label={m.assistant_page_add_time()}
            style={[styles.chip, styles.chipAdd, { borderColor: p.line2 }]}>
            <Text style={[styles.chipText, { color: p.sub }]}>{m.assistant_page_add_time()}</Text>
          </Tap>}
      </View>
      <View style={styles.days}>
        {WEEK_ORDER.map((day) => {
          const on = settings.weekdays.includes(day);
          return <View key={day} style={styles.dayCell}>
            <Tap onPress={() => toggleDay(day)} selected={on} label={weekdayName(day)}
              style={[styles.day, { borderColor: on ? p.line2 : p.line, backgroundColor: on ? p.s3 : 'transparent' }]}>
              <Text style={[styles.dayText, { color: on ? p.ink : p.sub }]}>{weekdayName(day)}</Text>
            </Tap>
          </View>;
        })}
      </View>
      <Text style={[styles.hint, { color: p.ter }]}>{daysText(settings.weekdays)}</Text>
      <Text style={[styles.hint, { color: p.ter }]}>{m.assistant_page_reply_any()}</Text>
      <ErrorText text={error} />
    </PageCard>
  );
}

function ModelCard({ owner, server, settings, persist, setSettings, error, setError }: {
  owner: string; server: Server; settings: AssistantSettings; persist: Persist; setSettings: SetSettings; error: string;
  setError: (scope: Scope, text: string) => void;
}) {
  const p = usePalette();
  // Servidor antigo não manda o teto: vale o padrão dele.
  const ceiling = settings.quota_ceiling_pct ?? 90;
  const [draft, setDraft] = useState({ owner, text: String(ceiling) });
  // Por máquina: a resposta pendente de uma não mexe no valor confirmado da outra.
  const ownerRef = useRef(owner);
  ownerRef.current = owner;
  const effortSaves = useRef<Record<string, { inFlight: number; confirmed: AssistantEffort | null | undefined }>>({});
  const enginesSaves = useRef<Record<string, { inFlight: number; confirmed: AssistantEngineSlot[] }>>({});
  // Outra dona: o campo passa ao teto dela já neste desenho, antes que um toque grave o da anterior.
  if (draft.owner !== owner) setDraft({ owner, text: String(ceiling) });
  const quota = draft.owner === owner ? draft.text : String(ceiling);
  const setQuota = (text: string) => setDraft({ owner, text });
  const current = MODELS.find((x) => x.id === settings.model);
  const choose = (id: string) => {
    if (id === settings.model) return;
    const before = settings.model;
    setSettings((s) => (s ? { ...s, model: id } : s));
    void persist({ model: id }, 'model', { ok: m.assistant_page_saved(), revert: () => setSettings((s) => (s ? { ...s, model: before } : s)) });
  };
  const chooseEffort = (value: AssistantEffort | null) => {
    const currentEffort = settings.effort ?? null;
    if (value === currentEffort) return;
    const ownerAtSave = owner;
    const at = (effortSaves.current[ownerAtSave] ??= { inFlight: 0, confirmed: settings.effort });
    if (at.inFlight === 0) at.confirmed = settings.effort;
    at.inFlight += 1;
    setSettings((s) => (s ? { ...s, effort: value } : s));
    void persist({ effort: value }, 'model', {
      ok: m.assistant_page_saved(),
      revert: () => {
        if (ownerRef.current !== ownerAtSave) return;
        setSettings((s) => (s ? { ...s, effort: at.confirmed } : s));
      },
    })
      .then((ok) => { if (ok) at.confirmed = value; })
      .finally(() => { at.inFlight -= 1; });
  };
  const commitQuota = () => {
    const value = Number(quota.trim().replace('%', ''));
    if (!Number.isInteger(value) || value < 50 || value > 100) { haptic.error(); setError('model', m.assistant_settings_quota_invalid()); return; }
    if (value === ceiling) return;
    const before = ceiling;
    setSettings((s) => (s ? { ...s, quota_ceiling_pct: value } : s));
    void persist({ quota_ceiling_pct: value }, 'model', { ok: m.assistant_page_saved(), revert: () => {
      setSettings((s) => (s ? { ...s, quota_ceiling_pct: before } : s));
      // A gravação falhou: o campo volta ao teto salvo, se a dona ainda é a mesma.
      setDraft((d) => (d.owner === owner ? { owner, text: String(before) } : d));
    } });
  };
  const saveEngines = (next: AssistantEngineSlot[]) => {
    // Sem gravação na fila, a lista da tela é a gravada; a falha volta à última que a máquina confirmou.
    const at = (enginesSaves.current[owner] ??= { inFlight: 0, confirmed: [] });
    if (at.inFlight === 0) at.confirmed = settings.engines ?? [];
    at.inFlight += 1;
    setSettings((s) => (s ? { ...s, engines: next } : s));
    void persist({ engines: next }, 'model', { ok: m.assistant_page_saved(),
      revert: () => setSettings((s) => (s ? { ...s, engines: at.confirmed } : s)) })
      .then((ok) => { if (ok) at.confirmed = next; })
      .finally(() => { at.inFlight -= 1; });
  };
  const seg = (
      <View style={[styles.seg, { backgroundColor: p.canvas, borderColor: p.line }]}>
        {MODELS.map((x) => {
          const on = x.id === settings.model;
          return <View key={x.id} style={styles.segCell}>
            <Tap onPress={() => { haptic.selection(); choose(x.id); }} selected={on} label={x.label}
              style={[styles.segBtn, on && { backgroundColor: p.s3, borderColor: p.line2 }]}>
              <Text style={[styles.segText, { color: on ? p.ink : p.sub }]}>{x.label}</Text>
            </Tap>
          </View>;
        })}
      </View>
  );
  const effortOptions: { value: AssistantEffort | null; label: string }[] = [
    { value: null, label: m.assistant_page_effort_default() },
    { value: 'low', label: m.assistant_page_effort_low() },
    { value: 'medium', label: m.assistant_page_effort_medium() },
    { value: 'high', label: m.assistant_page_effort_high() },
    { value: 'max', label: m.assistant_page_effort_max() },
  ];
  // Servidor sem a lista de motores não manda o campo: fica o cartão de modelo de antes.
  const engines = settings.engines;
  return (
    <PageCard icon="Star" title={engines ? m.assistant_engines_title() : m.assistant_page_model_title()}
      subtitle={engines ? m.assistant_engines_sub() : undefined}>
      {engines ? <EnginesSection server={server} engines={engines} save={saveEngines} claudeModel={seg} claudeModelId={settings.model} /> : seg}
      {current && (!engines || engines.length === 0) ? <Text style={[styles.hint, { color: p.ter }]}>{current.hint()}</Text> : null}
      {/* Servidor anterior a ASSISTANT_EFFORT_API não manda o campo `effort`. */}
      {settings.effort === undefined ? null : <View style={[styles.effortBlock, { borderTopColor: p.line }]}>
        <Text style={[styles.rowTitle, { color: p.ink }]}>{m.assistant_page_effort_title()}</Text>
        <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_page_effort_sub()}</Text>
        <View style={[styles.seg, styles.effortSeg, { backgroundColor: p.canvas, borderColor: p.line }]}>
          {effortOptions.map((opt) => {
            const on = (settings.effort ?? null) === opt.value;
            return <View key={opt.value ?? 'default'} style={styles.segCell}>
              <Tap onPress={() => { haptic.selection(); chooseEffort(opt.value); }} selected={on} label={opt.label}
                style={[styles.segBtn, styles.effortBtn, on && { backgroundColor: p.s3, borderColor: p.line2 }]}>
                <Text numberOfLines={1} style={[styles.segText, { color: on ? p.ink : p.sub }]}>{opt.label}</Text>
              </Tap>
            </View>;
          })}
        </View>
      </View>}
      {/* Servidor antigo ignora o campo: gravar mostraria "Salvo" sem efeito. */}
      {settings.quota_ceiling_pct === undefined ? null : <View style={styles.row}>
        <View style={styles.appTexts}>
          <Text style={[styles.rowTitle, { color: p.ink }]}>{m.assistant_page_quota()}</Text>
          <Text style={[styles.appDesc, { color: p.sub }]}>{m.assistant_page_quota_sub()}</Text>
        </View>
        <View style={[styles.money, { borderColor: p.line2, backgroundColor: p.canvas }]}>
          <TextInput value={quota} onChangeText={(v) => { setError('model', ''); setQuota(v); }} onEndEditing={commitQuota}
            keyboardType="number-pad" returnKeyType="done" accessibilityLabel={m.assistant_page_quota_label()} style={[styles.moneyInput, { color: p.ink }]} />
          <Text style={[styles.moneyUnit, { color: p.ter, borderRightWidth: 0, borderLeftWidth: 1, borderLeftColor: p.line }]}>%</Text>
        </View>
      </View>}
      <Text style={[styles.hint, { color: p.ter }]}>{engines ? m.assistant_engines_note() : m.assistant_page_account_note()}</Text>
      <ErrorText text={error} />
    </PageCard>
  );
}

function ActivityCard({ overview, place, onAll }: { overview: Overview; place: AssistantPlace; onAll: () => void }) {
  const p = usePalette();
  const names = useMemo(() => new Map(place.status.integrations.map((i) => [i.id, i.name])), [place.status.integrations]);
  const appName = (id: string) => names.get(id) ?? id;
  const seen = useRef<Set<string> | null>(null);
  const items = overview.kind === 'ok' ? overview.data.activity : [];
  // Só a rodada que chega depois da primeira leitura entra descendo.
  const fresh = (id: string) => seen.current !== null && !seen.current.has(id);
  useEffect(() => { if (overview.kind === 'ok') seen.current = new Set(overview.data.activity.map((a) => a.round)); }, [overview]);
  return (
    <PageCard icon="Activity" title={m.assistant_page_activity_title()}
      right={<Button kind="ghost" label={m.assistant_page_see_all()} onPress={onAll} />}>
      {overview.kind === 'loading' ? <ActivityIndicator />
        : overview.kind === 'old' ? <Text style={[styles.hint, { color: p.ter }]}>{m.assistant_page_activity_old()}</Text>
        : overview.kind === 'error' ? <ErrorText text={m.assistant_page_activity_error({ error: overview.text })} />
        : !items.length ? <Text style={[styles.hint, { color: p.ter }]}>{m.assistant_page_activity_empty()}</Text>
        : <View style={styles.timeline}>
          <View style={[styles.line, { backgroundColor: p.line2 }]} />
          {items.map((a) => {
            const line = activityLine(a, appName);
            return <Animated.View key={a.round} entering={fresh(a.round) ? dropIn : undefined} style={styles.act}>
              {line.hi ? <View style={[styles.actDot, styles.actHalo, { backgroundColor: p.accA(0.25) }]} /> : null}
              <View style={[styles.actDot, line.hi ? { backgroundColor: p.acc } : { backgroundColor: p.s3, borderWidth: 1.5, borderColor: p.line2 }]} />
              <Text style={[styles.actTime, { color: p.ter }]}>{activityTime(a.at)}</Text>
              <Text style={[styles.actText, { color: p.ink }]}>
                <Text style={styles.actLead}>{line.lead}</Text>{line.rest ? `${line.sep}${line.rest}` : ''}
              </Text>
            </Animated.View>;
          })}
        </View>}
    </PageCard>
  );
}

function ErrorText({ text }: { text: string }) {
  const p = usePalette();
  return text ? <Text accessibilityRole="alert" accessibilityLiveRegion="polite" style={[styles.error, { color: p.danger }]}>{text}</Text> : null;
}
const Centered = ({ children }: { children: ReactNode }) => <View style={styles.centered}>{children}</View>;
function Muted({ children }: { children: ReactNode }) {
  const p = usePalette();
  return <Text style={[styles.muted, { color: p.sub }]}>{children}</Text>;
}

const styles = StyleSheet.create((theme) => ({
  centered: { alignItems: 'center', justifyContent: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[10] },
  muted: { fontSize: theme.base.text.sm, textAlign: 'center' },
  column: { gap: theme.base.space[6] },
  error: { marginTop: theme.base.space[2], fontSize: theme.base.text.xs },
  head: { borderRadius: theme.base.radius.lg, borderWidth: 1, overflow: 'hidden', padding: theme.base.space[6], gap: theme.base.space[4] },
  headRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4] },
  mark: { width: 60, height: 60, borderRadius: theme.base.radius.lg, borderWidth: 1, alignItems: 'center', justifyContent: 'center',
    shadowOpacity: 0.45, shadowRadius: 10, shadowOffset: { width: 0, height: 6 } },
  headTexts: { flex: 1, minWidth: 0 },
  meta: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', columnGap: theme.base.space[2], marginTop: theme.base.space[1] },
  metaText: { fontSize: theme.base.text.xs },
  liveRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  liveHalo: { width: 13, height: 13, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  liveDot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  liveText: { fontWeight: theme.base.weight.medium },
  acts: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  stats: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[3] },
  stat: { flexBasis: '45%', flexGrow: 1, borderRadius: theme.base.radius.md, borderWidth: 1, padding: theme.base.space[4], gap: theme.base.space[0.5],
    shadowColor: '#000', shadowOpacity: 0.35, shadowRadius: 12, shadowOffset: { width: 0, height: 8 } },
  statLabel: { fontSize: theme.base.text.xxs },
  statRow: { flexDirection: 'row', alignItems: 'flex-end', gap: theme.base.space[2] },
  statTexts: { flex: 1, minWidth: 0 },
  statValue: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.semibold, letterSpacing: -0.4, fontVariant: ['tabular-nums'] },
  statSub: { fontSize: theme.base.text.xxs },
  focusRing: { borderWidth: 3, borderRadius: theme.base.radius.lg, margin: -3 },
  composer: { borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  textarea: { minHeight: 120, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3], fontSize: theme.base.text.sm, lineHeight: 22 },
  bar: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[2],
    borderTopWidth: 1 },
  examples: { flex: 1, flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1.5] },
  ex: { borderWidth: 1, borderStyle: 'dashed', borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1] },
  exText: { fontSize: theme.base.text.xxs },
  count: { fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  underRow: { marginTop: theme.base.space[1.5] },
  base: { gap: theme.base.space[1.5], marginTop: theme.base.space[2] },
  baseLine: { fontSize: theme.base.text.xs, borderLeftWidth: 2, paddingLeft: theme.base.space[3] },
  note: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[2] },
  noteText: { flex: 1, fontSize: theme.base.text.xs },
  hint: { marginTop: theme.base.space[2], fontSize: theme.base.text.xxs },
  machines: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  mc: { flexBasis: '45%', flexGrow: 1, borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[1.5],
    overflow: 'hidden' },
  mcTint: { borderRadius: theme.base.radius.md },
  off: { opacity: 0.45 },
  mcTop: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  mcName: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  radio: { marginLeft: 'auto', width: 15, height: 15, borderRadius: theme.base.radius.full, borderWidth: 1.5, alignItems: 'center', justifyContent: 'center' },
  radioIn: { width: 6, height: 6, borderRadius: theme.base.radius.full },
  host: { fontSize: theme.base.text.xxxs, fontFamily: theme.base.fontMono },
  tags: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1] },
  tag: { borderWidth: 1, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[1.5] },
  tagText: { fontSize: theme.base.text.xxxs },
  callout: { marginTop: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  calloutText: { fontSize: theme.base.text.xs, lineHeight: 19 },
  calloutActs: { flexDirection: 'row', justifyContent: 'flex-end', gap: theme.base.space[2] },
  bold: { fontWeight: theme.base.weight.semibold },
  countRow: { flexDirection: 'row', paddingTop: theme.base.space[3], paddingHorizontal: theme.base.space[5] },
  countPill: { borderWidth: 1, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1] },
  countText: { fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  fade: { position: 'absolute', top: 0, bottom: 0, width: 28 },
  fadeLeft: { left: 0 },
  fadeRight: { right: 0 },
  pill: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.full,
    paddingLeft: theme.base.space[2], paddingRight: theme.base.space[3], paddingVertical: theme.base.space[1.5] },
  pillLogo: { width: 22, height: 22, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  pillImg: { width: 16, height: 16 },
  pillText: { fontSize: theme.base.text.xs },
  glyph: { fontSize: theme.base.text.xxs },
  glyphBig: { fontSize: theme.base.text.base },
  appRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[3] },
  channelName: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  appLogo: { width: 40, height: 40, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  appImg: { width: 22, height: 22 },
  appTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  appName: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  appDesc: { fontSize: theme.base.text.xxs, lineHeight: 17 },
  usa: { fontSize: theme.base.text.xxs },
  always: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  alwaysText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  pillBtn: { borderWidth: 1, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3], minHeight: 32, justifyContent: 'center' },
  pillBtnText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  addApp: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], marginTop: theme.base.space[2], padding: theme.base.space[3],
    borderWidth: 1, borderStyle: 'dashed', borderRadius: theme.base.radius.md },
  plus: { width: 40, height: 40, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  perm: { gap: theme.base.space[2] },
  pc: { flexDirection: 'row', gap: theme.base.space[3], padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md },
  pcIcon: { width: 28, height: 28, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  pcTitle: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1.5] },
  chip: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.full,
    paddingLeft: theme.base.space[3], paddingRight: theme.base.space[1.5], minHeight: 32 },
  chipAdd: { borderStyle: 'dashed', paddingRight: theme.base.space[3] },
  chipInput: { paddingRight: theme.base.space[3] },
  chipText: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  chipX: { padding: theme.base.space[1] },
  timeInput: { width: 52, fontSize: theme.base.text.xs, paddingVertical: 0 },
  days: { flexDirection: 'row', gap: theme.base.space[1], marginTop: theme.base.space[3] },
  dayCell: { flex: 1 },
  day: { height: 36, borderWidth: 1, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  dayText: { fontSize: theme.base.text.xs },
  seg: { flexDirection: 'row', gap: theme.base.space[0.5], padding: theme.base.space[1], borderWidth: 1, borderRadius: theme.base.radius.sm },
  segCell: { flex: 1 },
  segBtn: { minHeight: 32, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: 'transparent' },
  segText: { fontSize: theme.base.text.xs },
  effortBlock: { borderTopWidth: 1, marginTop: theme.base.space[3], paddingTop: theme.base.space[3], gap: theme.base.space[1] },
  effortSeg: { marginTop: theme.base.space[1.5] },
  effortBtn: { paddingHorizontal: theme.base.space[1] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingVertical: theme.base.space[3], marginTop: theme.base.space[1.5] },
  hoursTouch: { paddingVertical: theme.base.space[1.5] },
  hoursPill: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  watchIgnore: { borderTopWidth: 1, paddingTop: theme.base.space[3], gap: theme.base.space[2] },
  ignoreAdd: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  ignoreInput: { flex: 1, minHeight: 40, borderWidth: 1, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3],
    fontSize: theme.base.text.sm },
  rowTitle: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  money: { flexDirection: 'row', alignItems: 'center', borderWidth: 1, borderRadius: theme.base.radius.sm, overflow: 'hidden' },
  moneyUnit: { fontSize: theme.base.text.xs, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1.5], borderRightWidth: 1 },
  moneyInput: { width: 64, fontSize: theme.base.text.sm, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1.5] },
  timeline: { paddingLeft: theme.base.space[4] },
  line: { position: 'absolute', left: 4, top: 14, bottom: 14, width: 1 },
  act: { flexDirection: 'row', gap: theme.base.space[2], paddingVertical: theme.base.space[2] },
  actDot: { position: 'absolute', left: -15, top: 14, width: 7, height: 7, borderRadius: theme.base.radius.full },
  actHalo: { left: -18, top: 11, width: 13, height: 13 },
  actTime: { width: 44, fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  actText: { flex: 1, fontSize: theme.base.text.xs, lineHeight: 19 },
  actLead: { fontWeight: theme.base.weight.medium },
}));
