import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, FlatList, Pressable, ScrollView, Text, View, type NativeScrollEvent, type NativeSyntheticEvent } from 'react-native';
import Animated, { useReducedMotion } from 'react-native-reanimated';
import { useIsFocused, useLocalSearchParams, useNavigation, useRouter } from 'expo-router';
import { usePreventRemove } from 'expo-router/react-navigation';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  approveAssistantCard, approveTimeout, assistantActive, assistantBetaMachine, assistantSourceName, cardLinkIds, citedAssistantPendings, countOpenSuggestions,
  createSessionForServer, discoverAssistant, dismissAssistantCard, editAssistantCard, errorText, expandMentionsForLegacyServer, getAssistant,
  isAssistantCardExpired, isAssistantCardSuperseded, markAssistantSeen, openCountKind, ownUpdatableServers,
  restoreAssistantCard, restoreAssistantCardsBatch, sendAssistantCard, startAssistantCard, ASSISTANT_CARDS_INBOX_API, ASSISTANT_LOOK_API, ASSISTANT_MENTIONS_API, ASSISTANT_PENDING_INBOX_API, ASSISTANT_PERSONALITY_API,
  type AssistantDismissReason, type AssistantSessionMention, type AssistantTaskSuggestion,
  assistantTakesOpened, getClientApiForServer,
  getAssistantMessages, getAssistantPendings, getAssistantRound, hasCardLinks, hideAssistantCard, muteAssistantPending, postAssistantMessage,
  resolveAssistantPending, runAssistant, snoozeAssistantPending, uploadAssistantFile,
  type AssistantCard, type AssistantMessage, type AssistantPending, type AssistantStatus, type Server,
} from '@hangar/core';
import { Screen } from '../../ui/Screen';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { ComposerViewport } from '../../chat/ComposerField';
import { diskFileSize, sendFromDisk } from '../../net/uploadFromDisk';
import type { PickedAttachment } from '../../ui/attachmentPicker';
import { Pill } from '../config/PageHeader';
import { Notice } from '../machines/parts';
import { taskWeekdays } from '../scheduledTasks/TaskRow';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { useSettingsColors } from '../config/colors';
import { TourAnchor } from '../tour/TourAnchor';
import { AppsCard } from './AssistantApps';
import { AssistantBoard, OfflineBoard } from './AssistantBoard';
import { AssistantComposer, assistantDraftFiles, releaseAssistantDraftFiles } from './AssistantComposer';
import { VoiceOrbSlot } from '../voice/VoiceOrbSlot';
import { AssistantIntro, introSeen } from './AssistantIntro';
import { AssistantMark } from './AssistantMark';
import { MessageRow, ReadingRow, enterUp, pendingBusyKey, type CardHandlers, type PendingAction, type RoundView } from './AssistantMessage';
import {
  assistantDraft, catalogApps, counted, errorCode, errorStatus, hhmm, mergeAssistantPendings, patchAssistantDraft, readingNames, setAssistantCounts, useAssistantBeta,
  useAssistantDraft, useAssistantLive, useAssistantPendings, useAssistantSnapshot,
  forgetAssistantServers,
} from './model';
import { forgetAssistantLooks, keepAssistantLooks, keepLookApi, readAssistantLook, retryAssistantLook, useAssistantLook, useShownLook, type ShownLook } from './look';
import { messageUndos, useLookUndos } from './lookChange';
import { LookChangeNote } from './LookChangeNote';
import { LookSheet } from './LookSheet';
import { forgetPersonalities } from './personality';
import { openSession } from '../worktrees/worktreeUi';
import { useIdentities } from '../pair/identities';
import { dismissalReread, launchSuggestion, serverForMachine, sessionTarget } from './suggestion';
import { SuggestionIdentities, SuggestionIdentitiesLoading, type SuggestionHandlers } from './SuggestionCard';
import { SuggestionSheets } from './SuggestionSheet';
import type { BatchDismissResult, DismissUndo } from './OpenCardsList';
import { OpenCardsSheet } from './OpenCardsSheet';
import { decide } from './inbox';
import { InboxToasts, useWaitingBatches, type InboxHandlers } from './PendingInbox';
import { UndoToast } from './UndoToast';
import { turnOnAssistant, unreachableMachines } from './page';
import * as m from '@hangar/core/src/paraglide/messages';

const PAGE = 100;
/** Cada tentativa espera a lista desenhar mais linhas. */
const JUMP_TRIES = 20;
/** O último estado do cartão `id` numa página da conversa. */
const cardIn = (messages: AssistantMessage[], id: string) =>
  messages.map((x) => x.card).filter((c): c is AssistantCard => c?.id === id).at(-1) ?? null;
// Anexos que sobem ao mesmo tempo: muitos grandes juntos estrangulam a rede do celular.
const UPLOADS_AT_ONCE = 2;
// Na primeira carga só as últimas entram animadas; as de cima já estavam lá.
const FIRST_STAGGER = 8;
type Phase =
  | { kind: 'loading' }
  /** `unknown`: as máquinas que não responderam. */
  | { kind: 'error'; text: string; unknown: readonly Server[] }
  | { kind: 'off' | 'on'; server: Server; status: AssistantStatus };

/** O voltar: o do cabeçalho, o do Android e o gesto do iOS. */
const BACK = new Set(['GO_BACK', 'POP']);

// Só a volta das integrações relê as máquinas: a de uma sessão aberta pelo cartão não muda o Assistente.
let integrationsOpened = false;

// As configurações são da máquina ativa: a do Assistente passa a ser ela.
function openConfig(router: ReturnType<typeof useRouter>, serverId: string, route: string) {
  const servers = useServers.getState();
  if (servers.activeId !== serverId) servers.setActive(serverId);
  router.push(route as never);
}
function openIntegrations(router: ReturnType<typeof useRouter>, serverId: string) {
  integrationsOpened = true;
  openConfig(router, serverId, '/config/integrations');
}

/** Horário da próxima rodada, calculado pela máquina dona no fuso dela. */
function nextRunText(at: string | null | undefined) {
  if (!at) return '';
  const next = new Date(at);
  if (Number.isNaN(next.getTime())) return '';
  return next.toDateString() === new Date().toDateString() ? hhmm(next) : `${taskWeekdays()[next.getDay()]} ${hhmm(next)}`;
}

let watching = false;
/** Na remoção, não quando o id volta: outra máquina com o mesmo id não pode abrir com a conversa e o texto da anterior.
 *  Liga na primeira tela do Assistente, não ao importar o módulo. */
export function watchAssistantServers(): void {
  if (watching) return;
  watching = true;
  const keepLooks = () => { const { ready, servers } = useServers.getState(); if (ready) keepAssistantLooks(servers.map((server) => server.id)); };
  keepLooks();
  useServers.subscribe((state, prev) => {
    if (state.servers === prev.servers) return;
    keepLooks();
    const kept = new Set(state.servers.map((server) => server.id));
    const gone = prev.servers.filter((server) => !kept.has(server.id)).map((server) => server.id);
    if (!gone.length) return;
    releaseAssistantDraftFiles(gone);
    forgetAssistantServers(gone);
    forgetAssistantLooks(gone);
    forgetPersonalities(gone);
  });
}

/** O Assistente da máquina dona: conversa, cartões, campo e configurações. `?server=` (push) tenta essa máquina primeiro, e `?talk=1` abre na
 * conversa. */
