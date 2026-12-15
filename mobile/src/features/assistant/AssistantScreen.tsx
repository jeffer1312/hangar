import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, FlatList, Pressable, Text, View, type NativeScrollEvent, type NativeSyntheticEvent } from 'react-native';
import Animated, { useReducedMotion, useSharedValue } from 'react-native-reanimated';
import { useIsFocused, useLocalSearchParams, useRouter } from 'expo-router';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  approveAssistantCard, discoverAssistant, getAssistant, getAssistantMessages, getAssistantRound, hideAssistantCard, listIntegrations,
  postAssistantMessage, putAssistantSettings, runAssistant,
  type AssistantCard, type AssistantStatus, type Server,
} from '@hangar/core';
import { Screen } from '../../ui/Screen';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { ComposerBox, ComposerDock, ComposerInput, ComposerViewport } from '../../chat/ComposerField';
import { Pill } from '../config/PageHeader';
import { Notice } from '../machines/parts';
import { taskWeekdays } from '../scheduledTasks/TaskRow';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { AssistantSettingsView } from './AssistantSettings';
import { AppsCard } from './AssistantApps';
import { AssistantIntro, introSeen } from './AssistantIntro';
import { AssistantMark } from './AssistantMark';
import { MessageRow, ReadingRow, enterUp, type CardHandlers, type RoundView } from './AssistantMessage';
import {
  cardLinkIds, catalogApps, errorCode, errorStatus, hhmm, readingNames, setPendingStart, useAssistantBeta, useAssistantLive,
  type AssistantMessageView, type AssistantStatusView,
} from './model';
import * as m from '@hangar/core/src/paraglide/messages';

const PAGE = 100;
// Na primeira carga só as últimas entram animadas; as de cima já estavam lá.
const FIRST_STAGGER = 8;
type Phase =
  | { kind: 'loading' }
  | { kind: 'error'; text: string }
  | { kind: 'off'; server: Server | null; status: AssistantStatusView | null }
  | { kind: 'on'; server: Server; status: AssistantStatusView };

const failText = (e: unknown) => (e instanceof Error && e.message) || m.assistant_error_generic();

async function turnOnAssistant(server: Server, status: AssistantStatus) {
  const { times, weekdays, model, budget_usd } = status.settings;
  await putAssistantSettings(server, { enabled: true, times, weekdays, model, budget_usd });
}

/** Horário da próxima rodada, calculado pela máquina dona no fuso dela. */
function nextRunText(at: string | null | undefined) {
  if (!at) return '';
  const next = new Date(at);
  if (Number.isNaN(next.getTime())) return '';
  return next.toDateString() === new Date().toDateString() ? hhmm(next) : `${taskWeekdays()[next.getDay()]} ${hhmm(next)}`;
}

/** Integrações que o Assistente lê; servidor sem a lista no status cai nas integrações ligadas. */
function useReadingNames(server: Server | null, status: AssistantStatusView | null) {
  const fromStatus = status ? readingNames(status) : null;
  const [fallback, setFallback] = useState<string[] | null>(null);
  const needs = !!server && !!status && fromStatus === null;
  useEffect(() => {
    if (!needs || !server) return;
    let alive = true;
    // Sem a lista (convidado, falha) só não cita as integrações.
    listIntegrations(server).then((list) => { if (alive) setFallback(list.filter((i) => i.enabled).map((i) => i.name)); }, () => {});
    return () => { alive = false; };
  }, [needs, server?.id]); // eslint-disable-line react-hooks/exhaustive-deps
  return fromStatus ?? fallback;
}

