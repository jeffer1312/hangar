import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, FlatList, Pressable, Text, TextInput, View } from 'react-native';
import { useLocalSearchParams, useRouter } from 'expo-router';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  approveAssistantCard, discoverAssistant, getAssistant, getAssistantMessages, getAssistantRound, hideAssistantCard, listIntegrations,
  postAssistantMessage, putAssistantSettings, runAssistant,
  type AssistantCard, type AssistantMessage, type AssistantRound, type AssistantStatus, type Server,
} from '@hangar/core';
import { Screen } from '../../ui/Screen';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { superficie } from '../../theme/superficie';import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { Pill } from '../config/PageHeader';
import { useSettingsColors, withAlpha } from '../config/colors';
import { Notice } from '../machines/parts';
import { taskWeekdays } from '../scheduledTasks/TaskRow';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { AssistantSettingsView } from './AssistantSettings';
import { errorCode, errorStatus, hhmm, nextRound, setPendingStart, useAssistantLive } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

const PAGE = 100;
type Phase =
  | { kind: 'loading' }
  | { kind: 'error'; text: string }
  | { kind: 'off'; server: Server | null; status: AssistantStatus | null }
  | { kind: 'on'; server: Server; status: AssistantStatus };
type RoundView = AssistantRound | 'loading' | 'gone' | { error: string };

const failText = (e: unknown) => (e instanceof Error && e.message) || m.assistant_error_generic();

/** O Assistente da máquina dona: conversa, cartões, campo e configurações. `?server=` (push) tenta essa máquina primeiro. */
export function AssistantScreen() {
  const router = useRouter();
  const { server: wanted } = useLocalSearchParams<{ server?: string }>();
  const servers = useServers((s) => s.servers);
  const activeId = useServers((s) => s.activeId);
  const [phase, setPhase] = useState<Phase>({ kind: 'loading' });
  const [view, setView] = useState<'chat' | 'settings'>('chat');
  const serversRef = useRef(servers);
  serversRef.current = servers;
  // O evento `assistant` chega pelo stream da lista: com esta tela aberta ele fica ligado.
  useEffect(() => useSessions.getState().retain(), []);

  const discover = useCallback(async () => {
    setPhase({ kind: 'loading' });
    const list = serversRef.current;
    const asked = list.find((s) => s.id === wanted);
    if (asked) {
      try {
        const status = await getAssistant(asked);
        if (status.enabled) { setPhase({ kind: 'on', server: asked, status }); return; }
      } catch { /* a descoberta abaixo pergunta a todas */ }
    }
    const found = await discoverAssistant(list);
    if (found.owner) { setPhase({ kind: 'on', ...found.owner }); return; }
    if (found.unknown.length) { setPhase({ kind: 'error', text: m.assistant_error_unreachable({ machines: found.unknown.map((s) => s.label).join(', ') }) }); return; }
    // Nenhuma ligada: liga na ativa (ou na primeira própria), que vira a máquina do Assistente.
    const own = ownServers(list).filter((s) => !s.disabled);
    const target = own.find((s) => s.id === activeId) ?? own[0] ?? null;
    if (!target) { setPhase({ kind: 'off', server: null, status: null }); return; }
    try { setPhase({ kind: 'off', server: target, status: await getAssistant(target) }); }
    catch (e) { setPhase(errorStatus(e) === 404 ? { kind: 'off', server: null, status: null } : { kind: 'error', text: failText(e) }); }
  }, [wanted, activeId]);
  useEffect(() => { void discover(); }, [discover]);

  const close = () => (router.canGoBack() ? router.back() : router.replace('/'));
  const on = phase.kind === 'on' ? phase : null;
  return (
    <Screen>
      <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.fill}>
        <Header phase={phase} settings={view === 'settings'} onBack={view === 'settings' ? () => setView('chat') : close}
          onSettings={() => setView('settings')} onStatus={(status) => on && setPhase({ ...on, status })} />
        {phase.kind === 'loading' ? <Centered><ActivityIndicator /><Muted>{m.assistant_loading()}</Muted></Centered>
          : phase.kind === 'error' ? <Centered><Notice text={phase.text} error /><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void discover()} /></Centered>
          : phase.kind === 'off' ? <Off server={phase.server} status={phase.status} onDone={() => void discover()} />
          : view === 'settings' ? <AssistantSettingsView server={phase.server} status={phase.status}
            onSaved={(status) => { if (status.enabled) setPhase({ ...phase, status }); else void discover(); }} />
          : <Chat key={phase.server.id} server={phase.server} onDisabled={() => void discover()} onStatus={(status) => setPhase({ ...phase, status })} />}
      </KeyboardAvoidingView>
    </Screen>
  );
}