export function AssistantScreen() {
  const router = useRouter();
  const navigation = useNavigation();
  const { server: wanted, talk } = useLocalSearchParams<{ server?: string; talk?: string }>();
  const servers = useServers((s) => s.servers);
  useEffect(() => { watchAssistantServers(); }, []);
  // A última dona vista abre na hora; a descoberta confirma em segundo plano.
  const [phase, setPhaseState] = useState<Phase>(() => {
    const last = useAssistantSnapshot.getState().place;
    const server = last && (!wanted || wanted === last.server.id) ? servers.find((s) => s.id === last.server.id) : undefined;
    return last && server ? { kind: 'on', server, status: last.status } : { kind: 'loading' };
  });
  const [intro, setIntro] = useState(false);
  // A dona achada (ou nenhuma, desligado) vai já para a última vista; carregando e erro não mudam a última.
  const setPhase = useCallback((next: Phase) => {
    setPhaseState(next);
    if (next.kind === 'on') useAssistantSnapshot.setState({ place: { server: next.server, status: next.status } });
    else if (next.kind === 'off') useAssistantSnapshot.setState({ place: null });
    // O Assistente saiu da máquina cuja aparência está guardada: a falta dela não é mais notícia.
    const { owner } = useAssistantLook.getState();
    if (owner && (next.kind === 'off' || (next.kind === 'on' && next.server.id !== owner))) useAssistantLook.setState({ owner: null });
  }, []);
  const serversRef = useRef(servers);
  serversRef.current = servers;
  const routerRef = useRef(router);
  routerRef.current = router;
  // O evento `assistant` chega pelo stream da lista: com esta tela aberta ele fica ligado.
  useEffect(() => useSessions.getState().retain(), []);
  // A volta das integrações é desta tela: saindo dela antes, a próxima não relê por engano.
  useEffect(() => () => { integrationsOpened = false; }, []);

  // Só a busca mais nova muda a tela: uma em segundo plano que volta depois de ligar não traz o desligado de volta.
  const discoverGen = useRef(0);
  const leaving = useRef(false);
  // `quiet`: a tela já mostra a conversa ou o desligado; relê sem voltar ao carregando, e máquina que não respondeu
  // não troca o que está na tela por erro.
  const discover = useCallback(async (quiet = false) => {
    const mine = ++discoverGen.current;
    const apply = (next: Phase) => { if (mine === discoverGen.current) setPhase(next); };
    if (!quiet) setPhase({ kind: 'loading' });
    // Fora do Beta (ou servidor sem o campo) a tela não abre: volta, sem abertura.
    const leave = () => {
      if (mine !== discoverGen.current) return;
      useAssistantBeta.setState({ beta: false });
      useAssistantSnapshot.setState({ place: null });
      const nav = routerRef.current;
      leaving.current = true;
      if (nav.canGoBack()) nav.back(); else nav.replace('/');
    };
    const list = serversRef.current;
    const asked = list.find((s) => s.id === wanted);
    if (asked) {
      try {
        const status = await getAssistant(asked);
        if (assistantActive(status.settings)) { useAssistantBeta.setState({ owner: asked.id }); apply({ kind: 'on', server: asked, status }); return; }
      } catch { /* a descoberta abaixo pergunta a todas */ }
    }
    const found = await discoverAssistant(list);
    useAssistantBeta.setState({ owner: found.owner?.server.id ?? null });
    if (found.owner) { apply({ kind: 'on', ...found.owner }); return; }
    // Com outra máquina respondendo, a que não respondeu não trava a tela: se ela tiver o Assistente ligado, a conferência
    // entre máquinas desliga um dos dois. Menos a que se sabe ser a dele: a tela diz que é ela que falta.
    const { owner } = useAssistantLook.getState();
    if (found.unknown.some((s) => s.id === owner) || (found.unknown.length && !found.answers.some((a) => a.status))) {
      if (!quiet) apply({ kind: 'error', text: m.assistant_error_unreachable({ machines: unreachableMachines(found) }), unknown: found.unknown });
      return;
    }
    // Nenhuma ativa: liga na ativa (ou na primeira própria), pela resposta que a descoberta já tem.
    const target = assistantBetaMachine(found, useServers.getState().activeId);
    if (target?.status.settings.beta !== true) { leave(); return; }
    apply({ kind: 'off', ...target });
  }, [wanted, setPhase]);
  // Com a dona achada a conversa fica montada: trocar a máquina ativa (o Conectar troca) não recomeça a busca.
  const phaseRef = useRef(phase);
  phaseRef.current = phase;
  useEffect(() => { void discover(phaseRef.current.kind === 'on'); }, [discover]);
  // Na volta das integrações (o Conectar) o estado relido mostra o app conectado e o Assistente que ligou sozinho.
  const focused = useIsFocused();
  const wasFocused = useRef(focused);
  useEffect(() => {
    const back = focused && !wasFocused.current;
    wasFocused.current = focused;
    if (back && integrationsOpened) {
      integrationsOpened = false;
      const kind = phaseRef.current.kind;
      void discover(kind === 'on' || kind === 'off');
    }
  }, [focused, discover]);

  // A abertura aparece uma vez: ao ligar pela primeira vez, ou na primeira visita depois que ele ligou sozinho.
  const canIntro = phase.kind === 'on' || phase.kind === 'off';
  useEffect(() => { if (canIntro && !introSeen()) setIntro(true); }, [canIntro]);

  const on = phase.kind === 'on' ? phase : null;
  const off = phase.kind === 'off' ? phase : null;
  const ownerId = on?.server.id ?? null;
  // Vincula a capacidade e a abertura da caixa à máquina dona atual: trocar de dona fecha e revalida antes de consultar.
  const [inboxServer, setInboxServer] = useState<string | null>(null);
  const closeCardsInbox = useCallback(() => setInboxServer(null), []);
  const [inboxApi, setInboxApi] = useState<{ server: string; api: number } | null>(null);
  useEffect(() => {
    setInboxApi(null);
    if (!on) return;
    const server = on.server;
    let live = true;
    void getClientApiForServer(server)
      .then((api) => {
        if (!live || typeof api !== 'number') return;
        setInboxApi({ server: server.id, api });
        keepLookApi(server.id, api);
      })
      .catch(() => { /* servidor antigo ou indisponível: mantém sem caixa */ });
    return () => { live = false; };
  }, [ownerId]);
  const inboxLevel = ownerId && inboxApi?.server === ownerId ? inboxApi.api : 0;
  const supportsInbox = inboxLevel >= ASSISTANT_CARDS_INBOX_API;
  const pendingInbox = inboxLevel >= ASSISTANT_PENDING_INBOX_API;
  const cardsInboxOpen = supportsInbox && inboxServer === ownerId;
  // A dona fora do ar, com a aparência dela guardada no aparelho.
  const lastOwner = useAssistantLook((s) => s.owner);
  const lost = phase.kind === 'error' ? phase.unknown.find((s) => s.id === lastOwner) : undefined;
  const shownLook = useShownLook(ownerId ?? lost?.id ?? null);
  const lostLook = lost && shownLook.look ? { server: lost, look: shownLook.look } : null;
  // Até a máquina dizer a versão, vale o que se sabe dela: quem já abriu as peças não vê a conversa piscar antes.
  const hasBoard = !!ownerId && (inboxApi?.server === ownerId ? inboxLevel >= ASSISTANT_LOOK_API : !!shownLook.view);
  const [talking, setTalking] = useState(talk === '1');
  const [lookOpen, setLookOpen] = useState(false);
  const closeLook = useCallback(() => setLookOpen(false), []);
  // A conversa é a mesma rota das peças: o voltar, com o gesto do iOS, leva a elas.
  const overBoard = hasBoard && talking;
  usePreventRemove(focused && overBoard, ({ data }) => {
    setTalking(false);
    if (leaving.current || !BACK.has(data.action.type)) navigation.dispatch(data.action);
  });
  const close = () => { if (overBoard) setTalking(false); else if (router.canGoBack()) router.back(); else router.replace('/'); };
  const place = on ?? off;
  const onStatus = on?.status;
  const names = useMemo(() => (onStatus ? readingNames(onStatus) : []), [onStatus]);
  return (
    <Screen>
      <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.fill}>
        <Header phase={phase} names={names} supportsInbox={supportsInbox} pendingInbox={pendingInbox} onBack={close}
          view={hasBoard ? (talking ? 'talk' : 'board') : null} onView={(next) => setTalking(next === 'talk')}
          lookOpen={lookOpen} onLook={shownLook.look ? () => setLookOpen(true) : undefined}
          onOpenCards={() => { if (supportsInbox && ownerId) setInboxServer(ownerId); }}
          onSettings={() => router.push('/config/assistant' as never)} onStatus={(status) => on && setPhase({ ...on, status })} />
        {phase.kind === 'loading' ? <Centered><ActivityIndicator /><Muted>{m.assistant_loading()}</Muted></Centered>
          : lostLook ? <OfflineBoard {...lostLook} onRetry={() => void discover()} />
          : phase.kind === 'error' ? <Centered><Notice text={phase.text} error /><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void discover()} /></Centered>
          : phase.kind === 'off' ? <Off server={phase.server} status={phase.status} onDone={() => void discover()} />
          : <Chat key={phase.server.id} server={phase.server} status={phase.status}
            focused={focused} cardsInboxOpen={cardsInboxOpen} pendingInbox={pendingInbox} onCloseCardsInbox={closeCardsInbox}
            hasBoard={hasBoard} personality={inboxLevel >= ASSISTANT_PERSONALITY_API} shownLook={shownLook} talking={talking} onTalk={() => setTalking(true)} lookOpen={lookOpen} onCloseLook={closeLook}
            onDisabled={() => void discover()} onStatus={(status) => setPhase({ ...phase, status })} />}
        {/* Com a conversa aberta ela fica acima do campo; nas peças, no lugar do personagem. */}
        {phase.kind === 'on' || lostLook ? null : <VoiceOrbSlot />}
      </KeyboardAvoidingView>
      {intro && place ? <AssistantIntro enabled={!!on} apps={place.status.integrations}
        onTurnOn={async () => { if (off) await turnOnAssistant({ server: off.server, status: off.status }); }}
        onConnect={() => openIntegrations(router, place.server.id)}
        onClose={(turnedOn) => { setIntro(false); if (turnedOn) void discover(); }} /> : null}
    </Screen>
  );
}