/** O Assistente da máquina dona: conversa, cartões, campo e configurações. `?server=` (push) tenta essa máquina primeiro. */
export function AssistantScreen() {
  const router = useRouter();
  const { server: wanted } = useLocalSearchParams<{ server?: string }>();
  const servers = useServers((s) => s.servers);
  const activeId = useServers((s) => s.activeId);
  const [phase, setPhase] = useState<Phase>({ kind: 'loading' });
  const [view, setView] = useState<'chat' | 'settings'>('chat');
  const [intro, setIntro] = useState(false);
  const serversRef = useRef(servers);
  serversRef.current = servers;
  const routerRef = useRef(router);
  routerRef.current = router;
  // O evento `assistant` chega pelo stream da lista: com esta tela aberta ele fica ligado.
  useEffect(() => useSessions.getState().retain(), []);

  const discover = useCallback(async () => {
    setPhase({ kind: 'loading' });
    // Fora do Beta (ou servidor sem o campo) a tela não abre: volta, sem abertura.
    const leave = () => {
      useAssistantBeta.setState({ beta: false });
      const nav = routerRef.current;
      if (nav.canGoBack()) nav.back(); else nav.replace('/');
    };
    const list = serversRef.current;
    const asked = list.find((s) => s.id === wanted);
    if (asked) {
      try {
        const status = await getAssistant(asked);
        if (status.enabled) { if (status.settings.beta !== true) leave(); else setPhase({ kind: 'on', server: asked, status }); return; }
      } catch { /* a descoberta abaixo pergunta a todas */ }
    }
    const found = await discoverAssistant(list);
    if (found.owner) { if (found.owner.status.settings.beta !== true) leave(); else setPhase({ kind: 'on', ...found.owner }); return; }
    if (found.unknown.length) { setPhase({ kind: 'error', text: m.assistant_error_unreachable({ machines: found.unknown.map((s) => s.label).join(', ') }) }); return; }
    // Nenhuma ligada: liga na ativa (ou na primeira própria), que vira a máquina do Assistente.
    const own = ownServers(list).filter((s) => !s.disabled);
    const target = own.find((s) => s.id === activeId) ?? own[0] ?? null;
    if (!target) { leave(); return; }
    let status: AssistantStatus;
    try { status = await getAssistant(target); }
    catch (e) { if (errorStatus(e) === 404) leave(); else setPhase({ kind: 'error', text: failText(e) }); return; }
    if (status.settings.beta !== true) { leave(); return; }
    setPhase({ kind: 'off', server: target, status });
  }, [wanted, activeId]);
  useEffect(() => { void discover(); }, [discover]);

  // A abertura aparece uma vez: ao ligar pela primeira vez, ou na primeira visita depois que ele ligou sozinho.
  const canIntro = phase.kind === 'on' || (phase.kind === 'off' && !!phase.server && !!phase.status);
  useEffect(() => { if (canIntro && !introSeen()) setIntro(true); }, [canIntro]);

  const close = () => (router.canGoBack() ? router.back() : router.replace('/'));
  const on = phase.kind === 'on' ? phase : null;
  const off = phase.kind === 'off' ? phase : null;
  const names = useReadingNames(on?.server ?? null, on?.status ?? null);
  return (
    <Screen>
      <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.fill}>
        <Header phase={phase} names={names} settings={view === 'settings'} onBack={view === 'settings' ? () => setView('chat') : close}
          onSettings={() => setView('settings')} onStatus={(status) => on && setPhase({ ...on, status })} />
        {phase.kind === 'loading' ? <Centered><ActivityIndicator /><Muted>{m.assistant_loading()}</Muted></Centered>
          : phase.kind === 'error' ? <Centered><Notice text={phase.text} error /><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void discover()} /></Centered>
          : phase.kind === 'off' ? <Off server={phase.server} status={phase.status} onDone={() => void discover()} />
          : view === 'settings' ? <AssistantSettingsView server={phase.server} status={phase.status}
            onSaved={(status) => { if (status.enabled) setPhase({ ...phase, status }); else void discover(); }} />
          : <Chat key={phase.server.id} server={phase.server} status={phase.status} names={names}
            onDisabled={() => void discover()} onStatus={(status) => setPhase({ ...phase, status })} />}
      </KeyboardAvoidingView>
      {intro && (on || (off?.server && off.status)) ? <AssistantIntro enabled={!!on}
        onTurnOn={async () => { if (off?.server && off.status) await turnOnAssistant(off.server, off.status); }}
        onClose={(turnedOn) => { setIntro(false); if (turnedOn) void discover(); }} /> : null}
    </Screen>
  );
}