function Header({ phase, settings, onBack, onSettings, onStatus }: {
  phase: Phase; settings: boolean; onBack: () => void; onSettings: () => void; onStatus: (status: AssistantStatus) => void;
}) {
  const { theme } = useUnistyles();
  const on = phase.kind === 'on' ? phase : null;
  const [integrations, setIntegrations] = useState('');
  const [running, setRunning] = useState(false);
  const [error, setError] = useState('');
  const serverId = on?.server.id;
  useEffect(() => {
    if (!on) return;
    let alive = true;
    // Sem a lista (convidado, falha) o cabeçalho só não cita as integrações.
    listIntegrations(on.server).then((list) => { if (alive) setIntegrations(list.filter((i) => i.enabled).map((i) => i.name).join(', ')); }, () => {});
    return () => { alive = false; };
  }, [serverId]); // eslint-disable-line react-hooks/exhaustive-deps
  const next = on ? nextRound(on.status.settings, new Date()) : null;
  const when = next ? (next.toDateString() === new Date().toDateString() ? hhmm(next) : `${taskWeekdays()[next.getDay()]} ${hhmm(next)}`) : '';
  const line = on ? [on.status.machine, on.status.running ? m.assistant_running() : when ? m.assistant_next_round({ time: when }) : '', integrations].filter(Boolean).join(' · ') : '';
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
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const turnOn = async () => {
    if (!server || !status || busy) return;
    setBusy(true); setError('');
    const { times, weekdays, model, budget_usd } = status.settings;
    try { await putAssistantSettings(server, { enabled: true, times, weekdays, model, budget_usd }); haptic.success(); onDone(); }
    catch (e) { haptic.error(); setError(failText(e)); setBusy(false); }
  };
  return (
    <Centered>
      <Icon name="Sparkles" size={28} />
      <Text style={styles.offTitle}>{m.assistant_off_title()}</Text>
      <Muted>{server ? m.assistant_off_body() : m.assistant_not_supported()}</Muted>
      {server && status ? <Pill label={m.assistant_turn_on()} icon="Power" onPress={() => void turnOn()} disabled={busy} /> : null}
      {error ? <Notice text={error} error /> : null}
    </Centered>
  );
}

export function Chat({ server, onDisabled, onStatus }: { server: Server; onDisabled: () => void; onStatus: (status: AssistantStatus) => void }) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const [messages, setMessages] = useState<AssistantMessage[] | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [loadError, setLoadError] = useState('');
  const [notice, setNotice] = useState('');
  const [busyCards, setBusyCards] = useState<Set<string>>(new Set());
  const [rounds, setRounds] = useState<Record<string, RoundView>>({});
  const [openRounds, setOpenRounds] = useState<Set<string>>(new Set());
  const [text, setText] = useState('');
  const [sending, setSending] = useState(false);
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

  const older = async () => {
    const first = messages?.[0];
    if (!first) return;
    try {
      const page = (await getAssistantMessages(server, { before: first.id, limit: PAGE })).messages;
      setHasMore(page.length >= PAGE);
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
  const start = (card: AssistantCard) => {
    setPendingStart({ serverId: server.id, card });
    router.push('/assistant-start' as never);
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
      setMessages((current) => (current?.some((x) => x.id === sent.id) ? current : [...(current ?? []), sent]));
      haptic.success();
    } catch (e) {
      if (errorCode(e) === 'assistant_disabled') { onDisabled(); return; }
      haptic.error(); setNotice(failText(e));
    } finally { setSending(false); }
  };

  const md = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const shown = useMemo(() => (messages ? [...messages].reverse() : []), [messages]);
  const body = messages === null
    ? loadError ? <Centered><Notice text={loadError} error /><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load()} /></Centered>
      : <Centered><ActivityIndicator /><Muted>{m.assistant_loading()}</Muted></Centered>
    : !messages.length ? <Centered><Icon name="Sparkles" size={24} /><Muted>{m.assistant_empty()}</Muted></Centered>
    // Invertida: a conversa abre no fim e cresce para baixo, como um chat.
    : <FlatList inverted data={shown} keyExtractor={(x) => x.id} contentContainerStyle={styles.feed} keyboardShouldPersistTaps="handled"
      ListFooterComponent={hasMore ? <View style={styles.olderRow}><Pill label={m.assistant_older()} onPress={() => void older()} /></View> : null}
      renderItem={({ item }) => <MessageRow message={item} md={md} busy={!!item.card && busyCards.has(item.card.id)}
        round={item.round ? rounds[item.round] : undefined} roundOpen={!!item.round && openRounds.has(item.round)}
        onRound={toggleRound} onHide={(c) => void cardAction(c, hideAssistantCard)} onApprove={(c) => void cardAction(c, approveAssistantCard)} onStart={start} />} />;
  return (
    <View style={styles.fill}>
      {messages !== null && loadError ? <Notice text={loadError} error /> : null}
      <View style={styles.fill}>{body}</View>
      {notice ? <View style={styles.noticeRow}><Notice text={notice} error /></View> : null}
      <View style={styles.composer}>
        <TextInput value={text} onChangeText={setText} placeholder={m.assistant_placeholder()} placeholderTextColor={theme.tokens.text.muted}
          multiline editable={!sending} style={styles.input} accessibilityLabel={m.assistant_placeholder()} />
        <Pressable onPress={() => void send()} disabled={!text.trim() || sending} hitSlop={6} accessibilityRole="button" accessibilityLabel={m.assistant_send()}
          accessibilityState={{ disabled: !text.trim() || sending, busy: sending }} style={[styles.send, (!text.trim() || sending) && styles.dim]}>
          {sending ? <ActivityIndicator color={theme.ink.onAccent} /> : <Icon name="ArrowUp" size={18} color={theme.ink.onAccent} />}
        </Pressable>
      </View>
    </View>
  );
}