/** `view`: o que está na tela quando a máquina tem as peças; sem elas, só a conversa. */
function Header({ phase, names, supportsInbox, pendingInbox, view, lookOpen, onBack, onView, onLook, onOpenCards, onSettings, onStatus }: {
  view: 'board' | 'talk' | null; lookOpen: boolean; onView: (view: 'board' | 'talk') => void; onLook?: () => void;
  phase: Phase; names: readonly string[]; supportsInbox: boolean; pendingInbox: boolean; onBack: () => void; onOpenCards: () => void; onSettings: () => void; onStatus: (status: AssistantStatus) => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const focused = useIsFocused();
  const on = phase.kind === 'on' ? phase : null;
  const [running, setRunning] = useState(false);
  const [error, setError] = useState('');
  const openCards = useAssistantLive((s) => (on ? s.byServer[on.server.id]?.openCards ?? 0 : 0));
  const inbox = useAssistantLive((s) => (on && pendingInbox ? s.byServer[on.server.id]?.inbox : undefined));
  const unseenCards = useAssistantLive((s) => {
    if (!on) return 0;
    const live = s.byServer[on.server.id];
    return live ? (live.unseenCards !== undefined ? live.unseenCards : live.openCards) : 0;
  });
  // Conta pelas mensagens carregadas: o descarte some da contagem na hora, antes do evento da lista.
  const suggestions = useAssistantSnapshot((s) => {
    const list = on ? s.chats[on.server.id]?.messages : undefined;
    return list ? countOpenSuggestions(list.map((x) => (x.card?.type === 'task' ? x.card : null))) : null;
  });
  // Sem a conversa, o número do evento conta as ações também: vai com o texto de cartões abertos, não de sugestões.
  const counted = suggestions !== null ? suggestionCountText(suggestions) : openCards ? cardsCountText(openCards) : '';
  const when = nextRunText(on?.status.next_run_at);
  const facts = !on ? [] : [on.status.machine, on.status.running ? m.assistant_running() : when ? m.assistant_next_round({ time: when }) : '', names.join(', '),
    counted];
  // Nas peças as contas já estão no balão e nos títulos: a linha fica só com a máquina e a rodada.
  const line = (view === 'board' ? facts.slice(0, 2) : facts).filter(Boolean).join(' · ');
  const run = async () => {
    if (!on || running) return;
    setRunning(true); setError('');
    try { await runAssistant(on.server); haptic.success(); onStatus({ ...on.status, running: true }); }
    catch (e) { haptic.error(); setError(errorText(e)); }
    finally { setRunning(false); }
  };
  const cardsPill = (inbox ?? openCards) > 0 && supportsInbox
    ? <Pill label={inbox === undefined ? cardsCountText(openCards) : inboxCountText(inbox)} icon="Lightbulb" onPress={onOpenCards} /> : null;
  const talkPill = view ? <Pill label={view === 'board' ? m.assistant_board_talk() : m.assistant_board_back()} icon={view === 'board' ? 'MessageCircle' : 'LayoutGrid'}
    onPress={() => { haptic.selection(); onView(view === 'board' ? 'talk' : 'board'); }} /> : null;
  const runPill = <Pill label={m.assistant_run_now()} icon="RotateCw" onPress={() => void run()} disabled={running || !!on?.status.running} />;
  return (
    <View style={styles.header}>
      <View style={styles.headerRow}>
        <Pressable onPress={onBack} hitSlop={8} style={styles.back} accessibilityRole="button" accessibilityLabel={m.comum_voltar()}>
          <Icon name="ChevronLeft" size={26} color={theme.tokens.accent.base} />
        </Pressable>
        <View style={styles.avatar}>
          {/* Parada é a marca simples; trabalhando ou com item não visto esperando, o radar gira. */}
          <AssistantMark size={36} color={theme.tokens.text.primary} running={!!on?.status.running || unseenCards > 0} active={focused} pulse={unseenCards}
            breathe={false} />
        </View>
        <View style={styles.headerTexts}>
          <Text style={styles.title} accessibilityRole="header" numberOfLines={1}>{m.assistant_title()}</Text>
          {line ? <Text style={styles.subtitle} numberOfLines={view === 'board' ? 1 : 2}>{line}</Text> : null}
        </View>
        {view === 'board' ? <Pressable onPress={onSettings} accessibilityRole="button" accessibilityLabel={m.assistant_settings()} hitSlop={4}
          style={({ pressed }) => [styles.look, pressed ? { backgroundColor: c.hover } : null]}>
          <Icon name="Settings" size={20} color={c.text} />
        </Pressable> : null}
        {view === 'board' ? <TourAnchor id={focused && onLook ? 'assistant-look' : null}>
          <Pressable onPress={onLook} disabled={!onLook} accessibilityRole="button" accessibilityLabel={m.assistant_look_title()}
            accessibilityState={{ disabled: !onLook, expanded: lookOpen }} hitSlop={4}
            style={({ pressed }) => [styles.look, { backgroundColor: lookOpen ? c.accentDim : pressed ? c.hover : c.inset }]}>
            <Icon name="Palette" size={20} color={lookOpen ? c.accentText : c.text} />
          </Pressable>
        </TourAnchor> : null}
      </View>
      {on && view === 'board' ? <ScrollView horizontal showsHorizontalScrollIndicator={false} keyboardShouldPersistTaps="handled" contentContainerStyle={styles.boardActions}>
        {talkPill}{cardsPill}{runPill}
      </ScrollView> : on ? <View style={styles.headerActions}>
        {cardsPill}{talkPill}{runPill}
        <Pill label={m.assistant_settings()} icon="Settings" onPress={onSettings} />
      </View> : null}
      {error ? <Notice text={error} error /> : null}
    </View>
  );
}

const suggestionCountText = (n: number) => {
  const kind = openCountKind(n);
  return kind === 'none' ? m.assistant_suggest_count_none() : kind === 'one' ? m.assistant_suggest_count_one() : m.assistant_suggest_count_many({ n });
};
const inboxCountText = (n: number) => counted(n, m.assistant_inbox_chip_one, m.assistant_inbox_chip_many);
const cardsCountText = (n: number) => counted(n, m.assistant_open_cards_one, m.assistant_open_cards);

function Off({ server, status, onDone }: { server: Server; status: AssistantStatus; onDone: () => void }) {
  const { theme } = useUnistyles();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const turnOn = async () => {
    if (busy) return;
    setBusy(true); setError('');
    try { await turnOnAssistant({ server, status }); haptic.success(); onDone(); }
    catch (e) { haptic.error(); setError(errorText(e)); setBusy(false); }
  };
  return (
    <Centered>
      <AssistantMark size={36} color={theme.tokens.text.secondary} />
      <Text style={styles.offTitle}>{m.assistant_off_title()}</Text>
      <Muted>{m.assistant_off_body()}</Muted>
      <Pill label={m.assistant_turn_on()} icon="Power" onPress={() => void turnOn()} disabled={busy} />
      {error ? <Notice text={error} error /> : null}
    </Centered>
  );
}

/** `hasBoard`: a máquina tem a aparência, e a tela abre pelas peças; `talking` mostra a conversa no lugar delas.
 * `personality`: o Assistente segue a que se escolhe na folha Aparência. */
export function Chat({ server, status, focused, cardsInboxOpen, pendingInbox, hasBoard, personality, shownLook, talking, lookOpen, onTalk, onCloseLook, onCloseCardsInbox, onDisabled, onStatus }: {
  hasBoard: boolean; personality: boolean; shownLook: ShownLook; talking: boolean; lookOpen: boolean; onTalk: () => void; onCloseLook: () => void;
  server: Server; status: AssistantStatus; focused: boolean; cardsInboxOpen: boolean; pendingInbox: boolean; onCloseCardsInbox: () => void; onDisabled: () => void; onStatus: (status: AssistantStatus) => void;
}) {
  const router = useRouter();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  // A conversa já vista aparece na hora; a leitura de baixo traz só o que mudou.
  const messages = useAssistantSnapshot((s) => s.chats[server.id]?.messages ?? null);
  const hasMore = useAssistantSnapshot((s) => s.chats[server.id]?.hasMore ?? false);
  const setMessages = useCallback((next: AssistantMessage[] | ((current: AssistantMessage[] | null) => AssistantMessage[] | null)) => {
    useAssistantSnapshot.setState((s) => {
      const chat = s.chats[server.id];
      const current = chat?.messages ?? null;
      const value = typeof next === 'function' ? next(current) : next;
      return value && value !== current ? { chats: { ...s.chats, [server.id]: { messages: value, hasMore: chat?.hasMore ?? false } } } : s;
    });
  }, [server.id]);
  // Só depois da primeira página: sem ela a conversa ainda está carregando.
  const setHasMore = useCallback((value: boolean) => {
    useAssistantSnapshot.setState((s) => {
      const chat = s.chats[server.id];
      return chat && chat.hasMore !== value ? { chats: { ...s.chats, [server.id]: { ...chat, hasMore: value } } } : s;
    });
  }, [server.id]);
  const [loadError, setLoadError] = useState('');
  const [notice, setNotice] = useState('');
  const [busyCards, setBusyCards] = useState<Set<string>>(new Set());
  // Tarefas descartadas nesta tela: a linha fica para o cartão recolher e para o Desfazer; as que já chegam ocultas não aparecem.
  const dismissedHere = useRef(new Set<string>());
  const [rounds, setRounds] = useState<Record<string, RoundView>>({});
  const [openRounds, setOpenRounds] = useState<Set<string>>(new Set());
  // No rascunho guardado: a conversa que remonta no meio do envio não deixa mandar de novo.
  const sending = useAssistantDraft(server.id).sending;
  const [unseen, setUnseen] = useState(0);
  const listRef = useRef<FlatList<AssistantMessage>>(null);
  const atEnd = useRef(true);
  const changes = useAssistantLive((s) => s.byServer[server.id]?.changes ?? 0);
  const openCards = useAssistantLive((s) => s.byServer[server.id]?.openCards ?? 0);
  const unseenCards = useAssistantLive((s) => s.byServer[server.id]?.unseenCards);
  const running = useAssistantLive((s) => s.byServer[server.id]?.running);
  const [batchUndos, setBatchUndos] = useState<{ at: number; dismissal: string; ids: string[] }[]>([]);
  const seenUnsupported = useRef(false);
  // Ao abrir o Assistente em foco (ou voltar a ele com item novo), marca visto no servidor (limpa badge em todos os aparelhos).
  useEffect(() => {
    if (!focused || seenUnsupported.current) return;
    let active = true;
    const mark = async () => {
      const before = useAssistantLive.getState().byServer[server.id];
      const beforeOpen = before?.openCards;
      const beforeUnseen = before?.unseenCards;
      try {
        const res = await markAssistantSeen(server);
        const live = useAssistantLive.getState().byServer[server.id];
        if (active && live?.openCards === beforeOpen && live?.unseenCards === beforeUnseen) {
          setAssistantCounts(server.id, res.open_cards, res.unseen_cards);
        }
      } catch (e) {
        if (errorStatus(e) === 404) seenUnsupported.current = true;
      }
    };
    if (unseenCards === undefined || unseenCards > 0) void mark();
    return () => { active = false; };
  }, [server, focused, unseenCards, openCards, changes]);
  const liveReading = useAssistantLive((s) => s.byServer[server.id]?.reading ?? null);
  const pendingsRev = useAssistantLive((s) => s.byServer[server.id]?.pendingsRev ?? 0);
  const pendings = useAssistantPendings(server.id);
  const [stale, setStale] = useState(false);
  // Cada leitura tem o próprio contador: um "só as novas" não descarta a página inteira em voo, nem o contrário.
  const loadGen = useRef(0);
  const afterGen = useRef(0);
  // A conversa grava no rascunho guardado, que é de todas as montagens: a leitura desta que chega depois de ela sair não
  // passa por cima da que a montagem nova já leu.
  useEffect(() => () => { loadGen.current++; afterGen.current++; }, []);
  // Lidos pelos callbacks estáveis da lista sem recriá-los a cada mudança.
  const messagesRef = useRef(messages);
  messagesRef.current = messages;
  const statusRef = useRef(status);
  statusRef.current = status;
  const onStatusRef = useRef(onStatus);
  onStatusRef.current = onStatus;
  const roundsRef = useRef(rounds);
  roundsRef.current = rounds;
  const openRoundsRef = useRef(openRounds);
  openRoundsRef.current = openRounds;
  const inFlight = useRef(new Set<string>());
  // O dono escreveu: a rodada que isso acorda muda o "rodando" do cabeçalho.
  const roundAsked = useRef(false);

  // A página mais nova; as mais velhas já carregadas ficam na frente dela.
  // Devolve a página lida, ou `null` quando falhou ou outra leitura passou na frente.
  const load = useCallback(async (): Promise<AssistantMessage[] | null> => {
    const mine = ++loadGen.current;
    try {
      const page = await getAssistantMessages(server, { limit: PAGE });
      const latest = page.messages;
      if (mine !== loadGen.current) return null;
      mergeAssistantPendings(server.id, page.pendings);
      setLoadError('');
      const current = messagesRef.current;
      const cut = current && latest.length ? current.findIndex((x) => x.id === latest[0].id) : -1;
      setMessages(cut < 0 ? latest : [...current!.slice(0, cut), ...latest]);
      if (cut < 0) setHasMore(latest.length >= PAGE);
      return latest;
    } catch (e) {
      if (mine === loadGen.current) setLoadError(errorText(e));
      return null;
    }
  }, [server, setMessages, setHasMore]);
  useEffect(() => { void load(); }, [load]);

  // Só as mensagens depois da última conhecida. Volta vazia é mudança no lugar (estado de cartão) e página cheia pode ter
  // deixado buraco: nos dois casos a mais nova entra inteira.
  const loadAfter = useCallback(async () => {
    const current = messagesRef.current;
    const last = current?.[current.length - 1];
    if (!last) { await load(); return; }
    const mine = ++afterGen.current;
    try {
      const page = await getAssistantMessages(server, { after: last.id, limit: PAGE });
      const fresh = page.messages;
      if (mine !== afterGen.current) return;
      mergeAssistantPendings(server.id, page.pendings);
      setLoadError('');
      if (!fresh.length || fresh.length >= PAGE) { await load(); return; }
      setMessages((list) => [...(list ?? []), ...fresh.filter((x) => !list?.some((y) => y.id === x.id))]);
    } catch (e) {
      if (mine === afterGen.current) setLoadError(errorText(e));
    }
  }, [server, load, setMessages]);

  // Falha ao reler fica à vista: o cabeçalho pode estar mostrando uma rodada que já acabou.
  const refreshStatus = useCallback(() => getAssistant(server).then(
    (fresh) => { setStale(false); onStatusRef.current(fresh); },
    () => setStale(true)), [server]);
  // As pendências das mensagens carregadas no estado de agora; a dispensada não volta, e fica de fora.
  const pendingsRef = useRef(pendings);
  pendingsRef.current = pendings;
  // O erro que esta releitura pôs no aviso: a próxima que der certo tira só ele, não o de uma leitura da conversa.
  const pendingsError = useRef('');
  const refreshPendings = useCallback(async () => {
    const ids = [...new Set((messagesRef.current ?? []).flatMap((x) => x.pendings ?? []))]
      .filter((id) => pendingsRef.current[id]?.state !== 'dismissed');
    if (!ids.length) return;
    try {
      mergeAssistantPendings(server.id, (await getAssistantPendings(server, ids)).pendings);
      const failed = pendingsError.current;
      pendingsError.current = '';
      if (failed) setLoadError((current) => (current === failed ? '' : current));
    } catch (e) { pendingsError.current = errorText(e); setLoadError(pendingsError.current); }
  }, [server]);
  // Evento da lista: conversa nova traz só o que veio depois; a contagem de cartões mudou, algum cartão já carregado
  // mudou de estado e a página mais nova volta inteira. O status só é relido quando pode ter mudado.
  // A página lida traz as pendências das mensagens dela; as das já carregadas são relidas só quando a revisão sobe.
  const live = useRef({ changes, openCards, running, pendingsRev });
  useEffect(() => {
    const before = live.current;
    live.current = { changes, openCards, running, pendingsRev };
    if (before.pendingsRev !== pendingsRev) void refreshPendings();
    const cardsMoved = before.openCards !== openCards;
    const talked = cardsMoved || before.changes !== changes;
    // A rodada começou ou acabou sem mexer na conversa (rodada sem novidade): só o estado muda.
    const runMoved = before.running !== running && running !== undefined && running !== statusRef.current.running;
    if (!talked && !runMoved) return;
    if (talked) void (cardsMoved ? load() : loadAfter());
    const { running: wasRunning, next_run_at: next } = statusRef.current;
    const due = !!next && Date.parse(next) <= Date.now();
    if (runMoved || cardsMoved || wasRunning || due || roundAsked.current) {
      roundAsked.current = false;
      void refreshStatus();
    }
  }, [changes, openCards, running, pendingsRev, load, loadAfter, refreshStatus, refreshPendings]);

  // Entrada das mensagens: decidida no render em que elas chegam, para a linha já montar animada.
  const seen = useRef<Set<string> | null>(null);
  const enter = useRef(new Map<string, number>());
  const counted = useRef<AssistantMessage[] | null>(null);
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
  const takeEnter = useCallback((id: string) => {
    const delay = enter.current.get(id);
    enter.current.delete(id);
    return reduced || delay === undefined ? undefined : enterUp(delay);
  }, [reduced]);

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
      const read = await getAssistantMessages(server, { before: first.id, limit: PAGE });
      const page = read.messages;
      mergeAssistantPendings(server.id, read.pendings);
      setHasMore(page.length >= PAGE);
      page.forEach((x) => seen.current?.add(x.id));
      setMessages((current) => [...page.filter((x) => !current?.some((y) => y.id === x.id)), ...(current ?? [])]);
    } catch (e) { setNotice(errorText(e)); }
  };

  const markBusy = useCallback((key: string, on: boolean) => {
    if (on) inFlight.current.add(key); else inFlight.current.delete(key);
    setBusyCards(new Set(inFlight.current));
  }, []);
  const cardAction = useCallback(async (card: AssistantCard, action: (server: Server, id: string) => Promise<AssistantCard>) => {
    if (inFlight.current.has(card.id)) return;
    markBusy(card.id, true); setNotice('');
    try {
      const next = await action(server, card.id);
      setMessages((current) => current?.map((x) => (x.card?.id === next.id ? { ...x, card: next } : x)) ?? current);
      // Nada saiu e o cartão voltou a aberto.
      if (next.state === 'open' && next.error) { haptic.error(); setNotice(m.assistant_state_failed({ error: next.error })); }
      else haptic.success();
    } catch (e) {
      const code = errorCode(e);
      // Já não está aberto (outra tela agiu, venceu ou foi substituído): relê a conversa para mostrar o estado real.
      if (code === 'assistant_card_not_open') void load();
      else if (code === 'assistant_card_expired') { setNotice(m.assistant_error_card_expired()); void load(); }
      else if (code === 'assistant_card_superseded') { setNotice(m.assistant_error_card_superseded()); void load(); }
      else if (code === 'assistant_card_stale') { setNotice(m.assistant_card_stale()); void load(); }
      else { haptic.error(); setNotice(errorText(e)); }
    } finally { markBusy(card.id, false); }
  }, [server, load, setMessages, markBusy]);
  const pendingAction = useCallback(async (pending: AssistantPending, action: PendingAction) => {
    const key = pendingBusyKey(pending.id);
    if (inFlight.current.has(key)) return;
    markBusy(key, true); setNotice('');
    decide(server.id, [pending], true);
    try {
      const next = action === 'resolve' ? await resolveAssistantPending(server, pending.id)
        : action === 'mute' ? await muteAssistantPending(server, pending.id)
        : await snoozeAssistantPending(server, pending.id, action === 'week' ? 'week' : 'tomorrow');
      mergeAssistantPendings(server.id, [next]);
      haptic.success();
    } catch (e) { decide(server.id, [pending], false); haptic.error(); setNotice(m.assistant_pending_action_failed({ erro: errorText(e) })); }
    finally { markBusy(key, false); }
  }, [server, markBusy]);
  const editCard = useCallback(async (card: AssistantCard, text: string, title?: string): Promise<boolean> => {
    if (inFlight.current.has(card.id)) return false;
    markBusy(card.id, true); setNotice('');
    try {
      const next = await editAssistantCard(server, card.id, text, title);
      setMessages((current) => current?.map((x) => (x.card?.id === next.id ? { ...x, card: next } : x)) ?? current);
      haptic.success();
      return true;
    } catch (e) {
      // Já não está aberto (enviado ou oculto noutra tela): a conversa relida mostra o estado real.
      if (errorCode(e) === 'assistant_card_not_open') void load();
      haptic.error(); setNotice(m.assistant_pending_action_failed({ erro: errorText(e) }));
      return false;
    } finally { markBusy(card.id, false); }
  }, [server, load, setMessages, markBusy]);
  const servers = useServers((s) => s.servers);
  const ownServers = useMemo(() => ownUpdatableServers(servers), [servers]);
  const { identities, loading: identitiesLoading } = useIdentities(ownServers);
  // O Iniciar lê o mapa da hora; os cartões o recebem pelo contexto, sem recriar os handlers da lista.
  const identitiesRef = useRef(identities);
  identitiesRef.current = identities;
  const applyCard = useCallback((next: AssistantCard) => {
    setMessages((current) => current?.map((x) => (x.card?.id === next.id ? { ...x, card: next } : x)) ?? current);
  }, [setMessages]);
  const suggestion = useMemo<SuggestionHandlers>(() => ({
    ownerServerId: server.id,
    // A sessão nasce pelo servidor dono, que a encaminha à máquina escolhida; o nome não repete os de lá.
    onLaunch: (card, choice, created) => {
      const bornOn = serverForMachine(choice.machine, server.id, identitiesRef.current) ?? server.id;
      const taken = new Set((useSessions.getState().byServerRecord?.[bornOn] ?? []).map((s) => s.name));
      // Lida junto com a criação: o dono anterior ao `opened` recusa o start que o traz, com a sessão já aberta.
      const api = getClientApiForServer(server);
      return launchSuggestion(card, choice, {
        ownMachine: statusRef.current.machine || null, taken,
        create: (body) => createSessionForServer(server, body),
        start: async (session, opened) => startAssistantCard(server, card.id, session, assistantTakesOpened(await api) ? opened : undefined),
        startFailed: (error, session) => m.assistant_suggest_start_failed({ session, error }),
        created,
      });
    },
    onSend: async (card, session) => {
      try {
        const next = await sendAssistantCard(server, card.id, session);
        // Não entregue: o cartão volta aberto com o erro dele (servidor antigo: "failed") ou incerto, e a frase o mostra.
        if (next.state !== 'sent') { applyCard(next); return { ok: false, error: '' }; }
        return { ok: true, card: next };
      } catch (e) {
        if (errorCode(e) === 'assistant_card_not_open') void load();
        return { ok: false, error: errorText(e) };
      }
    },
    commit: applyCard,
    sourceLogo: (source) => statusRef.current.integrations.find((i) => i.id === source)?.logo ?? null,
    sourceName: (source) => assistantSourceName(source, statusRef.current.integrations),
  }), [server, applyCard, load]);
  // O descarte some na hora; o Desfazer espera o pedido dele terminar antes de pedir a volta. Descartes com o aviso à vista
  // entram no mesmo aviso, que recomeça a contar, e o Desfazer devolve todos.
  const [undo, setUndo] = useState<UndoState | null>(null);
  const dismissing = useRef(new Map<string, Promise<boolean>>());
  // O cartão relido na janela da conversa que o contém: a tarefa carregada por `older()` não está na página mais nova.
  const readCard = useCallback(async (id: string): Promise<AssistantCard | null> => {
    const list = messagesRef.current ?? [];
    const at = list.findIndex((x) => x.card?.id === id);
    const next = at >= 0 ? list[at + 1] : undefined;
    const page = await getAssistantMessages(server, next ? { before: next.id, limit: PAGE } : { limit: PAGE });
    return cardIn(page.messages, id);
  }, [server]);
  const dismiss = useCallback((card: AssistantTaskSuggestion, reason: AssistantDismissReason) => {
    setNotice('');
    dismissedHere.current.add(card.id);
    const dismissal = newDismissal();
    applyCard({ ...card, state: 'hidden', dismissed: reason, dismissal });
    setUndo((u) => ({ id: u?.id ?? Date.now(), at: Date.now(), items: [...(u?.items ?? []).filter((x) => x.card.id !== card.id), { card, reason, dismissal }] }));
    const run = dismissAssistantCard(server, card.id, reason, dismissal).then((next) => { applyCard(next); return true; }, async (e: unknown) => {
      // Sem resposta, o descarte pode ter gravado: o cartão relido diz se o escondido é este antes de devolver o aberto.
      const answered = errorStatus(e) !== undefined;
      const found = answered ? undefined : await readCard(card.id).catch(() => undefined);
      const seen = dismissalReread(found, dismissal);
      const dropUndo = () => setUndo((u) => {
        const items = u?.items.filter((x) => x.card.id !== card.id) ?? [];
        return u && items.length ? { ...u, items } : null;
      });
      // O descarte gravou: o cartão segue escondido. Sem `dismissal` (servidor antigo) a volta não se confere, e o Desfazer sai.
      if (found && seen === 'mine') {
        applyCard(found);
        if (found.dismissal === dismissal) return true;
        dropUndo();
        setNotice(m.assistant_suggest_undo_unavailable());
        return false;
      }
      if (found) applyCard(found);
      // Recusa clara: nada mudou no servidor. O cartão que já não está aberto, ou que a releitura não achou, vem da conversa.
      else if (answered && errorCode(e) !== 'assistant_card_not_open') applyCard(card);
      // O item fica no Desfazer até a conversa relida chegar: antes disso o cartão sumiria sem volta nem aviso. A conversa
      // relida também diz se o descarte gravou; só este descarte, pelo id, mantém o Desfazer.
      else {
        const latest = await load();
        const again = latest ? (cardIn(latest, card.id) ?? await readCard(card.id).catch(() => undefined)) : undefined;
        if (again && dismissalReread(again, dismissal) === 'mine' && again.dismissal === dismissal) { applyCard(again); return true; }
      }
      dropUndo();
      if (seen === 'other') return false;
      haptic.error();
      setNotice(!answered && seen === 'unknown' ? m.assistant_send_uncertain() : errorText(e));
      return false;
    });
    dismissing.current.set(card.id, run);
  }, [server, applyCard, load, readCard]);
  const restore = useCallback(async () => {
    const u = undo;
    if (!u) return;
    setUndo(null);
    // O cartão só volta acionável com a volta confirmada: antes disso um Iniciar correria contra um cartão ainda oculto.
    const failures = await Promise.all(u.items.map(async ({ card, dismissal }) => {
      if (!(await dismissing.current.get(card.id))) return null;
      try { applyCard(await restoreAssistantCard(server, card.id, dismissal)); return null; }
      catch (e) { return errorText(e); }
    }));
    const failed = failures.filter((x): x is string => x !== null);
    if (failed.length) { haptic.error(); setNotice(failed[0]); } else haptic.success();
  }, [undo, server, applyCard]);
  const openRef = useCallback((ref: string) => {
    const to = sessionTarget(ref, server.id, server.id, identitiesRef.current);
    if (to) openSession(to.serverId, to.name);
  }, [server.id]);
  const { look, view: lookView, error: lookError, undo: lookUndo, undoCharacter } = shownLook;
  const lookRev = useAssistantLive((s) => s.byServer[server.id]?.lookRev);
  useEffect(() => { if (hasBoard && focused) readAssistantLook(server); }, [hasBoard, focused, lookRev, server]);
  const offline = useSessions((s) => s.byServer.some((b) => b.server.id === server.id && b.error === 'offline'));
  const onBoard = hasBoard && !talking;
  const boardHandlers = useMemo<InboxHandlers>(() => ({ suggestion, onOpenSession: openRef, onLeave: (then) => then() }), [suggestion, openRef]);
  const waitingBatches = useWaitingBatches(server.id).length;
  // O que espera a folha sair da tela para rodar.
  const afterInbox = useRef<(() => void) | null>(null);
  const inboxHandlers = useMemo<InboxHandlers>(() => ({
    suggestion,
    onOpenSession: (ref) => { onCloseCardsInbox(); openRef(ref); },
    onLeave: (then) => { afterInbox.current = then; onCloseCardsInbox(); },
  }), [suggestion, openRef, onCloseCardsInbox]);
  const onBatchDismissed = useCallback((result: BatchDismissResult) => {
    for (const c of result.cards) applyCard(c);
    const next = { at: Date.now(), dismissal: result.dismissal, ids: result.ids };
    setBatchUndos((all) => (pendingInbox ? [...all, next] : [next]));
    if (result.partialError) setNotice(result.partialError);
    // Fecha a folha para deixar o UndoToast acessível imediatamente na conversa. A "Esperando você" mostra o dela e fica
    // aberta: há mais a decidir nela.
    if (!pendingInbox) onCloseCardsInbox();
  }, [applyCard, onCloseCardsInbox, pendingInbox]);
  const dismissUndos = useMemo(() => batchUndos.map((current): DismissUndo => {
    const drop = () => setBatchUndos((all) => all.filter((x) => x.dismissal !== current.dismissal));
    return {
      dismissal: current.dismissal, at: current.at, onDone: drop,
      text: current.ids.length === 1 ? m.assistant_cards_inbox_ignored_one() : m.assistant_cards_inbox_ignored_many({ count: current.ids.length }),
      onUndo: async () => {
        drop();
        const restoredIds = new Set<string>();
        try {
          const res = await restoreAssistantCardsBatch(server, current.ids, current.dismissal, {
            onChunk: (chunk) => {
              setAssistantCounts(server.id, chunk.open_cards, chunk.unseen_cards);
              for (const c of chunk.cards) {
                restoredIds.add(c.id);
                applyCard(c);
              }
            },
          });
          setAssistantCounts(server.id, res.open_cards, res.unseen_cards);
          for (const c of res.cards) applyCard(c);
          haptic.success();
          return null;
        } catch (e) {
          haptic.error();
          const problem = errorText(e);
          setNotice(problem);
          const remaining = current.ids.filter((id) => !restoredIds.has(id));
          if (remaining.length > 0) setBatchUndos((all) => [...all, { at: Date.now(), dismissal: current.dismissal, ids: remaining }]);
          return problem;
        }
      },
    };
  }), [batchUndos, server, applyCard]);
  const handlers = useMemo<CardHandlers>(() => ({
    busy: busyCards,
    onHide: (c) => void cardAction(c, hideAssistantCard),
    onApprove: (c) => void cardAction(c, (s, id) => approveAssistantCard(s, id, undefined, c.type === 'action' ? approveTimeout(c.tool) : undefined)),
    suggestion,
    // "servidor::nome" é de outra máquina; o nome sozinho, da dona desta conversa.
    onOpenSession: (card) => { if (card.session) openRef(card.session); },
    onOpenRef: openRef,
    pending: {
      onAction: (p, action) => void pendingAction(p, action),
      onEditCard: editCard,
      onOpenSession: openRef,
      sourceName: (source) => assistantSourceName(source, statusRef.current.integrations),
    },
  }), [busyCards, cardAction, pendingAction, editCard, openRef, suggestion]);
  const toggleRound = useCallback(async (id: string) => {
    const opening = !openRoundsRef.current.has(id);
    setOpenRounds((s) => { const n = new Set(s); if (opening) n.add(id); else n.delete(id); return n; });
    // Só busca o que ainda não tem, ou o que falhou; a rodada apagada fica como está.
    const known = roundsRef.current[id];
    if (!opening || (known !== undefined && !(typeof known === 'object' && 'error' in known))) return;
    setRounds((r) => ({ ...r, [id]: 'loading' }));
    try { const round = await getAssistantRound(server, id); setRounds((r) => ({ ...r, [id]: round })); }
    catch (e) { setRounds((r) => ({ ...r, [id]: errorStatus(e) === 404 ? 'gone' : { error: errorText(e) } })); }
  }, [server]);
  const send = async (body: string, files: readonly PickedAttachment[], mentions: readonly AssistantSessionMention[] = []): Promise<boolean> => {
    if ((!body && !files.length) || assistantDraft(server.id).sending) return false;
    patchAssistantDraft(server.id, { sending: true }); setNotice('');
    // Nome publicado de cada anexo já subido: tentar de novo depois de uma falha não sobe o mesmo arquivo outra vez.
    const uploaded = assistantDraftFiles(server.id).published;
    const forget = () => { for (const f of files) uploaded.delete(f.uri); };
    const known = new Set((messagesRef.current ?? []).map((x) => x.id));
    const delivered = () => {
      forget();
      atEnd.current = true;
      listRef.current?.scrollToOffset({ offset: 0, animated: !reduced });
      roundAsked.current = true;
      haptic.success();
    };
    let names: string[] | null = null;
    let wireBody = body;
    let wireMentions: readonly AssistantSessionMention[] = [];
    const sameMentions = (
      a: readonly AssistantSessionMention[] | undefined,
      b: readonly AssistantSessionMention[],
    ) => {
      const left = a ?? [];
      return left.length === b.length && left.every((item, i) => item.token === b[i].token && item.target === b[i].target);
    };
    try {
      // A mensagem cita os anexos na ordem da escolha.
      names = await mapLimited(files, UPLOADS_AT_ONCE, async (f) => {
        const known = uploaded.get(f.uri);
        if (known) return known;
        const size = f.size ?? await diskFileSize(f.uri);
        const name = (await uploadAssistantFile(server, { name: f.name, type: f.mime, size }, undefined, sendFromDisk(f.uri))).file;
        uploaded.set(f.uri, name);
        return name;
      });
      const apiLevel = mentions.length ? await getClientApiForServer(server).catch(() => null) : null;
      const supportsMentions = typeof apiLevel === 'number' && apiLevel >= ASSISTANT_MENTIONS_API;
      wireBody = supportsMentions || !mentions.length ? body : expandMentionsForLegacyServer(body, mentions);
      wireMentions = supportsMentions ? mentions : [];
      const sent = await postAssistantMessage(server, wireBody, names, wireMentions);
      setMessages((current) => (current?.some((x) => x.id === sent.id) ? current : [...(current ?? []), sent]));
      delivered();
      return true;
    } catch (e) {
      if (errorCode(e) === 'assistant_disabled') { onDisabled(); return false; }
      const code = errorStatus(e);
      // Recusada pela máquina (o cofre perdeu o anexo, `assistant_attachment_unknown`): o nome guardado não serve mais,
      // e tentar de novo sobe outra vez.
      if (names && typeof code === 'number' && code >= 400 && code < 500) forget();
      // Sem resposta (queda, prazo) ao enviar pode ter chegado: a conversa relida diz; o texto só fica no campo se não saiu.
      // Falha ao subir anexo nunca chegou: a mensagem nem saiu.
      if (names && typeof code !== 'number') {
        const latest = await load();
        if (latest?.some((x) => x.kind === 'owner' && x.text === wireBody && sameFiles(x.attachments, names!) && sameMentions(x.mentions, wireMentions) && !known.has(x.id))) { delivered(); return true; }
        haptic.error(); setNotice(m.assistant_send_uncertain()); return false;
      }
      haptic.error(); setNotice(errorText(e)); return false;
    } finally { patchAssistantDraft(server.id, { sending: false }); }
  };
  const connect = () => openIntegrations(router, server.id);

  // Cartão citado por link numa mensagem não aparece de novo solto.
  const cards = useMemo(() => new Map((messages ?? []).flatMap((x) => (x.card ? [[x.card.id, x.card] as const] : []))), [messages]);
  const cited = useMemo(() => new Set((messages ?? []).flatMap((x) => (x.text ? cardLinkIds(x.text) : []))), [messages]);
  // Por mensagem, as pendências dela e os cartões delas; a entrada que não mudou fica a mesma.
  const pendingRowsRef = useRef<PendingRows>(new Map());
  const pendingRows = useMemo(() => {
    const next = buildPendingRows(messages ?? [], pendings, cards, pendingRowsRef.current);
    pendingRowsRef.current = next;
    return next;
  }, [messages, pendings, cards]);
  // Os cartões de uma pendência aparecem no cartão dela, não soltos.
  const pendingCards = useMemo(() => new Set([...pendingRows.values()].flatMap((r) => [...r.cards.keys()])), [pendingRows]);
  const shown = useMemo(() => (messages ?? []).filter((x) => x.kind === 'quiet' || x.text || x.attachments?.length || x.pendings?.length
    || x.filtered?.length || (x.card && !cited.has(x.card.id) && !pendingCards.has(x.card.id) && !hiddenTask(x.card, dismissedHere.current)))
    .reverse(), [messages, cited, pendingCards]);
  const currentUndo = lookView?.undo ?? null;
  const askedUndos = useLookUndos();
  const lookUndos = useMemo(() => messageUndos(server.id, messages ?? [], currentUndo, askedUndos), [server.id, messages, currentUndo, askedUndos]);
  // O cartão que o balão anunciou: a conversa abre na mensagem que o mostra.
  const jump = useRef<{ cardId: string; left: number; missed: boolean } | null>(null);
  const openTalk = useCallback((cardId?: string) => { jump.current = cardId ? { cardId, left: JUMP_TRIES, missed: false } : null; onTalk(); }, [onTalk]);
  const jumpToCard = () => {
    const target = jump.current;
    if (!target) return;
    const { cardId: id } = target;
    const index = shown.findIndex((x) => x.card?.id === id || cardLinkIds(x.text).includes(id) || pendingRows.get(x.id)?.cards.has(id));
    target.missed = false;
    // Com a linha ainda sem medida, `onScrollToIndexFailed` responde dentro desta chamada.
    if (index > 0) listRef.current?.scrollToIndex({ index, viewPosition: 0.5, animated: false });
    if (!target.missed || --target.left <= 0) jump.current = null;
  };
  useEffect(() => {
    // A conversa monta no fim: o que se rolou antes não vale mais, nem o que se contou com as peças na tela.
    atEnd.current = true;
    setUnseen(0);
    if (onBoard) jump.current = null; else jumpToCard();
  }, [onBoard]);
  // A linha só recebe o mapa de cartões quando cita algum: as outras ficam iguais e a memória dela vale.
  const renderItem = useCallback(({ item }: { item: AssistantMessage }) => {
    const row = pendingRows.get(item.id);
    const changed = lookUndos.get(item.id);
    return <Animated.View entering={takeEnter(item.id)}>
      <MessageRow message={item} serverId={server.id} cards={item.text && hasCardLinks(item.text) ? cards : row?.cards} pendings={row?.list}
        cardCited={!!item.card && (cited.has(item.card.id) || pendingCards.has(item.card.id))} handlers={handlers}
        round={item.round ? rounds[item.round] : undefined} roundOpen={!!item.round && openRounds.has(item.round)} onRound={toggleRound} />
      {changed ? <LookChangeNote server={server} undo={changed} current={currentUndo} /> : null}
    </Animated.View>;
  }, [takeEnter, server, lookUndos, currentUndo, cards, pendingRows, pendingCards, cited, handlers, rounds, openRounds, toggleRound]);
  const apps = catalogApps(status);
  const appsCard = apps.length ? <AppsCard apps={apps} onConnect={connect} /> : null;
  const reading = status.running ? <ReadingRow what={liveReading} /> : null;

  const body = onBoard
    ? look && lookView ? <AssistantBoard server={server} look={look} view={lookView} lookError={lookError} running={status.running} offline={offline} lookUndos={lookUndos}
      active={focused && !cardsInboxOpen} handlers={boardHandlers} onBatchDismissed={onBatchDismissed} onTalk={openTalk} onConnect={connect} />
      : lookError ? <Centered><Notice text={m.assistant_look_failed({ error: lookError })} error /><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => retryAssistantLook(server)} /></Centered>
      : <Centered><ActivityIndicator /><Muted>{m.assistant_loading()}</Muted></Centered>
    : messages === null
    ? loadError ? <Centered><Notice text={loadError} error /><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load()} /></Centered>
      : <Centered><ActivityIndicator /><Muted>{m.assistant_loading()}</Muted></Centered>
    : !shown.length ? <View style={styles.emptyWrap}>
      {appsCard}
      <Centered><AssistantMark size={32} color={theme.tokens.text.secondary} running={status.running} /><Muted>{m.assistant_empty()}</Muted></Centered>
      {reading}
    </View>
    // Invertida: a conversa abre no fim e cresce para baixo, como um chat.
    : <FlatList ref={listRef} inverted data={shown} keyExtractor={messageKey} contentContainerStyle={styles.feed} keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag"
      onScroll={onScroll} scrollEventThrottle={100}
      onScrollToIndexFailed={({ index, averageItemLength }) => {
        if (jump.current) jump.current.missed = true;
        listRef.current?.scrollToOffset({ offset: index * averageItemLength, animated: false });
      }}
      onContentSizeChange={jumpToCard} onScrollBeginDrag={() => { jump.current = null; }}
      ListHeaderComponent={reading}
      ListFooterComponent={hasMore || appsCard ? <View style={styles.top}>
        {hasMore ? <View style={styles.olderRow}><Pill label={m.assistant_older()} onPress={() => void older()} /></View> : null}
        {appsCard}
      </View> : null}
      renderItem={renderItem} />;
  return (
    <SuggestionIdentities.Provider value={identities}><SuggestionIdentitiesLoading.Provider value={identitiesLoading}>
      <ComposerViewport>
        {/* Nas peças, só a primeira leitura da conversa avisa: a releitura que falha não tira nada da tela. */}
        {loadError && (messages === null) === onBoard ? <Notice text={loadError} error /> : null}
        {messages === null && onBoard && loadError ? <View style={styles.olderRow}><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load()} /></View> : null}
        {stale ? <Notice text={m.assistant_status_stale()} /> : null}
        <View style={styles.fill}>
          {body}
          {unseen && !onBoard ? <Pressable onPress={toEnd} accessibilityRole="button" hitSlop={8}
            style={[styles.newer, { backgroundColor: theme.tokens.text.primary }]}>
            <Icon name="ArrowDown" size={14} color={theme.tokens.bg.base} />
            <Text style={[styles.newerText, { color: theme.tokens.bg.base }]}>{unseen === 1 ? m.assistant_new_one() : m.assistant_new_many({ count: unseen })}</Text>
          </Pressable> : null}
        </View>
        {notice ? <View style={styles.noticeRow}><Notice text={notice} error /></View> : null}
        {undo ? <UndoToast key={undo.id} level={waitingBatches} restartAt={undo.at} text={undoText(undo)} onUndo={() => void restore()} onDone={() => setUndo(null)} /> : null}
        {/* Com a "Esperando você" aberta o Desfazer é dela: aqui ele ficaria atrás da folha. */}
        {cardsInboxOpen && pendingInbox ? null : <>
          <InboxToasts serverId={server.id} />
          {dismissUndos.map((u, i) => <UndoToast key={u.dismissal} restartAt={u.at} text={u.text} level={waitingBatches + (undo ? 1 : 0) + i}
            onUndo={() => void u.onUndo()} onDone={u.onDone} />)}
        </>}
        <AssistantComposer server={server} sending={sending} orb={!onBoard || !look} onSend={send} />
        <SuggestionSheets handlers={suggestion} onDismiss={dismiss} />
        {look && lookView ? <LookSheet open={lookOpen} server={server} personality={personality} look={look} view={lookView} error={lookError} undo={lookUndo} undoCharacter={undoCharacter}
          onDismiss={onCloseLook} onConnectCodex={() => openConfig(router, server.id, '/config/contas')} /> : null}
        <OpenCardsSheet
          open={cardsInboxOpen}
          server={server}
          inbox={pendingInbox ? inboxHandlers : null}
          onDismiss={() => {
            onCloseCardsInbox();
            const then = afterInbox.current;
            afterInbox.current = null;
            then?.();
          }}
          dismissUndos={dismissUndos}
          onBatchDismissed={onBatchDismissed}
        />
      </ComposerViewport>
    </SuggestionIdentitiesLoading.Provider></SuggestionIdentities.Provider>
  );
}