function Header({ phase, names, settings, onBack, onSettings, onStatus }: {
  phase: Phase; names: string[] | null; settings: boolean; onBack: () => void; onSettings: () => void; onStatus: (status: AssistantStatus) => void;
}) {
  const { theme } = useUnistyles();
  const focused = useIsFocused();
  const on = phase.kind === 'on' ? phase : null;
  const [running, setRunning] = useState(false);
  const [error, setError] = useState('');
  const openCards = useAssistantLive((s) => (on ? s.byServer[on.server.id]?.openCards ?? 0 : 0));
  const when = nextRunText(on?.status.next_run_at);
  const line = on ? [on.status.machine, on.status.running ? m.assistant_running() : when ? m.assistant_next_round({ time: when }) : '', names?.join(', ')].filter(Boolean).join(' · ') : '';
  const run = async () => {
    if (!on || running) return;
    setRunning(true); setError('');
    try { await runAssistant(on.server); haptic.success(); onStatus({ ...on.status, running: true }); }
    catch (e) { haptic.error(); setError(failText(e)); }
    finally { setRunning(false); }
  };
  return (
    <View style={styles.header}>
      <View style={styles.headerRow}>
        <Pressable onPress={onBack} hitSlop={8} style={styles.back} accessibilityRole="button" accessibilityLabel={m.comum_voltar()}>
          <Icon name="ChevronLeft" size={26} color={theme.tokens.accent.base} />
        </Pressable>
        {!settings ? <View style={styles.avatar}>
          <AssistantMark size={26} color={theme.tokens.text.primary} running={!!on?.status.running} active={focused} pulse={openCards} />
        </View> : null}
        <View style={styles.headerTexts}>
          <Text style={styles.title} accessibilityRole="header" numberOfLines={1}>{settings ? m.assistant_settings() : m.assistant_title()}</Text>
          {line && !settings ? <Text style={styles.subtitle} numberOfLines={2}>{line}</Text> : null}
        </View>
      </View>
      {on && !settings ? <View style={styles.headerActions}>
        <Pill label={m.assistant_run_now()} icon="RotateCw" onPress={() => void run()} disabled={running || on.status.running} />
        <Pill label={m.assistant_settings()} icon="Settings" onPress={onSettings} />
      </View> : null}
      {error ? <Notice text={error} error /> : null}
    </View>
  );
}

function Off({ server, status, onDone }: { server: Server | null; status: AssistantStatus | null; onDone: () => void }) {
  const { theme } = useUnistyles();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const turnOn = async () => {
    if (!server || !status || busy) return;
    setBusy(true); setError('');
    try { await turnOnAssistant(server, status); haptic.success(); onDone(); }
    catch (e) { haptic.error(); setError(failText(e)); setBusy(false); }
  };
  return (
    <Centered>
      <AssistantMark size={36} color={theme.tokens.text.secondary} />
      <Text style={styles.offTitle}>{m.assistant_off_title()}</Text>
      <Muted>{server ? m.assistant_off_body() : m.assistant_not_supported()}</Muted>
      {server && status ? <Pill label={m.assistant_turn_on()} icon="Power" onPress={() => void turnOn()} disabled={busy} /> : null}
      {error ? <Notice text={error} error /> : null}
    </Centered>
  );
}