function MessageRow({ message, md, busy, round, roundOpen, onRound, onHide, onApprove, onStart }: {
  message: AssistantMessage; md: ReturnType<typeof mkMarkdownStyle>; busy: boolean; round?: RoundView; roundOpen: boolean;
  onRound: (id: string) => void; onHide: (card: AssistantCard) => void; onApprove: (card: AssistantCard) => void; onStart: (card: AssistantCard) => void;
}) {
  const time = hhmm(new Date(message.at));
  if (message.kind === 'quiet') {
    const id = message.round;
    return <View style={styles.quietWrap}>
      <Pressable onPress={id ? () => onRound(id) : undefined} disabled={!id} accessibilityRole={id ? 'button' : undefined}
        accessibilityState={id ? { expanded: roundOpen } : undefined} style={styles.quiet} hitSlop={8}>
        <Text style={styles.quietText}>{[m.assistant_quiet({ time }), id ? (roundOpen ? m.assistant_quiet_hide() : m.assistant_quiet_show()) : ''].filter(Boolean).join(' · ')}</Text>
      </Pressable>
      {roundOpen ? <RoundCalls round={round} /> : null}
    </View>;
  }
  const mine = message.kind === 'owner';
  return <View style={[styles.item, mine && styles.mine]}>
    {message.text ? <View style={[styles.bubble, mine ? styles.bubbleMine : message.kind === 'system' ? styles.bubbleSystem : null]}>
      {mine ? <Text selectable style={styles.mineText}>{message.text}</Text>
        : <EnrichedMarkdownText markdown={message.text} markdownStyle={md} flavor="github" />}
    </View> : null}
    {message.card ? <CardView card={message.card} busy={busy} onHide={onHide} onApprove={onApprove} onStart={onStart} /> : null}
    <Text style={styles.time}>{time}</Text>
  </View>;
}

function RoundCalls({ round }: { round?: RoundView }) {
  const text = !round || round === 'loading' ? m.assistant_loading()
    : round === 'gone' ? m.assistant_round_gone()
    : 'error' in round ? round.error
    : round.calls.length ? round.calls.map((c) => `${c.tool}(${JSON.stringify(c.arguments ?? {})})`).join('\n') : m.assistant_round_no_calls();
  return <Text selectable style={styles.calls}>{text}</Text>;
}

const STATE_TEXT: Partial<Record<AssistantCard['state'], () => string>> = {
  started: m.assistant_state_started, hidden: m.assistant_state_hidden, approved: m.assistant_state_approved,
  sent: m.assistant_state_sent, uncertain: m.assistant_state_uncertain,
};