const messageKey = (x: AssistantMessage) => x.id;
const hiddenTask = (card: AssistantCard, keep: ReadonlySet<string>) =>
  card.type === 'task' && card.state === 'hidden' && !isAssistantCardExpired(card) && !isAssistantCardSuperseded(card) && !keep.has(card.id);
const DISMISSED: Record<AssistantDismissReason, () => string> = {
  done: m.assistant_suggest_toast_done, later: m.assistant_suggest_toast_later, never: m.assistant_suggest_toast_never,
};
/** `id`: o aviso na tela (nasce no primeiro descarte); `at`: o último descarte, de onde o prazo do Desfazer conta. */
type UndoState = { id: number; at: number; items: { card: AssistantTaskSuggestion; reason: AssistantDismissReason; dismissal: string }[] };
/** O id de um descarte, que o Desfazer cita (`[A-Za-z0-9_-]`, até 64). */
const newDismissal = () => `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 10)}`;
const undoText = (u: UndoState) =>
  (u.items.length === 1 ? DISMISSED[u.items[0].reason]() : m.assistant_suggest_toast_many({ n: u.items.length }));
type PendingRows = Map<string, { list: AssistantPending[]; cards: Map<string, AssistantCard> }>;
const sameItems = <T,>(a: readonly T[], b: readonly T[]) => a.length === b.length && a.every((x, i) => x === b[i]);
/** As pendências de cada mensagem, na ordem dela, com os cartões ligados; reaproveita a entrada de `prev` com os mesmos
 * objetos, para a linha memorizada não redesenhar. */