export function Chat({ server, status, names, onDisabled, onStatus }: {
  server: Server; status: AssistantStatusView; names: string[] | null; onDisabled: () => void; onStatus: (status: AssistantStatus) => void;
}) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [messages, setMessages] = useState<AssistantMessageView[] | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [loadError, setLoadError] = useState('');
  const [notice, setNotice] = useState('');
  const [busyCards, setBusyCards] = useState<Set<string>>(new Set());
  const [rounds, setRounds] = useState<Record<string, RoundView>>({});
  const [openRounds, setOpenRounds] = useState<Set<string>>(new Set());
  const [text, setText] = useState('');
  const [sending, setSending] = useState(false);
  const [focused, setFocused] = useState(false);
  const [unseen, setUnseen] = useState(0);
  const rms = useSharedValue(0);
  const listRef = useRef<FlatList<AssistantMessageView>>(null);
  const atEnd = useRef(true);
  const changes = useAssistantLive((s) => s.byServer[server.id]?.changes ?? 0);
  const generation = useRef(0);

  // A página mais nova; as mais velhas já carregadas ficam na frente dela.
  const load = useCallback(async () => {
    const mine = ++generation.current;
    try {
      const latest = (await getAssistantMessages(server, { limit: PAGE })).messages;
      if (mine !== generation.current) return;
      setLoadError('');
      setMessages((current) => {
        const cut = current && latest.length ? current.findIndex((x) => x.id === latest[0].id) : -1;
        if (cut < 0) { setHasMore(latest.length >= PAGE); return latest; }
        return [...current!.slice(0, cut), ...latest];
      });
    } catch (e) {
      if (mine === generation.current) setLoadError(failText(e));
    }
  }, [server]);
  useEffect(() => { void load(); }, [load, changes]);
  // A rodada que acabou muda a conversa: o "rodando" do cabeçalho acompanha.
  useEffect(() => { if (changes) getAssistant(server).then(onStatus, () => {}); }, [changes]); // eslint-disable-line react-hooks/exhaustive-deps

  // Entrada das mensagens: decidida no render em que elas chegam, para a linha já montar animada.
  const seen = useRef<Set<string> | null>(null);
  const enter = useRef(new Map<string, number>());
  const counted = useRef<AssistantMessageView[] | null>(null);
  if (messages && messages !== counted.current) {
    counted.current = messages;
    if (!seen.current) {
      seen.current = new Set(messages.map((x) => x.id));
      messages.slice(-FIRST_STAGGER).forEach((x, i) => enter.current.set(x.id, i * 60));
    } else {
      const fresh = messages.filter((x) => !seen.current!.has(x.id));
      fresh.forEach((x, i) => { seen.current!.add(x.id); enter.current.set(x.id, i * 120); });
    }
  }
  const takeEnter = (id: string) => {
    const delay = enter.current.get(id);
    enter.current.delete(id);
    return reduced || delay === undefined ? undefined : enterUp(delay);
  };

  // Mensagem nova com a conversa rolada para cima vira o "↓ N novidades".
  const lastId = useRef<string | null>(null);
  useEffect(() => {
    if (!messages?.length) return;
    const last = messages[messages.length - 1].id;
    const before = lastId.current;
    lastId.current = last;
    if (!before || before === last || atEnd.current) return;
    const at = messages.findIndex((x) => x.id === before);
    if (at >= 0) setUnseen((n) => n + messages.length - 1 - at);
  }, [messages]);
  const onScroll = (e: NativeSyntheticEvent<NativeScrollEvent>) => {
    atEnd.current = e.nativeEvent.contentOffset.y < 48;
    if (atEnd.current && unseen) setUnseen(0);
  };
  const toEnd = () => { listRef.current?.scrollToOffset({ offset: 0, animated: !reduced }); setUnseen(0); };

  const older = async () => {
    const first = messages?.[0];
    if (!first) return;
    try {
      const page = (await getAssistantMessages(server, { before: first.id, limit: PAGE })).messages;
      setHasMore(page.length >= PAGE);
      page.forEach((x) => seen.current?.add(x.id));
      setMessages((current) => [...page.filter((x) => !current?.some((y) => y.id === x.id)), ...(current ?? [])]);
    } catch (e) { setNotice(failText(e)); }
  };

  const patchCard = (card: AssistantCard) => setMessages((current) => current?.map((x) => (x.card?.id === card.id ? { ...x, card } : x)) ?? current);
  const cardAction = async (card: AssistantCard, action: (server: Server, id: string) => Promise<AssistantCard>) => {
    if (busyCards.has(card.id)) return;
    setBusyCards((s) => new Set(s).add(card.id)); setNotice('');
    try { patchCard(await action(server, card.id)); haptic.success(); }
    catch (e) {
      const code = errorCode(e);
      // Já não está aberto (outra tela agiu): vale como feito, e a conversa mostra o estado real.
      if (code === 'assistant_card_not_open') void load();
      else if (code === 'assistant_card_stale') { setNotice(m.assistant_card_stale()); void load(); }
      else { haptic.error(); setNotice(failText(e)); }
    } finally { setBusyCards((s) => { const n = new Set(s); n.delete(card.id); return n; }); }
  };
  const handlers: CardHandlers = {
    busy: busyCards,
    onHide: (c) => void cardAction(c, hideAssistantCard),
    onApprove: (c) => void cardAction(c, approveAssistantCard),
    onStart: (card) => { setPendingStart({ serverId: server.id, card }); router.push('/assistant-start' as never); },
  };
  const toggleRound = async (id: string) => {
    const opening = !openRounds.has(id);
    setOpenRounds((s) => { const n = new Set(s); if (opening) n.add(id); else n.delete(id); return n; });
    if (!opening || (rounds[id] && rounds[id] !== 'loading' && !('error' in (rounds[id] as object)))) return;
    setRounds((r) => ({ ...r, [id]: 'loading' }));
    try { const round = await getAssistantRound(server, id); setRounds((r) => ({ ...r, [id]: round })); }
    catch (e) { setRounds((r) => ({ ...r, [id]: errorStatus(e) === 404 ? 'gone' : { error: failText(e) } })); }
  };
  const send = async () => {
    const body = text.trim();
    if (!body || sending) return;
    setSending(true); setNotice('');
    try {
      const sent = await postAssistantMessage(server, body);
      setText('');
      atEnd.current = true;
      listRef.current?.scrollToOffset({ offset: 0, animated: !reduced });
      setMessages((current) => (current?.some((x) => x.id === sent.id) ? current : [...(current ?? []), sent]));
      haptic.success();
    } catch (e) {
      if (errorCode(e) === 'assistant_disabled') { onDisabled(); return; }
      haptic.error(); setNotice(failText(e));
    } finally { setSending(false); }
  };
  // Conectar abre as integrações da máquina do Assistente, que passa a ser a ativa.
  const connect = () => {
    const servers = useServers.getState();
    if (servers.activeId !== server.id) servers.setActive(server.id);
    router.push('/config/integrations' as never);
  };

  // Cartão citado por link numa mensagem não aparece de novo solto.
  const cards = useMemo(() => new Map((messages ?? []).flatMap((x) => (x.card ? [[x.card.id, x.card] as const] : []))), [messages]);
  const cited = useMemo(() => new Set((messages ?? []).flatMap((x) => (x.text ? cardLinkIds(x.text) : []))), [messages]);
  const shown = useMemo(() => (messages ?? []).filter((x) => x.kind === 'quiet' || x.text || (x.card && !cited.has(x.card.id))).reverse(), [messages, cited]);
  const apps = catalogApps(status);
  const appsCard = apps.length ? <AppsCard apps={apps} onConnect={connect} /> : null;
  const reading = status.running ? <ReadingRow names={names} /> : null;
  const canSend = !!text.trim() && !sending;

  const body = messages === null
    ? loadError ? <Centered><Notice text={loadError} error /><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load()} /></Centered>
      : <Centered><ActivityIndicator /><Muted>{m.assistant_loading()}</Muted></Centered>
    : !shown.length ? <View style={styles.emptyWrap}>
      {appsCard}
      <Centered><AssistantMark size={32} color={theme.tokens.text.secondary} running={status.running} /><Muted>{m.assistant_empty()}</Muted></Centered>
      {reading}
    </View>
    // Invertida: a conversa abre no fim e cresce para baixo, como um chat.
    : <FlatList ref={listRef} inverted data={shown} keyExtractor={(x) => x.id} contentContainerStyle={styles.feed} keyboardShouldPersistTaps="handled"
      onScroll={onScroll} scrollEventThrottle={100}
      ListHeaderComponent={reading}
      ListFooterComponent={hasMore || appsCard ? <View style={styles.top}>
        {hasMore ? <View style={styles.olderRow}><Pill label={m.assistant_older()} onPress={() => void older()} /></View> : null}
        {appsCard}
      </View> : null}
      renderItem={({ item }) => <Animated.View entering={takeEnter(item.id)}>
        <MessageRow message={item} serverId={server.id} cards={cards} cited={cited} handlers={handlers}
          round={item.round ? rounds[item.round] : undefined} roundOpen={!!item.round && openRounds.has(item.round)} onRound={toggleRound} />
      </Animated.View>} />;
  return (
    <ComposerViewport>
      {messages !== null && loadError ? <Notice text={loadError} error /> : null}
      <View style={styles.fill}>
        {body}
        {unseen ? <Pressable onPress={toEnd} accessibilityRole="button" hitSlop={8}
          style={[styles.newer, { backgroundColor: theme.tokens.text.primary }]}>
          <Icon name="ArrowDown" size={14} color={theme.tokens.bg.base} />
          <Text style={[styles.newerText, { color: theme.tokens.bg.base }]}>{unseen === 1 ? m.assistant_new_one() : m.assistant_new_many({ count: unseen })}</Text>
        </Pressable> : null}
      </View>
      {notice ? <View style={styles.noticeRow}><Notice text={notice} error /></View> : null}
      <ComposerDock style={styles.dock}>
        <ComposerBox focused={focused}
          field={<ComposerInput value={text} onChangeText={setText} placeholder={m.assistant_placeholder()} editable={!sending}
            accessibilityLabel={m.assistant_placeholder()} onFocus={() => setFocused(true)} onBlur={() => setFocused(false)}
            recording={false} rms={rms} onCancelRecording={() => {}} />}
          footer={<View style={styles.actions}>
            <Pressable onPress={() => void send()} disabled={!canSend} hitSlop={5} accessibilityRole="button" accessibilityLabel={m.assistant_send()}
              accessibilityState={{ disabled: !canSend, busy: sending }}
              style={({ pressed }) => [styles.send, { backgroundColor: canSend ? theme.tokens.text.primary : theme.tokens.border.default }, pressed && canSend && styles.pressed]}>
              {sending ? <ActivityIndicator size="small" color={theme.tokens.text.muted} />
                : <Icon name="ArrowUp" size={18} color={canSend ? theme.tokens.bg.base : theme.tokens.text.muted} />}
            </Pressable>
          </View>} />
      </ComposerDock>
    </ComposerViewport>
  );
}