export function CardView({ card, busy, onHide, onApprove, onStart }: {
  card: AssistantCard; busy: boolean; onHide: (card: AssistantCard) => void; onApprove: (card: AssistantCard) => void; onStart: (card: AssistantCard) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const status = card.state === 'failed' ? m.assistant_state_failed({ error: card.error ?? '' }) : STATE_TEXT[card.state]?.();
  const bad = card.state === 'failed' || card.state === 'uncertain';
  return <View style={[styles.card, { borderColor: c.border }]}>
    {card.type === 'task' ? <>
      <Text style={styles.tag}>{m.assistant_task_tag()}</Text>
      <Text style={styles.cardTitle}>{card.title}</Text>
      <Text selectable style={styles.cardBody}>{card.context}</Text>
      {card.cwd || card.provider ? <Text selectable style={styles.tag}>{[card.cwd, card.provider].filter(Boolean).join(' · ')}</Text> : null}
      {card.links.map((link) => <Text key={link} selectable style={[styles.tag, { color: c.accentText }]}>{link}</Text>)}
    </> : <>
      <Text style={styles.tag}>{m.assistant_action_tag({ integration: card.integration, tool: card.tool })}</Text>
      {/* O texto exato que sai, montado pelo servidor: é ele que a pessoa aprova. */}
      <Text selectable style={styles.calls}>{card.preview}</Text>
    </>}
    {card.state === 'open' ? <View style={styles.cardActions}>
      <Pill label={m.assistant_hide()} onPress={() => onHide(card)} disabled={busy} />
      <Pill label={card.type === 'task' ? m.assistant_start() : m.assistant_approve()} icon={card.type === 'task' ? 'Play' : 'Send'}
        onPress={() => (card.type === 'task' ? onStart(card) : onApprove(card))} disabled={busy} />
    </View> : status ? <Text selectable accessibilityLiveRegion="polite"
      style={[styles.tag, { color: bad ? theme.tokens.status.error : card.state === 'sent' || card.state === 'started' ? theme.tokens.status.success : c.muted }]}>{status}</Text> : null}
  </View>;
}

const Centered = ({ children }: { children: React.ReactNode }) => <View style={styles.centered}>{children}</View>;
const Muted = ({ children }: { children: React.ReactNode }) => <Text style={styles.muted}>{children}</Text>;

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  header: { paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[2], gap: theme.base.space[2],
    borderBottomWidth: 1, borderBottomColor: theme.tokens.border.default },
  headerRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  back: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center', marginLeft: -theme.base.space[2] },
  headerTexts: { flex: 1 },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  subtitle: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  headerActions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  centered: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[3], padding: theme.base.space[6] },
  muted: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary, textAlign: 'center' },
  offTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, textAlign: 'center' },
  feed: { padding: theme.base.space[3], gap: theme.base.space[2] },
  olderRow: { alignItems: 'center', paddingVertical: theme.base.space[2] },
  item: { alignItems: 'flex-start', gap: theme.base.space[1], maxWidth: '92%' },
  mine: { alignSelf: 'flex-end', alignItems: 'flex-end' },
  bubble: { borderRadius: theme.base.radius.lg, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], backgroundColor: superficie(theme) },
  bubbleMine: { backgroundColor: theme.tokens.accent.base },
  bubbleSystem: { borderWidth: 1, borderColor: theme.tokens.status.warning },
  mineText: { fontSize: theme.base.text.base, color: theme.ink.onAccent },
  time: { fontSize: theme.base.text.xxxs, color: theme.tokens.text.muted, paddingHorizontal: theme.base.space[1] },
  quietWrap: { alignItems: 'center', gap: theme.base.space[1] },
  quiet: { minHeight: 32, justifyContent: 'center', borderWidth: 1, borderStyle: 'dashed', borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3] },
  quietText: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  calls: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs, color: theme.tokens.text.primary,
    backgroundColor: withAlpha(theme.tokens.text.primary, 0.06), borderRadius: theme.base.radius.sm, padding: theme.base.space[2] },
  card: { alignSelf: 'stretch', borderWidth: 1, borderRadius: theme.base.radius.lg, padding: theme.base.space[3], gap: theme.base.space[1.5], backgroundColor: superficie(theme) },
  tag: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  cardTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  cardBody: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  cardActions: { flexDirection: 'row', justifyContent: 'flex-end', gap: theme.base.space[2], marginTop: theme.base.space[1] },
  noticeRow: { paddingHorizontal: theme.base.space[3] },
  composer: { flexDirection: 'row', alignItems: 'flex-end', gap: theme.base.space[2], margin: theme.base.space[3], padding: theme.base.space[2],
    borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.lg, backgroundColor: superficie(theme) },
  input: { flex: 1, maxHeight: 140, minHeight: 36, fontSize: theme.base.text.base, color: theme.tokens.text.primary, paddingVertical: theme.base.space[1.5] },
  send: { width: 36, height: 36, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.accent.base },
  dim: { opacity: 0.5 },
}));