function buildPendingRows(messages: readonly AssistantMessage[], pendings: Readonly<Record<string, AssistantPending>>,
  cards: ReadonlyMap<string, AssistantCard>, prev: PendingRows): PendingRows {
  const next: PendingRows = new Map();
  for (const x of messages) {
    if (!x.pendings?.length) continue;
    const list = citedAssistantPendings(x.pendings, pendings);
    const linked = new Map(list.flatMap((p) => [p.reply_card, p.task_card])
      .flatMap((id) => (id && cards.has(id) ? [[id, cards.get(id)!] as const] : [])));
    const old = prev.get(x.id);
    const same = old && sameItems(old.list, list) && sameItems([...old.cards.values()], [...linked.values()]);
    next.set(x.id, same ? old : { list, cards: linked });
  }
  return next;
}
/** `Promise.all` com no máximo `limit` em curso, na ordem da entrada; depois da primeira falha nenhum outro começa, e a
 * falha só sobe quando os que já subiam terminam: o envio segue travado enquanto um deles ainda pode publicar. */
async function mapLimited<T, R>(items: readonly T[], limit: number, run: (item: T) => Promise<R>): Promise<R[]> {
  const out = new Array<R>(items.length);
  let next = 0;
  let failed = false;
  const worker = async () => {
    while (!failed && next < items.length) {
      const i = next++;
      try { out[i] = await run(items[i]); } catch (e) { failed = true; throw e; }
    }
  };
  const settled = await Promise.allSettled(Array.from({ length: Math.min(limit, items.length) }, worker));
  const failure = settled.find((r): r is PromiseRejectedResult => r.status === 'rejected');
  if (failure) throw failure.reason;
  return out;
}
const sameFiles = (got: readonly string[] | undefined, sent: readonly string[]) =>
  (got ?? []).length === sent.length && sent.every((f, i) => got![i] === f);
const Centered = ({ children }: { children: React.ReactNode }) => <View style={styles.centered}>{children}</View>;
const Muted = ({ children }: { children: React.ReactNode }) => <Text style={styles.muted}>{children}</Text>;

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  header: { paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[2], gap: theme.base.space[2],
    borderBottomWidth: 1, borderBottomColor: theme.tokens.border.default },
  headerRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  back: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center', marginLeft: -theme.base.space[2] },
  // Cabe o anel do radar sem cortar.
  avatar: { width: 48, height: 48, alignItems: 'center', justifyContent: 'center', marginRight: theme.base.space[1] },
  headerTexts: { flex: 1 },
  look: { width: 40, height: 40, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  subtitle: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  headerActions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  boardActions: { gap: theme.base.space[2] },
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
}));