const Centered = ({ children }: { children: React.ReactNode }) => <View style={styles.centered}>{children}</View>;
const Muted = ({ children }: { children: React.ReactNode }) => <Text style={styles.muted}>{children}</Text>;

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  header: { paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[2], gap: theme.base.space[2],
    borderBottomWidth: 1, borderBottomColor: theme.tokens.border.default },
  headerRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  back: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center', marginLeft: -theme.base.space[2] },
  avatar: { width: 36, height: 36, alignItems: 'center', justifyContent: 'center', marginRight: theme.base.space[1] },
  headerTexts: { flex: 1 },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  subtitle: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  headerActions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  centered: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[3], padding: theme.base.space[6] },
  emptyWrap: { flex: 1, padding: theme.base.space[3], gap: theme.base.space[3] },
  muted: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary, textAlign: 'center' },
  offTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, textAlign: 'center' },
  feed: { padding: theme.base.space[3], gap: theme.base.space[4] },
  top: { gap: theme.base.space[3] },
  olderRow: { alignItems: 'center', paddingVertical: theme.base.space[2] },
  newer: { position: 'absolute', right: theme.base.space[4], bottom: theme.base.space[3], flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1],
    minHeight: 36, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3],
    shadowColor: '#000', shadowOpacity: 0.3, shadowRadius: 10, shadowOffset: { width: 0, height: 4 }, elevation: 4 },
  newerText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  noticeRow: { paddingHorizontal: theme.base.space[3] },
  dock: { paddingBottom: theme.base.space[2] },
  actions: { flexDirection: 'row', justifyContent: 'flex-end' },
  send: { width: 34, height: 34, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  pressed: { opacity: 0.8 },
}));
